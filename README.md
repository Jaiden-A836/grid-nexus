# Grid-Nexus

A lightweight, keyboard-driven terminal spreadsheet written in Rust. It edits cells, calculates formulas, and saves to a simple native format or CSV.

## Mouse

Everything has a button in the toolbar. Click a cell to select it, drag to select a range, double-click to edit, click a column letter or row number to select it, click the formula bar to edit, use the wheel to scroll (Shift for sideways), and click a sheet chip or `+` at the bottom.

## Build and run

Requires a recent stable Rust toolchain (edition 2024).

```bash
cargo build --release
./target/release/grid-nexus [file.gnx | file.csv]
```

A path that does not exist yet is created on first save. Without a path, Grid-Nexus starts with an empty workbook.

## Shortcuts

Press `F1` in the app for the full list.

| Action | Keys |
| --- | --- |
| Move | Arrows, `PgUp`/`PgDn`, `Home`/`End`, `Ctrl+Home`/`Ctrl+End` |
| Select range | `Shift` + arrows |
| Edit cell | Type, or `Enter`/`F2`. `Enter` commits down, `Tab` right, `Esc` cancels |
| Clear | `Delete` |
| Copy / cut / paste | `Ctrl+C` / `Ctrl+X` / `Ctrl+V` |
| Undo / redo | `Ctrl+Z` / `Ctrl+Y` |
| Insert / delete row | `Ctrl+R` / `Ctrl+D` |
| Insert / delete column | `Ctrl+L` / `Ctrl+K` |
| Find / next match | `Ctrl+F` / `F3` |
| Sheets | `Ctrl+T` new, `Ctrl+W` delete, `F5`/`F6` previous/next |
| File | `Ctrl+N` new, `Ctrl+O` open, `Ctrl+S` save, `Ctrl+A` save as, `Ctrl+Q` quit |

Quitting, opening, or creating a file with unsaved changes asks for confirmation, as does overwriting an existing file.

## Formulas

Formulas start with `=` and support `+ - * / ^`, parentheses, cell references (`A1`, `$B$2`), and ranges (`A1:B5`). Results recalculate automatically.

Functions: `SUM`, `AVERAGE`, `MIN`, `MAX`, `COUNT`, `ABS`, `ROUND`.

Errors are shown in the cell: `#DIV/0!`, `#REF!`, `#NAME?`, `#VALUE!`, `#CYCLE!`, `#ERROR!`.

Plain input is a number when it is unambiguous. Values with leading zeros (`007`) or more than 15 digits stay text, and a leading `'` forces text.

## File formats

- **`.gnx`** — native format. JSON holding every sheet and each cell exactly as typed, so formulas are preserved.
- **`.csv`** — imported as one sheet and exported from the active sheet. Cells are written as typed, so formulas stay formulas.

Save As adds `.gnx` when the name has no extension. Pasting tab-separated text from the terminal fills cells.

## Limitations

- Formulas cannot reference other sheets.
- Cut-and-paste does not update formulas elsewhere that point at the moved cells.
- Copy and paste use an internal clipboard, not the system clipboard.
- XLSX is not supported.
