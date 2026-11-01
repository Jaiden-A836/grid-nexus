//! A single worksheet: raw cell input, computed values, structure edits and CSV.

use std::collections::{HashMap, HashSet};

use anyhow::{Result, bail};

use crate::formula::{self, CellError, CellRef, Lookup, MAX_COLS, MAX_ROWS, Value};

pub type Pos = (usize, usize);

const MAX_CHAIN: usize = 1_000;
static EMPTY: Value = Value::Empty;

#[derive(Debug, Clone, Default)]
pub struct Sheet {
    pub name: String,
    raw: HashMap<Pos, String>,
    values: HashMap<Pos, Value>,
}

/// Interprets non-formula input: numbers stay numbers, a leading `'` forces text.
fn literal(text: &str) -> Value {
    if let Some(rest) = text.strip_prefix('\'') {
        return Value::Text(rest.to_owned());
    }
    let digits = text.trim_start_matches(['+', '-']);
    let numeric = text
        .chars()
        .all(|c| c.is_ascii_digit() || ".-+eE".contains(c));
    // Identifiers such as "007" or long account numbers must keep every digit.
    let identifier_like =
        (digits.len() > 1 && digits.starts_with('0') && !digits.starts_with("0."))
            || digits.bytes().take_while(u8::is_ascii_digit).count() > 15;
    match text.parse::<f64>() {
        Ok(n) if numeric && n.is_finite() && !identifier_like => Value::Num(n),
        _ => Value::Text(text.to_owned()),
    }
}

/// Number text without float noise: integers plain, decimals trimmed.
pub fn format_number(n: f64) -> String {
    if n == n.trunc() && n.abs() < 1e15 {
        return format!("{}", n as i64);
    }
    if n.abs() >= 1e15 || n.abs() < 1e-6 {
        return format!("{n:e}");
    }
    let s = format!("{n:.10}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

struct Calc<'a> {
    raw: &'a HashMap<Pos, String>,
    done: HashMap<Pos, Value>,
    visiting: HashSet<Pos>,
}

impl Lookup for Calc<'_> {
    fn value(&mut self, row: usize, col: usize) -> Value {
        let pos = (row, col);
        if let Some(v) = self.done.get(&pos) {
            return v.clone();
        }
        let Some(text) = self.raw.get(&pos) else {
            return Value::Empty;
        };
        let value = match text.strip_prefix('=') {
            None => literal(text),
            Some(_) if self.visiting.len() >= MAX_CHAIN || !self.visiting.insert(pos) => {
                return Value::Err(CellError::Cycle);
            }
            Some(src) => {
                let result = formula::parse(src).and_then(|e| formula::eval(&e, self));
                self.visiting.remove(&pos);
                match result {
                    Ok(n) => Value::Num(n),
                    Err(e) => Value::Err(e),
                }
            }
        };
        self.done.insert(pos, value.clone());
        value
    }
}

impl Sheet {
    pub fn new(name: impl Into<String>) -> Sheet {
        Sheet {
            name: name.into(),
            ..Sheet::default()
        }
    }

    /// Text exactly as typed (formulas start with `=`).
    pub fn raw(&self, row: usize, col: usize) -> &str {
        self.raw.get(&(row, col)).map_or("", String::as_str)
    }

    pub fn value(&self, row: usize, col: usize) -> &Value {
        self.values.get(&(row, col)).unwrap_or(&EMPTY)
    }

    pub fn display(&self, row: usize, col: usize) -> String {
        match self.value(row, col) {
            Value::Empty => String::new(),
            Value::Num(n) => format_number(*n),
            Value::Text(t) => t.clone(),
            Value::Err(e) => e.to_string(),
        }
    }

    /// Non-empty cells in no particular order.
    pub fn cells(&self) -> impl Iterator<Item = (Pos, &str)> {
        self.raw.iter().map(|(&p, s)| (p, s.as_str()))
    }

    /// Rows and columns spanned by non-empty cells.
    pub fn extent(&self) -> (usize, usize) {
        self.raw
            .keys()
            .fold((0, 0), |(r, c), &(pr, pc)| (r.max(pr + 1), c.max(pc + 1)))
    }

    /// Sets a cell without recalculating; call [`Sheet::recalc`] after a batch of edits.
    pub fn set(&mut self, row: usize, col: usize, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            self.raw.remove(&(row, col));
        } else {
            self.raw.insert((row, col), text.to_owned());
        }
    }

    pub fn recalc(&mut self) {
        let mut calc = Calc {
            raw: &self.raw,
            done: HashMap::with_capacity(self.raw.len()),
            visiting: HashSet::new(),
        };
        for &(row, col) in self.raw.keys() {
            calc.value(row, col);
        }
        self.values = calc.done;
    }

    /// Moves cells through `map` (`None` drops a cell) and rewrites formula references.
    fn remap(&mut self, map: impl Fn(Pos) -> Option<Pos>) {
        let ref_map = |r: CellRef| map((r.row, r.col)).map(|(row, col)| CellRef { row, col, ..r });
        let old = std::mem::take(&mut self.raw);
        for (pos, text) in old {
            let Some(new_pos) = map(pos) else { continue };
            let text = match text.strip_prefix('=') {
                Some(src) => format!("={}", formula::rewrite_refs(src, ref_map)),
                None => text,
            };
            self.raw.insert(new_pos, text);
        }
        self.recalc();
    }

    pub fn insert_row(&mut self, at: usize) -> Result<()> {
        if self.extent().0 >= MAX_ROWS {
            bail!("sheet is full ({MAX_ROWS} rows)");
        }
        self.remap(|(r, c)| Some((if r >= at { r + 1 } else { r }, c)));
        Ok(())
    }

    pub fn delete_row(&mut self, at: usize) {
        self.remap(|(r, c)| match r {
            r if r == at => None,
            r if r > at => Some((r - 1, c)),
            r => Some((r, c)),
        });
    }

    pub fn insert_col(&mut self, at: usize) -> Result<()> {
        if self.extent().1 >= MAX_COLS {
            bail!("sheet is full ({MAX_COLS} columns)");
        }
        self.remap(|(r, c)| Some((r, if c >= at { c + 1 } else { c })));
        Ok(())
    }

    pub fn delete_col(&mut self, at: usize) {
        self.remap(|(r, c)| match c {
            c if c == at => None,
            c if c > at => Some((r, c - 1)),
            c => Some((r, c)),
        });
    }

    pub fn from_csv(name: &str, bytes: &[u8]) -> Result<Sheet> {
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
        let mut reader = csv::ReaderBuilder::new()
            .has_headers(false)
            .flexible(true)
            .from_reader(bytes);
        let mut sheet = Sheet::new(name);
        for (row, record) in reader.records().enumerate() {
            let record = record?;
            if row >= MAX_ROWS || record.len() > MAX_COLS {
                bail!("CSV exceeds {MAX_ROWS} rows or {MAX_COLS} columns");
            }
            for (col, field) in record.iter().enumerate() {
                sheet.set(row, col, field);
            }
        }
        sheet.recalc();
        Ok(sheet)
    }

    /// Writes cell input as typed, so formulas survive a CSV round trip.
    pub fn to_csv(&self) -> Result<Vec<u8>> {
        let (rows, cols) = self.extent();
        let mut writer = csv::Writer::from_writer(Vec::new());
        for row in 0..rows {
            writer.write_record((0..cols).map(|col| self.raw(row, col)))?;
        }
        Ok(writer.into_inner()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(cells: &[(usize, usize, &str)]) -> Sheet {
        let mut s = Sheet::new("S");
        for &(r, c, t) in cells {
            s.set(r, c, t);
        }
        s.recalc();
        s
    }

    #[test]
    fn interprets_input() {
        let s = sheet(&[
            (0, 0, "42"),
            (0, 1, "hello"),
            (0, 2, "'7"),
            (0, 3, "nan"),
            (0, 4, " 1.5 "),
        ]);
        assert_eq!(s.value(0, 0), &Value::Num(42.0));
        assert_eq!(s.value(0, 1), &Value::Text("hello".into()));
        assert_eq!(s.value(0, 2), &Value::Text("7".into()));
        assert_eq!(s.value(0, 3), &Value::Text("nan".into()));
        assert_eq!(s.value(0, 4), &Value::Num(1.5));
    }

    #[test]
    fn identifiers_keep_their_digits() {
        let s = sheet(&[
            (0, 0, "007"),
            (0, 1, "12345678901234567890"),
            (0, 2, "0.5"),
            (0, 3, "0"),
            (0, 4, "-3"),
        ]);
        assert_eq!(s.display(0, 0), "007");
        assert_eq!(s.display(0, 1), "12345678901234567890");
        assert_eq!(s.value(0, 2), &Value::Num(0.5));
        assert_eq!(s.value(0, 3), &Value::Num(0.0));
        assert_eq!(s.value(0, 4), &Value::Num(-3.0));
    }

    #[test]
    fn recalculates_dependents() {
        let mut s = sheet(&[(0, 0, "2"), (0, 1, "=A1*3"), (0, 2, "=SUM(A1:B1)")]);
        assert_eq!(s.display(0, 2), "8");
        s.set(0, 0, "4");
        s.recalc();
        assert_eq!(s.display(0, 2), "16");
    }

    #[test]
    fn reports_cycles_and_errors() {
        let s = sheet(&[
            (0, 0, "=B1"),
            (0, 1, "=A1"),
            (1, 0, "=1/0"),
            (2, 0, "=A2+1"),
            (3, 0, "=1+"),
        ]);
        assert_eq!(s.display(0, 0), "#CYCLE!");
        assert_eq!(s.display(0, 1), "#CYCLE!");
        assert_eq!(s.display(1, 0), "#DIV/0!");
        assert_eq!(s.display(2, 0), "#DIV/0!");
        assert_eq!(s.display(3, 0), "#ERROR!");
    }

    #[test]
    fn long_chains_do_not_overflow_the_stack() {
        let mut s = Sheet::new("S");
        s.set(0, 0, "1");
        for r in 1..5000 {
            s.set(r, 0, &format!("=A{r}+1"));
        }
        s.recalc();
        assert_eq!(s.display(4999, 0), "#CYCLE!");
    }

    #[test]
    fn formats_numbers() {
        assert_eq!(format_number(3.0), "3");
        assert_eq!(format_number(-0.0), "0");
        assert_eq!(format_number(0.1 + 0.2), "0.3");
        assert_eq!(format_number(2.5), "2.5");
        assert_eq!(format_number(1e20), "1e20");
    }

    #[test]
    fn row_and_column_edits_keep_references() {
        let mut s = sheet(&[
            (0, 0, "1"),
            (1, 0, "2"),
            (2, 0, "=SUM(A1:A2)"),
            (0, 1, "=A3"),
        ]);
        s.insert_row(0).unwrap();
        assert_eq!(s.raw(3, 0), "=SUM(A2:A3)");
        assert_eq!(s.raw(1, 1), "=A4");
        assert_eq!(s.display(3, 0), "3");
        s.delete_row(1);
        assert_eq!(s.raw(2, 0), "=SUM(#REF!:A2)");
        assert_eq!(s.display(2, 0), "#REF!");

        let mut s = sheet(&[(0, 0, "5"), (0, 1, "=A1")]);
        s.insert_col(0).unwrap();
        assert_eq!(s.raw(0, 2), "=B1");
        s.delete_col(1);
        assert_eq!(s.display(0, 1), "#REF!");
    }

    #[test]
    fn csv_round_trip() {
        let input = b"name,qty\n\"a,b\",2\nx,=B2*2\n";
        let s = Sheet::from_csv("t", input).unwrap();
        assert_eq!(s.raw(1, 0), "a,b");
        assert_eq!(s.display(2, 1), "4");
        let out = s.to_csv().unwrap();
        let again = Sheet::from_csv("t", &out).unwrap();
        assert_eq!(again.raw(1, 0), "a,b");
        assert_eq!(again.raw(2, 1), "=B2*2");
        assert!(Sheet::from_csv("t", b"a,\xFF\n").is_err());
    }
}
