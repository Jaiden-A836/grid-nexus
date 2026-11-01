//! A set of worksheets and the native `.gnx` file format (JSON).

use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::fileio;
use crate::formula::{MAX_COLS, MAX_ROWS};
use crate::sheet::Sheet;

const VERSION: u32 = 1;

#[derive(Debug, Clone)]
pub struct Workbook {
    pub sheets: Vec<Sheet>,
}

#[derive(Serialize, Deserialize)]
struct FileData {
    version: u32,
    sheets: Vec<SheetData>,
}

#[derive(Serialize, Deserialize)]
struct SheetData {
    name: String,
    cells: Vec<CellData>,
}

#[derive(Serialize, Deserialize)]
struct CellData {
    row: usize,
    col: usize,
    value: String,
}

impl Workbook {
    pub fn new() -> Workbook {
        Workbook {
            sheets: vec![Sheet::new("Sheet1")],
        }
    }

    /// Next unused name of the form `SheetN`.
    pub fn next_sheet_name(&self) -> String {
        (self.sheets.len() + 1..)
            .map(|n| format!("Sheet{n}"))
            .find(|name| self.sheets.iter().all(|s| &s.name != name))
            .unwrap_or_default()
    }

    /// Opens a native file, or a CSV file as a single sheet.
    pub fn load(path: &Path) -> Result<Workbook> {
        let bytes = fileio::read_file(path)?;
        if is_csv(path) {
            let name = path
                .file_stem()
                .map_or_else(|| "Sheet1".to_owned(), |s| s.to_string_lossy().into_owned());
            let sheet = Sheet::from_csv(&name, &bytes)
                .with_context(|| format!("invalid CSV {}", path.display()))?;
            return Ok(Workbook {
                sheets: vec![sheet],
            });
        }
        Workbook::from_bytes(&bytes).with_context(|| format!("cannot open {}", path.display()))
    }

    /// Saves natively, or exports the sheet at `active` when `path` ends in `.csv`.
    pub fn save(&self, active: usize, path: &Path) -> Result<()> {
        let bytes = if is_csv(path) {
            self.sheets[active].to_csv()?
        } else {
            self.to_bytes()?
        };
        fileio::write_atomic(path, &bytes)
    }

    fn to_bytes(&self) -> Result<Vec<u8>> {
        let sheets = self
            .sheets
            .iter()
            .map(|sheet| {
                let mut cells: Vec<CellData> = sheet
                    .cells()
                    .map(|((row, col), value)| CellData {
                        row,
                        col,
                        value: value.to_owned(),
                    })
                    .collect();
                cells.sort_by_key(|c| (c.row, c.col));
                SheetData {
                    name: sheet.name.clone(),
                    cells,
                }
            })
            .collect();
        let data = FileData {
            version: VERSION,
            sheets,
        };
        Ok(serde_json::to_vec_pretty(&data)?)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Workbook> {
        let data: FileData = serde_json::from_slice(bytes)
            .context("not a valid Grid-Nexus file (expected JSON written by Grid-Nexus)")?;
        if data.version != VERSION {
            bail!("unsupported file version {}", data.version);
        }
        if data.sheets.is_empty() {
            bail!("file contains no sheets");
        }
        let mut sheets = Vec::with_capacity(data.sheets.len());
        for sd in data.sheets {
            let mut sheet = Sheet::new(sd.name);
            for cell in sd.cells {
                if cell.row >= MAX_ROWS || cell.col >= MAX_COLS {
                    bail!("cell outside supported size in sheet {}", sheet.name);
                }
                sheet.set(cell.row, cell.col, &cell.value);
            }
            sheet.recalc();
            sheets.push(sheet);
        }
        Ok(Workbook { sheets })
    }
}

pub fn is_csv(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("csv"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_round_trip_keeps_formulas_and_sheets() {
        let mut book = Workbook::new();
        book.sheets[0].set(0, 0, "3");
        book.sheets[0].set(1, 2, "=A1*2");
        book.sheets.push(Sheet::new("Other"));
        book.sheets[1].set(0, 0, "text, with \"quotes\"");
        for s in &mut book.sheets {
            s.recalc();
        }
        let loaded = Workbook::from_bytes(&book.to_bytes().unwrap()).unwrap();
        assert_eq!(loaded.sheets.len(), 2);
        assert_eq!(loaded.sheets[0].raw(1, 2), "=A1*2");
        assert_eq!(loaded.sheets[0].display(1, 2), "6");
        assert_eq!(loaded.sheets[1].name, "Other");
        assert_eq!(loaded.sheets[1].raw(0, 0), "text, with \"quotes\"");
    }

    #[test]
    fn files_round_trip_on_disk() {
        let dir = std::env::temp_dir().join(format!("grid-nexus-book-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut book = Workbook::new();
        book.sheets[0].set(0, 0, "1");
        book.sheets[0].set(0, 1, "=A1+1");
        book.sheets[0].recalc();

        let native = dir.join("a.gnx");
        book.save(0, &native).unwrap();
        assert_eq!(
            Workbook::load(&native).unwrap().sheets[0].display(0, 1),
            "2"
        );

        let csv = dir.join("a.csv");
        book.save(0, &csv).unwrap();
        assert_eq!(std::fs::read_to_string(&csv).unwrap(), "1,=A1+1\n");
        let loaded = Workbook::load(&csv).unwrap();
        assert_eq!(loaded.sheets[0].name, "a");
        assert_eq!(loaded.sheets[0].display(0, 1), "2");

        std::fs::write(dir.join("bad.gnx"), "garbage").unwrap();
        assert!(Workbook::load(&dir.join("bad.gnx")).is_err());
        assert!(Workbook::load(&dir.join("missing.gnx")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rejects_invalid_files() {
        assert!(Workbook::from_bytes(b"not json").is_err());
        assert!(Workbook::from_bytes(br#"{"version":9,"sheets":[]}"#).is_err());
        assert!(Workbook::from_bytes(br#"{"version":1,"sheets":[]}"#).is_err());
        let far = br#"{"version":1,"sheets":[{"name":"a","cells":[{"row":999999999,"col":0,"value":"x"}]}]}"#;
        assert!(Workbook::from_bytes(far).is_err());
    }

    #[test]
    fn sheet_names_are_unique() {
        let mut book = Workbook::new();
        book.sheets.push(Sheet::new("Sheet3"));
        assert_eq!(book.next_sheet_name(), "Sheet4");
    }
}
