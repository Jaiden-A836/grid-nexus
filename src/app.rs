//! Application state, editing operations and keyboard handling.

use std::path::{Path, PathBuf};

use anyhow::Result;
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::fileio::resolve_user_path;
use crate::formula::{self, CellRef, MAX_COLS, MAX_ROWS, cell_name};
use crate::line_input::LineInput;
use crate::sheet::{Pos, Sheet};
use crate::ui;
use crate::workbook::{Workbook, is_csv};

const MAX_UNDO: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptKind {
    Open,
    SaveAs,
    Find,
}

impl PromptKind {
    pub fn label(self) -> &'static str {
        match self {
            PromptKind::Open => "Open file",
            PromptKind::SaveAs => "Save as",
            PromptKind::Find => "Find",
        }
    }
}

/// An action that waits for the user to confirm it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pending {
    Quit,
    New,
    Open(PathBuf),
    Overwrite(PathBuf),
    DeleteSheet,
}

impl Pending {
    pub fn question(&self) -> &'static str {
        match self {
            Pending::Quit | Pending::New | Pending::Open(_) => {
                "Unsaved changes will be lost. Continue? (y/n)"
            }
            Pending::Overwrite(_) => "File exists. Overwrite? (y/n)",
            Pending::DeleteSheet => "Delete this sheet? (y/n)",
        }
    }
}

pub enum Mode {
    Normal,
    Edit(LineInput),
    Prompt(PromptKind, LineInput),
    Confirm(Pending),
    Help,
}

pub struct Message {
    pub text: String,
    pub error: bool,
}

struct Snapshot {
    sheets: Vec<Sheet>,
    active: usize,
    cursor: Pos,
}

#[derive(Clone)]
struct Clip {
    cells: Vec<Vec<String>>,
    /// Where the cells were copied from; `None` for text pasted from outside.
    origin: Option<Pos>,
    /// Cut cells keep their references when pasted.
    moved: bool,
}

pub struct App {
    pub book: Workbook,
    pub active: usize,
    pub cursor: Pos,
    anchor: Option<Pos>,
    /// First visible row and column; kept in range by the renderer.
    pub top: usize,
    pub left: usize,
    pub page_rows: usize,
    pub mode: Mode,
    pub path: Option<PathBuf>,
    pub dirty: bool,
    pub message: Option<Message>,
    pub quit: bool,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    clip: Option<Clip>,
    search: String,
}

/// Rewrites a formula as if it moved by `(dr, dc)`; off-sheet references become `#REF!`.
fn offset_formula(text: &str, dr: isize, dc: isize) -> String {
    let Some(src) = text.strip_prefix('=') else {
        return text.to_owned();
    };
    let moved = formula::rewrite_refs(src, |r: CellRef| {
        let row = if r.abs_row {
            r.row as isize
        } else {
            r.row as isize + dr
        };
        let col = if r.abs_col {
            r.col as isize
        } else {
            r.col as isize + dc
        };
        ((0..MAX_ROWS as isize).contains(&row) && (0..MAX_COLS as isize).contains(&col)).then_some(
            CellRef {
                row: row as usize,
                col: col as usize,
                ..r
            },
        )
    });
    format!("={moved}")
}

impl App {
    pub fn new(book: Workbook, path: Option<PathBuf>) -> App {
        App {
            book,
            active: 0,
            cursor: (0, 0),
            anchor: None,
            top: 0,
            left: 0,
            page_rows: 20,
            mode: Mode::Normal,
            path,
            dirty: false,
            message: None,
            quit: false,
            undo: Vec::new(),
            redo: Vec::new(),
            clip: None,
            search: String::new(),
        }
    }

    pub fn sheet(&self) -> &Sheet {
        &self.book.sheets[self.active]
    }

    fn info(&mut self, text: impl Into<String>) {
        self.message = Some(Message {
            text: text.into(),
            error: false,
        });
    }

    fn error(&mut self, text: impl Into<String>) {
        self.message = Some(Message {
            text: text.into(),
            error: true,
        });
    }

    /// Top-left and bottom-right of the selected range (just the cursor if none).
    pub fn selection(&self) -> (Pos, Pos) {
        let a = self.anchor.unwrap_or(self.cursor);
        let b = self.cursor;
        ((a.0.min(b.0), a.1.min(b.1)), (a.0.max(b.0), a.1.max(b.1)))
    }

    pub fn run(&mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        while !self.quit {
            terminal.draw(|f| ui::draw(f, self))?;
            match event::read()? {
                Event::Key(key) if key.kind != KeyEventKind::Release => self.on_key(key),
                Event::Paste(text) => self.on_paste(&text),
                _ => {}
            }
        }
        Ok(())
    }

    // History

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            sheets: self.book.sheets.clone(),
            active: self.active,
            cursor: self.cursor,
        }
    }

    fn checkpoint(&mut self) {
        let snap = self.snapshot();
        self.undo.push(snap);
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.dirty = true;
    }

    /// Runs a change to the active sheet as one undoable step.
    fn mutate(&mut self, change: impl FnOnce(&mut Sheet) -> Result<()>) {
        let was_dirty = self.dirty;
        self.checkpoint();
        let sheet = &mut self.book.sheets[self.active];
        let result = change(sheet);
        sheet.recalc();
        if let Err(e) = result {
            self.undo.pop();
            self.dirty = was_dirty;
            self.error(e.to_string());
        }
    }

    fn restore(&mut self, snap: Snapshot) {
        self.book.sheets = snap.sheets;
        self.active = snap.active;
        self.cursor = snap.cursor;
        self.anchor = None;
        self.dirty = true;
    }

    pub fn undo(&mut self) {
        match self.undo.pop() {
            Some(snap) => {
                let current = self.snapshot();
                self.redo.push(current);
                self.restore(snap);
            }
            None => self.info("Nothing to undo"),
        }
    }

    pub fn redo(&mut self) {
        match self.redo.pop() {
            Some(snap) => {
                let current = self.snapshot();
                self.undo.push(current);
                self.restore(snap);
            }
            None => self.info("Nothing to redo"),
        }
    }

    // Cursor movement

    fn jump(&mut self, pos: Pos, extend: bool) {
        if extend {
            self.anchor.get_or_insert(self.cursor);
        } else {
            self.anchor = None;
        }
        self.cursor = (pos.0.min(MAX_ROWS - 1), pos.1.min(MAX_COLS - 1));
    }

    fn step(&mut self, dr: isize, dc: isize, extend: bool) {
        let row = self.cursor.0.saturating_add_signed(dr);
        let col = self.cursor.1.saturating_add_signed(dc);
        self.jump((row, col), extend);
    }

    // Cell operations

    fn start_edit(&mut self, first: Option<char>) {
        let (r, c) = self.cursor;
        let input = match first {
            Some(ch) => LineInput::with_text(ch),
            None => LineInput::with_text(self.sheet().raw(r, c)),
        };
        self.mode = Mode::Edit(input);
    }

    fn commit_edit(&mut self, text: &str) {
        let (r, c) = self.cursor;
        if self.sheet().raw(r, c) != text.trim() {
            self.mutate(|s| {
                s.set(r, c, text);
                Ok(())
            });
        }
    }

    fn clear_selection(&mut self) {
        let ((r0, c0), (r1, c1)) = self.selection();
        let any = (r0..=r1).any(|r| (c0..=c1).any(|c| !self.sheet().raw(r, c).is_empty()));
        if !any {
            return;
        }
        self.mutate(|s| {
            for r in r0..=r1 {
                for c in c0..=c1 {
                    s.set(r, c, "");
                }
            }
            Ok(())
        });
    }

    fn copy(&mut self, moved: bool) {
        let ((r0, c0), (r1, c1)) = self.selection();
        let cells = (r0..=r1)
            .map(|r| {
                (c0..=c1)
                    .map(|c| self.sheet().raw(r, c).to_owned())
                    .collect()
            })
            .collect();
        self.clip = Some(Clip {
            cells,
            origin: Some((r0, c0)),
            moved,
        });
        self.info(if moved { "Cut" } else { "Copied" });
    }

    fn cut(&mut self) {
        self.copy(true);
        self.clear_selection();
    }

    fn paste(&mut self) {
        match self.clip.clone() {
            Some(clip) => self.place(&clip),
            None => self.info("Nothing to paste"),
        }
    }

    fn place(&mut self, clip: &Clip) {
        let dest = self.selection().0;
        let rows = clip.cells.len();
        let cols = clip.cells.iter().map(Vec::len).max().unwrap_or(0);
        if rows == 0 || cols == 0 {
            return;
        }
        if dest.0 + rows > MAX_ROWS || dest.1 + cols > MAX_COLS {
            self.error("Paste does not fit in the sheet");
            return;
        }
        let shift = match clip.origin {
            Some(o) if !clip.moved => (
                dest.0 as isize - o.0 as isize,
                dest.1 as isize - o.1 as isize,
            ),
            _ => (0, 0),
        };
        self.mutate(|s| {
            for (i, line) in clip.cells.iter().enumerate() {
                for (j, text) in line.iter().enumerate() {
                    s.set(
                        dest.0 + i,
                        dest.1 + j,
                        &offset_formula(text, shift.0, shift.1),
                    );
                }
            }
            Ok(())
        });
        if rows * cols > 1 {
            self.anchor = Some(dest);
            self.cursor = (dest.0 + rows - 1, dest.1 + cols - 1);
        } else {
            self.anchor = None;
            self.cursor = dest;
        }
    }

    /// Handles text pasted by the terminal; tabs and newlines become cells.
    pub fn on_paste(&mut self, text: &str) {
        match &mut self.mode {
            Mode::Edit(input) | Mode::Prompt(_, input) => input.insert_str(text),
            Mode::Normal => {
                let cells = text
                    .trim_end_matches(['\r', '\n'])
                    .lines()
                    .map(|line| line.split('\t').map(str::to_owned).collect())
                    .collect();
                self.place(&Clip {
                    cells,
                    origin: None,
                    moved: false,
                });
            }
            _ => {}
        }
    }

    // Rows, columns and sheets

    fn insert_row(&mut self) {
        let at = self.cursor.0;
        self.mutate(|s| s.insert_row(at));
    }

    fn delete_row(&mut self) {
        let at = self.cursor.0;
        self.mutate(|s| {
            s.delete_row(at);
            Ok(())
        });
    }

    fn insert_col(&mut self) {
        let at = self.cursor.1;
        self.mutate(|s| s.insert_col(at));
    }

    fn delete_col(&mut self) {
        let at = self.cursor.1;
        self.mutate(|s| {
            s.delete_col(at);
            Ok(())
        });
    }

    fn show_sheet(&mut self, index: usize) {
        self.active = index;
        self.cursor = (0, 0);
        self.anchor = None;
        self.top = 0;
        self.left = 0;
    }

    fn switch_sheet(&mut self, delta: isize) {
        let n = self.book.sheets.len() as isize;
        self.show_sheet((self.active as isize + delta).rem_euclid(n) as usize);
    }

    fn new_sheet(&mut self) {
        self.checkpoint();
        let name = self.book.next_sheet_name();
        self.book.sheets.push(Sheet::new(name));
        self.show_sheet(self.book.sheets.len() - 1);
    }

    fn delete_sheet(&mut self) {
        self.checkpoint();
        self.book.sheets.remove(self.active);
        self.show_sheet(self.active.min(self.book.sheets.len() - 1));
    }

    // Search

    fn find_next(&mut self) {
        if self.search.is_empty() {
            return;
        }
        let needle = self.search.to_lowercase();
        let sheet = self.sheet();
        let mut hits: Vec<Pos> = sheet
            .cells()
            .filter(|&((r, c), raw)| {
                raw.to_lowercase().contains(&needle)
                    || sheet.display(r, c).to_lowercase().contains(&needle)
            })
            .map(|(pos, _)| pos)
            .collect();
        hits.sort_unstable();
        match hits
            .iter()
            .find(|&&p| p > self.cursor)
            .or(hits.first())
            .copied()
        {
            Some(pos) => {
                self.jump(pos, false);
                self.info(format!("Found at {}", cell_name(pos.0, pos.1)));
            }
            None => self.error(format!("Not found: {}", self.search)),
        }
    }

    // Files

    fn reset(&mut self, book: Workbook, path: Option<PathBuf>) {
        self.book = book;
        self.path = path;
        self.undo.clear();
        self.redo.clear();
        self.dirty = false;
        self.show_sheet(0);
    }

    fn open(&mut self, path: &Path) {
        match Workbook::load(path) {
            Ok(book) => {
                self.reset(book, Some(path.to_path_buf()));
                self.info(format!("Opened {}", path.display()));
            }
            Err(e) => self.error(format!("{e:#}")),
        }
    }

    fn write_to(&mut self, path: &Path) {
        match self.book.save(self.active, path) {
            Ok(()) => {
                self.path = Some(path.to_path_buf());
                self.dirty = false;
                let note = if is_csv(path) && self.book.sheets.len() > 1 {
                    " (active sheet only)"
                } else {
                    ""
                };
                self.info(format!("Saved {}{note}", path.display()));
            }
            Err(e) => self.error(format!("Save failed: {e:#}")),
        }
    }

    fn save(&mut self) {
        match self.path.clone() {
            Some(path) => self.write_to(&path),
            None => self.prompt(PromptKind::SaveAs),
        }
    }

    fn prompt(&mut self, kind: PromptKind) {
        let text = match kind {
            PromptKind::SaveAs => self.path.as_ref().map(|p| p.display().to_string()),
            PromptKind::Find => Some(self.search.clone()),
            PromptKind::Open => None,
        };
        self.mode = Mode::Prompt(kind, LineInput::with_text(text.unwrap_or_default()));
    }

    /// Runs `action` now, or asks first when there are unsaved changes.
    fn guard_unsaved(&mut self, action: Pending) {
        if self.dirty {
            self.mode = Mode::Confirm(action);
        } else {
            self.run_pending(action);
        }
    }

    fn run_pending(&mut self, action: Pending) {
        match action {
            Pending::Quit => self.quit = true,
            Pending::New => self.reset(Workbook::new(), None),
            Pending::Open(path) => self.open(&path),
            Pending::Overwrite(path) => self.write_to(&path),
            Pending::DeleteSheet => self.delete_sheet(),
        }
    }

    // Keyboard

    pub fn on_key(&mut self, key: KeyEvent) {
        self.message = None;
        match std::mem::replace(&mut self.mode, Mode::Normal) {
            Mode::Normal => self.normal_key(key),
            Mode::Edit(input) => self.edit_key(input, key),
            Mode::Prompt(kind, input) => self.prompt_key(kind, input, key),
            Mode::Confirm(action) => {
                if matches!(key.code, KeyCode::Char('y' | 'Y')) {
                    self.run_pending(action);
                }
            }
            Mode::Help => {}
        }
    }

    fn edit_key(&mut self, mut input: LineInput, key: KeyEvent) {
        let (dr, dc) = match key.code {
            KeyCode::Esc => return,
            KeyCode::Enter | KeyCode::Down => (1, 0),
            KeyCode::Up => (-1, 0),
            KeyCode::Tab => (0, 1),
            KeyCode::BackTab => (0, -1),
            _ => {
                input.handle_key(&key);
                self.mode = Mode::Edit(input);
                return;
            }
        };
        self.commit_edit(&input.text);
        self.step(dr, dc, false);
    }

    fn prompt_key(&mut self, kind: PromptKind, mut input: LineInput, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {}
            KeyCode::Enter => self.submit_prompt(kind, input.text.trim()),
            _ => {
                input.handle_key(&key);
                self.mode = Mode::Prompt(kind, input);
            }
        }
    }

    fn submit_prompt(&mut self, kind: PromptKind, text: &str) {
        if text.is_empty() {
            return;
        }
        match kind {
            PromptKind::Find => {
                self.search = text.to_owned();
                self.find_next();
            }
            PromptKind::Open => self.guard_unsaved(Pending::Open(resolve_user_path(text))),
            PromptKind::SaveAs => {
                let mut path = resolve_user_path(text);
                if path.extension().is_none() {
                    path.set_extension("gnx");
                }
                if path.exists() && self.path.as_deref() != Some(path.as_path()) {
                    self.mode = Mode::Confirm(Pending::Overwrite(path));
                } else {
                    self.write_to(&path);
                }
            }
        }
    }

    fn normal_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        let page = self.page_rows as isize;
        match key.code {
            KeyCode::Char(c) if ctrl => self.ctrl_key(c.to_ascii_lowercase()),
            KeyCode::Left => self.step(0, -1, shift),
            KeyCode::Right => self.step(0, 1, shift),
            KeyCode::Up => self.step(-1, 0, shift),
            KeyCode::Down => self.step(1, 0, shift),
            KeyCode::PageUp => self.step(-page, 0, shift),
            KeyCode::PageDown => self.step(page, 0, shift),
            KeyCode::Home if ctrl => self.jump((0, 0), shift),
            KeyCode::Home => self.jump((self.cursor.0, 0), shift),
            KeyCode::End if ctrl => {
                let (rows, cols) = self.sheet().extent();
                self.jump((rows.saturating_sub(1), cols.saturating_sub(1)), shift);
            }
            KeyCode::End => {
                let row = self.cursor.0;
                let last = self
                    .sheet()
                    .cells()
                    .filter(|&((r, _), _)| r == row)
                    .map(|((_, c), _)| c)
                    .max()
                    .unwrap_or(0);
                self.jump((row, last), shift);
            }
            KeyCode::Tab => self.step(0, 1, false),
            KeyCode::BackTab => self.step(0, -1, false),
            KeyCode::Enter | KeyCode::F(2) => self.start_edit(None),
            KeyCode::Delete | KeyCode::Backspace => self.clear_selection(),
            KeyCode::Esc => self.anchor = None,
            KeyCode::F(1) => self.mode = Mode::Help,
            KeyCode::F(3) => self.find_next(),
            KeyCode::F(5) => self.switch_sheet(-1),
            KeyCode::F(6) => self.switch_sheet(1),
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::ALT) => {
                self.start_edit(Some(c));
            }
            _ => {}
        }
    }

    fn ctrl_key(&mut self, c: char) {
        match c {
            's' => self.save(),
            'a' => self.prompt(PromptKind::SaveAs),
            'o' => self.prompt(PromptKind::Open),
            'n' => self.guard_unsaved(Pending::New),
            'q' => self.guard_unsaved(Pending::Quit),
            'z' => self.undo(),
            'y' => self.redo(),
            'c' => self.copy(false),
            'x' => self.cut(),
            'v' => self.paste(),
            'f' => self.prompt(PromptKind::Find),
            'r' => self.insert_row(),
            'd' => self.delete_row(),
            'l' => self.insert_col(),
            'k' => self.delete_col(),
            't' => self.new_sheet(),
            'w' if self.book.sheets.len() > 1 => self.mode = Mode::Confirm(Pending::DeleteSheet),
            'w' => self.error("Cannot delete the only sheet"),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(app: &mut App, code: KeyCode) {
        app.on_key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    fn ctrl(app: &mut App, c: char) {
        app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
    }

    fn type_text(app: &mut App, text: &str) {
        for c in text.chars() {
            press(app, KeyCode::Char(c));
        }
    }

    /// Types `text` into the cursor cell and confirms with Enter (cursor moves down).
    fn enter(app: &mut App, text: &str) {
        type_text(app, text);
        press(app, KeyCode::Enter);
    }

    fn app() -> App {
        App::new(Workbook::new(), None)
    }

    #[test]
    fn typing_edits_cells_and_formulas_recalculate() {
        let mut a = app();
        enter(&mut a, "5");
        enter(&mut a, "=A1*2");
        assert_eq!(a.cursor, (2, 0));
        assert_eq!(a.sheet().display(1, 0), "10");
        press(&mut a, KeyCode::Up);
        press(&mut a, KeyCode::Up);
        enter(&mut a, "7");
        assert_eq!(a.sheet().display(1, 0), "14");
        assert!(a.dirty);
    }

    #[test]
    fn escape_cancels_and_enter_edits_existing_text() {
        let mut a = app();
        enter(&mut a, "abc");
        press(&mut a, KeyCode::Up);
        press(&mut a, KeyCode::Enter);
        type_text(&mut a, "def");
        press(&mut a, KeyCode::Esc);
        assert_eq!(a.sheet().raw(0, 0), "abc");
        press(&mut a, KeyCode::F(2));
        press(&mut a, KeyCode::Backspace);
        press(&mut a, KeyCode::Tab);
        assert_eq!(a.sheet().raw(0, 0), "ab");
        assert_eq!(a.cursor, (0, 1));
    }

    #[test]
    fn undo_and_redo() {
        let mut a = app();
        enter(&mut a, "1");
        enter(&mut a, "2");
        ctrl(&mut a, 'z');
        assert_eq!(a.sheet().raw(1, 0), "");
        ctrl(&mut a, 'z');
        assert_eq!(a.sheet().raw(0, 0), "");
        ctrl(&mut a, 'y');
        assert_eq!(a.sheet().raw(0, 0), "1");
    }

    #[test]
    fn selection_copy_paste_adjusts_formulas() {
        let mut a = app();
        enter(&mut a, "1");
        enter(&mut a, "=A1+1");
        a.jump((0, 0), false);
        a.jump((1, 0), true);
        ctrl(&mut a, 'c');
        a.jump((0, 2), false);
        ctrl(&mut a, 'v');
        assert_eq!(a.sheet().raw(1, 2), "=C1+1");
        assert_eq!(a.sheet().display(1, 2), "2");
    }

    #[test]
    fn cut_clears_source_and_keeps_references() {
        let mut a = app();
        enter(&mut a, "4");
        enter(&mut a, "=A1");
        a.jump((0, 0), false);
        ctrl(&mut a, 'x');
        assert_eq!(a.sheet().raw(0, 0), "");
        assert_eq!(a.sheet().raw(1, 0), "=A1");
        a.jump((0, 3), false);
        ctrl(&mut a, 'v');
        assert_eq!(a.sheet().raw(0, 3), "4");
        a.jump((1, 0), false);
        ctrl(&mut a, 'x');
        a.jump((1, 3), false);
        ctrl(&mut a, 'v');
        assert_eq!(a.sheet().raw(1, 3), "=A1");
    }

    #[test]
    fn clipboard_text_pastes_as_grid() {
        let mut a = app();
        a.on_paste("a\t1\nb\t=B1+1\n");
        assert_eq!(a.sheet().raw(1, 0), "b");
        assert_eq!(a.sheet().display(1, 1), "2");
    }

    #[test]
    fn delete_clears_selection_and_rows_shift() {
        let mut a = app();
        enter(&mut a, "1");
        enter(&mut a, "2");
        enter(&mut a, "=A1+A2");
        a.jump((0, 0), false);
        ctrl(&mut a, 'd');
        assert_eq!(a.sheet().raw(0, 0), "2");
        assert_eq!(a.sheet().raw(1, 0), "=#REF!+A1");
        press(&mut a, KeyCode::Delete);
        assert_eq!(a.sheet().raw(0, 0), "");
        ctrl(&mut a, 'r');
        assert_eq!(a.sheet().raw(2, 0), "=#REF!+A2");
    }

    #[test]
    fn find_jumps_between_matches() {
        let mut a = app();
        enter(&mut a, "apple");
        enter(&mut a, "pear");
        enter(&mut a, "Pineapple");
        a.jump((0, 0), false);
        ctrl(&mut a, 'f');
        type_text(&mut a, "APPLE");
        press(&mut a, KeyCode::Enter);
        assert_eq!(a.cursor, (2, 0));
        press(&mut a, KeyCode::F(3));
        assert_eq!(a.cursor, (0, 0));
    }

    #[test]
    fn sheets_can_be_added_switched_and_removed() {
        let mut a = app();
        enter(&mut a, "x");
        ctrl(&mut a, 't');
        assert_eq!((a.active, a.book.sheets.len()), (1, 2));
        assert_eq!(a.sheet().raw(0, 0), "");
        press(&mut a, KeyCode::F(6));
        assert_eq!(a.sheet().raw(0, 0), "x");
        ctrl(&mut a, 'w');
        press(&mut a, KeyCode::Char('y'));
        assert_eq!(a.book.sheets.len(), 1);
        ctrl(&mut a, 'w');
        assert!(a.message.as_ref().is_some_and(|m| m.error));
    }

    #[test]
    fn unsaved_changes_require_confirmation() {
        let mut a = app();
        enter(&mut a, "x");
        ctrl(&mut a, 'q');
        assert!(!a.quit && matches!(a.mode, Mode::Confirm(_)));
        press(&mut a, KeyCode::Char('n'));
        assert!(!a.quit);
        ctrl(&mut a, 'q');
        press(&mut a, KeyCode::Char('y'));
        assert!(a.quit);
    }

    #[test]
    fn saves_and_reopens_files() {
        let dir = std::env::temp_dir().join(format!("grid-nexus-app-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("book.gnx");
        let mut a = app();
        enter(&mut a, "3");
        enter(&mut a, "=A1*2");
        ctrl(&mut a, 's');
        type_text(&mut a, &file.display().to_string());
        press(&mut a, KeyCode::Enter);
        assert!(!a.dirty);

        let mut b = app();
        ctrl(&mut b, 'o');
        type_text(&mut b, &file.display().to_string());
        press(&mut b, KeyCode::Enter);
        assert_eq!(b.sheet().display(1, 0), "6");

        enter(&mut b, "9");
        ctrl(&mut b, 'o');
        type_text(&mut b, &dir.join("missing.gnx").display().to_string());
        press(&mut b, KeyCode::Enter);
        press(&mut b, KeyCode::Char('y'));
        assert!(b.message.as_ref().is_some_and(|m| m.error));
        assert_eq!(b.sheet().raw(0, 0), "9");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
