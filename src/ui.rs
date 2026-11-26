//! Rendering: formula bar, grid, status bar and help overlay.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};

use forge_ui::kit::{Button, bar_note, chip_row, draw_buttons};

use crate::app::{App, Hit, Mode};
use crate::formula::{MAX_ROWS, cell_name, col_name};
use crate::sheet::Sheet;
use crate::theme::{
    accent, background, border, err, highlight_mod, muted, rust, surface_raised, text_primary, warn,
};

const DEFAULT_WIDTH: usize = 12;
const MIN_WIDTH: usize = 8;
const MAX_WIDTH: usize = 34;

const HINTS: &str = "click a cell \u{b7} drag to select \u{b7} double-click to edit \u{b7} F1 help";

const HELP: &[(&str, &str)] = &[
    (
        "Mouse",
        "Click a cell, drag to select, double-click to edit",
    ),
    ("", "Click a column letter or row number to select it"),
    ("", "Wheel scrolls, Shift+wheel scrolls sideways"),
    ("Move", "Arrows  PgUp/PgDn  Home/End  ^Home/^End"),
    ("Select", "Shift+Arrows"),
    ("Edit", "Type, or Enter/F2 to edit the cell"),
    ("", "Enter down, Tab right, Esc cancels"),
    ("Clear", "Delete"),
    ("Clipboard", "^C copy  ^X cut  ^V paste"),
    ("History", "^Z undo  ^Y redo"),
    ("Rows", "^R insert  ^D delete"),
    ("Columns", "^L insert  ^K delete"),
    ("Find", "^F find  F3 next match"),
    ("Sheets", "^T new  ^W delete  F5/F6 switch"),
    ("File", "^N new  ^O open  ^S save  ^A save as  ^Q quit"),
    ("Formulas", "=A1+B2*2  =SUM(A1:A9)"),
    ("", "SUM AVERAGE MIN MAX COUNT ABS ROUND"),
    ("Text", "Start with ' to force text"),
    ("Formats", ".gnx native, .csv import/export"),
];

pub fn draw(f: &mut Frame, app: &mut App) {
    app.hits.clear();
    let area = f.area();
    f.render_widget(
        Block::new().style(Style::new().bg(background()).fg(text_primary())),
        area,
    );
    let [tools, bar, grid, tabs, status] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(area);
    draw_toolbar(f, app, tools);
    draw_formula_bar(f, app, bar);
    draw_grid(f, app, grid);
    draw_tabs(f, app, tabs);
    draw_status(f, app, status);
    if matches!(app.mode, Mode::Help) {
        draw_help(f, area);
    }
}

fn draw_toolbar(f: &mut Frame, app: &mut App, area: Rect) {
    f.render_widget(Block::new().style(Style::new().bg(surface_raised())), area);
    let can_delete_sheet = app.book.sheets.len() > 1;
    let left = [
        Button::new("New", Hit::Ctrl('n')),
        Button::new("Open", Hit::Ctrl('o')),
        Button::new("Save", Hit::Ctrl('s')),
        Button::new("Undo", Hit::Ctrl('z')),
        Button::new("Redo", Hit::Ctrl('y')),
        Button::new("Cut", Hit::Ctrl('x')),
        Button::new("Copy", Hit::Ctrl('c')),
        Button::new("Paste", Hit::Ctrl('v')),
        Button::new("+Row", Hit::Ctrl('r')),
        Button::new("\u{2212}Row", Hit::Ctrl('d')),
        Button::new("+Col", Hit::Ctrl('l')),
        Button::new("\u{2212}Col", Hit::Ctrl('k')),
        Button::new("Find", Hit::Ctrl('f')),
    ];
    let right = [
        Button::new("\u{2212}Sheet", Hit::Ctrl('w')).enabled(can_delete_sheet),
        Button::new("Help", Hit::Help),
    ];
    draw_buttons(f, &mut app.hits, area, &left, &right);
}

fn draw_tabs(f: &mut Frame, app: &mut App, area: Rect) {
    f.render_widget(Block::new().style(Style::new().bg(surface_raised())), area);
    let mut chips: Vec<(String, bool, Hit)> = app
        .book
        .sheets
        .iter()
        .enumerate()
        .map(|(i, s)| (s.name.clone(), i == app.active, Hit::Sheet(i)))
        .collect();
    chips.push(("+".to_owned(), false, Hit::NewSheet));
    let end = chip_row(f, &mut app.hits, area, &chips);
    let (rows, cols) = app.sheet().extent();
    bar_note(
        f,
        area,
        end,
        &format!("{rows} rows \u{b7} {cols} columns used "),
    );
}

fn fit(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_owned();
    }
    let keep = width.saturating_sub(1);
    format!("{}…", text.chars().take(keep).collect::<String>())
}

/// Shows the part of `text` around `cursor` that fits `width`; returns it and the cursor column.
fn window(text: &str, cursor: usize, width: usize) -> (String, usize) {
    let skip = (cursor + 1).saturating_sub(width);
    (text.chars().skip(skip).take(width).collect(), cursor - skip)
}

fn draw_formula_bar(f: &mut Frame, app: &mut App, area: Rect) {
    app.hits.push(area, Hit::FormulaBar);
    let ((r0, c0), (r1, c1)) = app.selection();
    let label = if (r0, c0) == (r1, c1) {
        cell_name(r0, c0)
    } else {
        format!("{}:{}", cell_name(r0, c0), cell_name(r1, c1))
    };
    let label = format!(" {label} ");
    let label_width = label.chars().count() as u16;
    let avail = area.width.saturating_sub(label_width + 1) as usize;
    let (content, cursor_x) = match &app.mode {
        Mode::Edit(input) => {
            let (text, x) = window(&input.text, input.cursor, avail);
            (text, Some(x))
        }
        _ => (
            fit(app.sheet().raw(app.cursor.0, app.cursor.1), avail),
            None,
        ),
    };
    let raw = app.sheet().raw(app.cursor.0, app.cursor.1);
    let result = (cursor_x.is_none() && raw.starts_with('=')).then(|| {
        let shown = app.sheet().display(app.cursor.0, app.cursor.1);
        let room = avail.saturating_sub(content.chars().count() + 3);
        if room == 0 {
            String::new()
        } else {
            format!("  = {}", fit(&shown, room))
        }
    });
    let line = Line::from(vec![
        Span::styled(
            label,
            Style::new()
                .bg(accent())
                .fg(background())
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
        Span::raw(content),
        Span::styled(result.unwrap_or_default(), Style::new().fg(muted())),
    ]);
    f.render_widget(
        Paragraph::new(line).style(Style::new().bg(surface_raised()).fg(text_primary())),
        area,
    );
    if let Some(x) = cursor_x {
        f.set_cursor_position((area.x + label_width + 1 + x as u16, area.y));
    }
}

/// Column widths sized to content, for the columns that hold data.
fn column_widths(sheet: &Sheet, cols: usize) -> Vec<usize> {
    let mut widths: Vec<usize> = (0..cols)
        .map(|c| col_name(c).len() + 3)
        .map(|w| w.max(MIN_WIDTH))
        .collect();
    for ((row, col), _) in sheet.cells() {
        if let Some(w) = widths.get_mut(col) {
            let len = sheet.display(row, col).chars().count() + 3;
            *w = (*w).max(len).min(MAX_WIDTH);
        }
    }
    widths
}

/// Pads `text` to `width` columns, aligned right or left, with a one-space margin.
fn cell_text(text: &str, width: usize, right: bool) -> String {
    let inner = width.saturating_sub(2);
    let text = fit(text, inner);
    if right {
        format!(" {text:>inner$} ")
    } else {
        format!(" {text:<inner$} ")
    }
}

fn draw_grid(f: &mut Frame, app: &mut App, area: Rect) {
    let rows_visible = (area.height as usize).saturating_sub(1);
    app.page_rows = rows_visible.max(1);
    let (cur_row, cur_col) = app.cursor;
    if app.follow {
        if cur_row < app.top {
            app.top = cur_row;
        } else if rows_visible > 0 && cur_row >= app.top + rows_visible {
            app.top = cur_row + 1 - rows_visible;
        }
    }

    let sheet = app.sheet();
    let widths = column_widths(sheet, sheet.extent().1.max(cur_col + 1));
    let width_of = |c: usize| widths.get(c).copied().unwrap_or(DEFAULT_WIDTH);
    let last_row = (app.top + rows_visible).min(MAX_ROWS);
    let gutter = (last_row.to_string().len() + 2).max(4);
    let avail = (area.width as usize).saturating_sub(gutter);

    let mut left = if app.follow {
        app.left.min(cur_col)
    } else {
        app.left
    };
    while app.follow && left < cur_col && (left..=cur_col).map(width_of).sum::<usize>() > avail {
        left += 1;
    }
    app.left = left;

    let ((sr0, sc0), (sr1, sc1)) = app.selection();
    let editing = match &app.mode {
        Mode::Edit(input) => Some(input.text.as_str()),
        _ => None,
    };

    let mut columns = Vec::new();
    let mut used = 0;
    for c in left.. {
        // A sliver of a column is unreadable, so leave the remainder blank.
        let remaining = avail.saturating_sub(used);
        if remaining == 0 || c >= crate::formula::MAX_COLS || (remaining < 5 && !columns.is_empty())
        {
            break;
        }
        let w = width_of(c).min(avail - used);
        columns.push((c, w));
        used += w;
    }

    let mut x_at = area.x + gutter as u16;
    app.geometry = crate::app::Geometry {
        first_row: area.y + 1,
        gutter_x: area.x + gutter as u16,
        header_row: area.y,
        bottom: area.y + 1 + (last_row - app.top) as u16,
        columns: columns
            .iter()
            .map(|&(c, w)| {
                let entry = (c, x_at, w as u16);
                x_at += w as u16;
                entry
            })
            .collect(),
    };
    let sheet = app.sheet();
    let header_style = Style::new().bg(surface_raised()).fg(muted());
    let header_active = Style::new()
        .bg(surface_raised())
        .fg(accent())
        .add_modifier(Modifier::BOLD);
    let mut lines = Vec::with_capacity(rows_visible + 1);
    let mut header = vec![Span::styled(" ".repeat(gutter), header_style)];
    for &(c, w) in &columns {
        let style = if c == cur_col {
            header_active
        } else {
            header_style
        };
        header.push(Span::styled(
            format!("{:^w$}", col_name(c))
                .chars()
                .take(w)
                .collect::<String>(),
            style,
        ));
    }
    lines.push(Line::from(header));

    for row in app.top..last_row {
        let style = if row == cur_row {
            header_active
        } else {
            header_style
        };
        let number = format!("{:>w$} ", row + 1, w = gutter - 1);
        let mut spans = vec![Span::styled(number, style)];
        for &(c, w) in &columns {
            let active = (row, c) == app.cursor;
            let selected = (sr0..=sr1).contains(&row) && (sc0..=sc1).contains(&c);
            let value = sheet.value(row, c);
            let (text, right) = match (active, editing) {
                (true, Some(buffer)) => (buffer.to_owned(), false),
                _ => (
                    sheet.display(row, c),
                    matches!(value, crate::formula::Value::Num(_)),
                ),
            };
            let mut style = Style::new().bg(background()).fg(text_primary());
            if matches!(value, crate::formula::Value::Err(_)) {
                style = style.fg(err());
            }
            if selected {
                style = style.bg(surface_raised()).add_modifier(highlight_mod());
            }
            if active {
                style = Style::new()
                    .bg(accent())
                    .fg(background())
                    .add_modifier(Modifier::BOLD | highlight_mod());
            }
            let body_width = w.saturating_sub(1);
            let body: String = cell_text(&text, body_width, right)
                .chars()
                .take(body_width)
                .collect();
            spans.push(Span::styled(body, style));
            if w > body_width {
                spans.push(Span::styled(
                    "│",
                    Style::new().fg(border()).bg(background()),
                ));
            }
        }
        lines.push(Line::from(spans));
    }
    f.render_widget(Paragraph::new(lines), area);
}

fn draw_status(f: &mut Frame, app: &mut App, area: Rect) {
    let bar = Style::new().bg(surface_raised()).fg(text_primary());
    f.render_widget(Block::new().style(bar), area);
    match &app.mode {
        Mode::Prompt(kind, input) => {
            let label = format!(" {}: ", kind.label());
            let label_width = label.chars().count();
            let avail = (area.width as usize).saturating_sub(label_width + 1);
            let (text, x) = window(&input.text, input.cursor, avail);
            let line = Line::from(vec![
                Span::styled(label, bar.fg(accent()).add_modifier(Modifier::BOLD)),
                Span::styled(text, bar),
            ]);
            f.render_widget(Paragraph::new(line), area);
            f.set_cursor_position((area.x + (label_width + x) as u16, area.y));
            return;
        }
        Mode::Confirm(action) => {
            let text = format!(" {}", action.question());
            f.render_widget(
                Paragraph::new(text).style(bar.fg(warn()).add_modifier(Modifier::BOLD)),
                area,
            );
            let buttons = [
                Button::new("Yes", Hit::Yes).on(true),
                Button::new("No", Hit::No),
            ];
            draw_buttons(f, &mut app.hits, area, &[], &buttons);
            return;
        }
        _ => {}
    }

    let name = app.path.as_ref().and_then(|p| p.file_name()).map_or_else(
        || "[untitled]".to_owned(),
        |n| n.to_string_lossy().into_owned(),
    );
    let sheet_info = format!(
        " {} {}/{} ",
        app.sheet().name,
        app.active + 1,
        app.book.sheets.len()
    );
    let mut left = vec![Span::styled(format!(" {name}"), bar)];
    if app.dirty {
        left.push(Span::styled(" ●", bar.fg(rust())));
    }
    left.push(Span::styled(" │", bar.fg(border())));
    left.push(Span::styled(sheet_info, bar.fg(muted())));

    let (right, right_style) = match &app.message {
        Some(m) if m.error => (m.text.clone(), bar.fg(err())),
        Some(m) => (m.text.clone(), bar.fg(accent())),
        None => (HINTS.to_owned(), bar.fg(muted())),
    };
    let left_width: usize = left.iter().map(|s| s.content.chars().count()).sum();
    let room = (area.width as usize).saturating_sub(left_width + 1);
    let right = fit(&right, room);
    let right_width = (right.chars().count() + 1) as u16;
    let [left_area, right_area] =
        Layout::horizontal([Constraint::Min(0), Constraint::Length(right_width)]).areas(area);
    f.render_widget(Paragraph::new(Line::from(left)), left_area);
    f.render_widget(
        Paragraph::new(format!("{right} ")).style(right_style),
        right_area,
    );
}

fn draw_help(f: &mut Frame, area: Rect) {
    let width = 62.min(area.width);
    let height = (HELP.len() as u16 + 2).min(area.height);
    let rect = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    );
    let lines: Vec<Line> = HELP
        .iter()
        .map(|(k, v)| {
            Line::from(vec![
                Span::styled(format!(" {k:<10}"), Style::new().fg(accent())),
                Span::raw(*v),
            ])
        })
        .collect();
    let block = Block::new()
        .title(" Grid-Nexus ")
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(accent()))
        .style(Style::new().bg(background()).fg(text_primary()));
    f.render_widget(Clear, rect);
    f.render_widget(Paragraph::new(lines).block(block), rect);
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use super::*;
    use crate::workbook::Workbook;

    fn render(app: &mut App, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|f| draw(f, app)).unwrap();
        let buffer = terminal.backend().buffer().clone();
        (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn draws_headers_values_and_scrolls_to_cursor() {
        let mut book = Workbook::new();
        book.sheets[0].set(0, 0, "Item");
        book.sheets[0].set(0, 1, "12.5");
        book.sheets[0].set(1, 1, "=B1*2");
        book.sheets[0].recalc();
        let mut app = App::new(book, None);
        let screen = render(&mut app, 60, 12);
        assert!(screen.contains("A1"));
        assert!(screen.contains("Item"));
        assert!(screen.contains("25"));
        assert!(screen.contains("[untitled]"));

        app.cursor = (50, 30);
        let screen = render(&mut app, 60, 12);
        assert!(screen.contains("AE51"));
        assert!(app.top > 0 && app.left > 0);
    }

    #[test]
    fn tiny_terminals_and_overlays_do_not_panic() {
        let mut app = App::new(Workbook::new(), None);
        app.mode = Mode::Help;
        for (w, h) in [(1, 1), (10, 3), (30, 5), (80, 24)] {
            render(&mut app, w, h);
        }
    }
}
