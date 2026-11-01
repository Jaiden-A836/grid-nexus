//! Cell addressing plus a small formula parser and evaluator.
//!
//! No existing crate was a good fit: `xlformula_engine` is unmaintained and resolves
//! references through its own data model, and `ironcalc` is a full spreadsheet engine.
//! Formulas here need only arithmetic, cell/range references and a few functions.

use std::fmt;

pub const MAX_ROWS: usize = 100_000;
pub const MAX_COLS: usize = 1_000;
const MAX_DEPTH: usize = 64;
const MAX_RANGE_CELLS: usize = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellError {
    Parse,
    Div0,
    Ref,
    Name,
    Value,
    Cycle,
}

impl CellError {
    pub fn as_str(self) -> &'static str {
        match self {
            CellError::Parse => "#ERROR!",
            CellError::Div0 => "#DIV/0!",
            CellError::Ref => "#REF!",
            CellError::Name => "#NAME?",
            CellError::Value => "#VALUE!",
            CellError::Cycle => "#CYCLE!",
        }
    }
}

impl fmt::Display for CellError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Spreadsheet column letters for a zero-based index (0 -> "A", 26 -> "AA").
pub fn col_name(mut col: usize) -> String {
    let mut out = Vec::new();
    loop {
        out.push(b'A' + (col % 26) as u8);
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

/// Display name of a cell, such as `B7`.
pub fn cell_name(row: usize, col: usize) -> String {
    format!("{}{}", col_name(col), row + 1)
}

/// A reference such as `A1` or `$B$2`, zero-based.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellRef {
    pub row: usize,
    pub col: usize,
    pub abs_row: bool,
    pub abs_col: bool,
}

impl fmt::Display for CellRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}{}{}{}",
            if self.abs_col { "$" } else { "" },
            col_name(self.col),
            if self.abs_row { "$" } else { "" },
            self.row + 1
        )
    }
}

/// Parses `A1`, `$A1`, `A$1` or `$A$1` (case-insensitive); `None` if out of bounds.
pub fn parse_ref(text: &str) -> Option<CellRef> {
    let (abs_col, rest) = match text.strip_prefix('$') {
        Some(r) => (true, r),
        None => (false, text),
    };
    let letters = rest.chars().take_while(char::is_ascii_alphabetic).count();
    if letters == 0 || letters > 3 {
        return None;
    }
    let (letters, rest) = rest.split_at(letters);
    let (abs_row, digits) = match rest.strip_prefix('$') {
        Some(r) => (true, r),
        None => (false, rest),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let col = letters.bytes().fold(0usize, |n, b| {
        n * 26 + (b.to_ascii_uppercase() - b'A') as usize + 1
    }) - 1;
    let row = digits.parse::<usize>().ok()?.checked_sub(1)?;
    (row < MAX_ROWS && col < MAX_COLS).then_some(CellRef {
        row,
        col,
        abs_row,
        abs_col,
    })
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Ref(CellRef),
    RefErr,
    Func(String),
    Op(char),
    LParen,
    RParen,
    Comma,
    Colon,
}

struct Token {
    tok: Tok,
    start: usize,
    end: usize,
}

fn tokenize(src: &str) -> Result<Vec<Token>, CellError> {
    let bytes = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        let start = i;
        let tok = match b {
            b' ' | b'\t' => {
                i += 1;
                continue;
            }
            b'+' | b'-' | b'*' | b'/' | b'^' => {
                i += 1;
                Tok::Op(b as char)
            }
            b'(' => {
                i += 1;
                Tok::LParen
            }
            b')' => {
                i += 1;
                Tok::RParen
            }
            b',' => {
                i += 1;
                Tok::Comma
            }
            b':' => {
                i += 1;
                Tok::Colon
            }
            b'#' if src[i..].starts_with("#REF!") => {
                i += 5;
                Tok::RefErr
            }
            b'0'..=b'9' | b'.' => {
                while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                    i += 1;
                }
                if i < bytes.len() && matches!(bytes[i], b'e' | b'E') {
                    let mut j = i + 1;
                    if j < bytes.len() && matches!(bytes[j], b'+' | b'-') {
                        j += 1;
                    }
                    if j < bytes.len() && bytes[j].is_ascii_digit() {
                        while j < bytes.len() && bytes[j].is_ascii_digit() {
                            j += 1;
                        }
                        i = j;
                    }
                }
                Tok::Num(src[start..i].parse().map_err(|_| CellError::Parse)?)
            }
            b'$' | b'A'..=b'Z' | b'a'..=b'z' => {
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'$') {
                    i += 1;
                }
                let word = &src[start..i];
                if bytes.get(i) == Some(&b'(') {
                    Tok::Func(word.to_ascii_uppercase())
                } else {
                    Tok::Ref(parse_ref(word).ok_or(CellError::Name)?)
                }
            }
            _ => return Err(CellError::Parse),
        };
        out.push(Token { tok, start, end: i });
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Num(f64),
    Ref(CellRef),
    Range(CellRef, CellRef),
    RefErr,
    Neg(Box<Expr>),
    Bin(char, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).cloned();
        self.pos += 1;
        t
    }

    fn eat(&mut self, want: &Tok) -> bool {
        if self.peek() == Some(want) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expr(&mut self, depth: usize) -> Result<Expr, CellError> {
        let mut left = self.term(depth)?;
        while let Some(&Tok::Op(op @ ('+' | '-'))) = self.peek() {
            self.pos += 1;
            left = Expr::Bin(op, Box::new(left), Box::new(self.term(depth)?));
        }
        Ok(left)
    }

    fn term(&mut self, depth: usize) -> Result<Expr, CellError> {
        let mut left = self.unary(depth)?;
        while let Some(&Tok::Op(op @ ('*' | '/'))) = self.peek() {
            self.pos += 1;
            left = Expr::Bin(op, Box::new(left), Box::new(self.unary(depth)?));
        }
        Ok(left)
    }

    fn unary(&mut self, depth: usize) -> Result<Expr, CellError> {
        if depth > MAX_DEPTH {
            return Err(CellError::Parse);
        }
        match self.peek() {
            Some(Tok::Op('-')) => {
                self.pos += 1;
                Ok(Expr::Neg(Box::new(self.unary(depth + 1)?)))
            }
            Some(Tok::Op('+')) => {
                self.pos += 1;
                self.unary(depth + 1)
            }
            _ => self.power(depth),
        }
    }

    fn power(&mut self, depth: usize) -> Result<Expr, CellError> {
        let base = self.atom(depth)?;
        if self.eat(&Tok::Op('^')) {
            return Ok(Expr::Bin(
                '^',
                Box::new(base),
                Box::new(self.unary(depth + 1)?),
            ));
        }
        Ok(base)
    }

    /// The cell after a `:`; `None` when it was deleted (`#REF!`).
    fn range_end(&mut self) -> Result<Option<CellRef>, CellError> {
        match self.next() {
            Some(Tok::Ref(b)) => Ok(Some(b)),
            Some(Tok::RefErr) => Ok(None),
            _ => Err(CellError::Parse),
        }
    }

    fn atom(&mut self, depth: usize) -> Result<Expr, CellError> {
        match self.next().ok_or(CellError::Parse)? {
            Tok::Num(n) => Ok(Expr::Num(n)),
            Tok::RefErr => {
                if self.eat(&Tok::Colon) {
                    self.range_end()?;
                }
                Ok(Expr::RefErr)
            }
            Tok::Ref(a) => {
                if !self.eat(&Tok::Colon) {
                    return Ok(Expr::Ref(a));
                }
                Ok(self
                    .range_end()?
                    .map_or(Expr::RefErr, |b| Expr::Range(a, b)))
            }
            Tok::LParen => {
                let inner = self.expr(depth + 1)?;
                if self.eat(&Tok::RParen) {
                    Ok(inner)
                } else {
                    Err(CellError::Parse)
                }
            }
            Tok::Func(name) => {
                if !self.eat(&Tok::LParen) {
                    return Err(CellError::Parse);
                }
                let mut args = Vec::new();
                if !self.eat(&Tok::RParen) {
                    loop {
                        args.push(self.expr(depth + 1)?);
                        if self.eat(&Tok::RParen) {
                            break;
                        }
                        if !self.eat(&Tok::Comma) {
                            return Err(CellError::Parse);
                        }
                    }
                }
                Ok(Expr::Call(name, args))
            }
            _ => Err(CellError::Parse),
        }
    }
}

/// Parses formula text without its leading `=`.
pub fn parse(src: &str) -> Result<Expr, CellError> {
    let toks = tokenize(src)?.into_iter().map(|t| t.tok).collect();
    let mut parser = Parser { toks, pos: 0 };
    let expr = parser.expr(0)?;
    if parser.pos == parser.toks.len() {
        Ok(expr)
    } else {
        Err(CellError::Parse)
    }
}

/// What a cell holds, as seen by a formula.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Empty,
    Num(f64),
    Text(String),
    Err(CellError),
}

/// Source of cell values for evaluation.
pub trait Lookup {
    fn value(&mut self, row: usize, col: usize) -> Value;
}

/// Evaluates a parsed formula to a number.
pub fn eval(expr: &Expr, ctx: &mut dyn Lookup) -> Result<f64, CellError> {
    let n = match expr {
        Expr::Num(n) => *n,
        Expr::RefErr => return Err(CellError::Ref),
        Expr::Ref(r) => match ctx.value(r.row, r.col) {
            Value::Empty => 0.0,
            Value::Num(n) => n,
            Value::Text(_) => return Err(CellError::Value),
            Value::Err(e) => return Err(e),
        },
        Expr::Range(..) => return Err(CellError::Value),
        Expr::Neg(e) => -eval(e, ctx)?,
        Expr::Bin(op, a, b) => {
            let (a, b) = (eval(a, ctx)?, eval(b, ctx)?);
            match op {
                '+' => a + b,
                '-' => a - b,
                '*' => a * b,
                '/' if b == 0.0 => return Err(CellError::Div0),
                '/' => a / b,
                _ => a.powf(b),
            }
        }
        Expr::Call(name, args) => call(name, args, ctx)?,
    };
    if n.is_finite() {
        Ok(n)
    } else {
        Err(CellError::Value)
    }
}

/// Gathers numbers from an argument; ranges and references skip text and blanks.
fn collect(expr: &Expr, ctx: &mut dyn Lookup, out: &mut Vec<f64>) -> Result<(), CellError> {
    let (a, b) = match expr {
        Expr::Range(a, b) => (*a, *b),
        Expr::Ref(r) => (*r, *r),
        other => {
            out.push(eval(other, ctx)?);
            return Ok(());
        }
    };
    let (r0, r1) = (a.row.min(b.row), a.row.max(b.row));
    let (c0, c1) = (a.col.min(b.col), a.col.max(b.col));
    if (r1 - r0 + 1) * (c1 - c0 + 1) > MAX_RANGE_CELLS {
        return Err(CellError::Value);
    }
    for row in r0..=r1 {
        for col in c0..=c1 {
            match ctx.value(row, col) {
                Value::Num(n) => out.push(n),
                Value::Err(e) => return Err(e),
                Value::Empty | Value::Text(_) => {}
            }
        }
    }
    Ok(())
}

fn call(name: &str, args: &[Expr], ctx: &mut dyn Lookup) -> Result<f64, CellError> {
    if matches!(name, "ABS" | "ROUND") {
        let want = if name == "ABS" { 1 } else { 2 };
        if args.len() != want {
            return Err(CellError::Value);
        }
        let x = eval(&args[0], ctx)?;
        if name == "ABS" {
            return Ok(x.abs());
        }
        let digits = eval(&args[1], ctx)?.clamp(-15.0, 15.0).trunc() as i32;
        let scale = 10f64.powi(digits);
        return Ok((x * scale).round() / scale);
    }
    if !matches!(name, "SUM" | "AVERAGE" | "MIN" | "MAX" | "COUNT") {
        return Err(CellError::Name);
    }
    let mut nums = Vec::new();
    for arg in args {
        collect(arg, ctx, &mut nums)?;
    }
    Ok(match name {
        "SUM" => nums.iter().sum(),
        "COUNT" => nums.len() as f64,
        "AVERAGE" if nums.is_empty() => return Err(CellError::Div0),
        "AVERAGE" => nums.iter().sum::<f64>() / nums.len() as f64,
        "MIN" => nums.iter().copied().reduce(f64::min).unwrap_or(0.0),
        _ => nums.iter().copied().reduce(f64::max).unwrap_or(0.0),
    })
}

/// Rewrites every cell reference in formula text (without its leading `=`). A reference
/// mapped to `None` becomes `#REF!`. Text that does not tokenize is returned unchanged.
pub fn rewrite_refs(src: &str, map: impl Fn(CellRef) -> Option<CellRef>) -> String {
    let Ok(tokens) = tokenize(src) else {
        return src.to_owned();
    };
    let mut out = String::with_capacity(src.len());
    let mut last = 0;
    for t in tokens {
        if let Tok::Ref(r) = t.tok {
            out.push_str(&src[last..t.start]);
            match map(r) {
                Some(r) => out.push_str(&r.to_string()),
                None => out.push_str("#REF!"),
            }
            last = t.end;
        }
    }
    out.push_str(&src[last..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct Grid(HashMap<(usize, usize), Value>);

    impl Lookup for Grid {
        fn value(&mut self, row: usize, col: usize) -> Value {
            self.0.get(&(row, col)).cloned().unwrap_or(Value::Empty)
        }
    }

    fn run(src: &str) -> Result<f64, CellError> {
        let mut grid = Grid(HashMap::from([
            ((0, 0), Value::Num(2.0)),
            ((1, 0), Value::Num(4.0)),
            ((2, 0), Value::Text("x".into())),
            ((0, 1), Value::Num(10.0)),
        ]));
        eval(&parse(src)?, &mut grid)
    }

    #[test]
    fn arithmetic_and_precedence() {
        assert_eq!(run("1+2*3"), Ok(7.0));
        assert_eq!(run("(1+2)*3"), Ok(9.0));
        assert_eq!(run("-2^2"), Ok(-4.0));
        assert_eq!(run("2^3^2"), Ok(512.0));
        assert_eq!(run("10/4-1"), Ok(1.5));
        assert_eq!(run("1.5e2 + 1"), Ok(151.0));
    }

    #[test]
    fn references_and_functions() {
        assert_eq!(run("A1+A2*B1"), Ok(42.0));
        assert_eq!(run("sum(A1:A3)"), Ok(6.0));
        assert_eq!(run("SUM(A1:B2, 1)"), Ok(17.0));
        assert_eq!(run("AVERAGE(A1:A2)"), Ok(3.0));
        assert_eq!(run("MIN(A1:A3,0)"), Ok(0.0));
        assert_eq!(run("MAX(A1:B1)"), Ok(10.0));
        assert_eq!(run("COUNT(A1:A3)"), Ok(2.0));
        assert_eq!(run("ROUND(2.567, 1)"), Ok(2.6));
        assert_eq!(run("ABS(-3)"), Ok(3.0));
        assert_eq!(run("C9+1"), Ok(1.0));
    }

    #[test]
    fn errors() {
        assert_eq!(run("1/0"), Err(CellError::Div0));
        assert_eq!(run("1/(A1-2)"), Err(CellError::Div0));
        assert_eq!(run("AVERAGE(C1:C2)"), Err(CellError::Div0));
        assert_eq!(run("A3+1"), Err(CellError::Value));
        assert_eq!(run("FOO(1)"), Err(CellError::Name));
        assert_eq!(run("hello"), Err(CellError::Name));
        assert_eq!(run("1+"), Err(CellError::Parse));
        assert_eq!(run("(1"), Err(CellError::Parse));
        assert_eq!(run("1 2"), Err(CellError::Parse));
        assert_eq!(run("1 $ 2"), Err(CellError::Name));
        assert_eq!(run("#REF!+1"), Err(CellError::Ref));
        assert_eq!(
            run(&format!("{}1{}", "(".repeat(500), ")".repeat(500))),
            Err(CellError::Parse)
        );
    }

    #[test]
    fn addresses() {
        assert_eq!(col_name(0), "A");
        assert_eq!(col_name(25), "Z");
        assert_eq!(col_name(26), "AA");
        assert_eq!(col_name(701), "ZZ");
        assert_eq!(col_name(702), "AAA");
        assert_eq!(cell_name(0, 1), "B1");
        let r = parse_ref("$c$12").unwrap();
        assert_eq!((r.row, r.col, r.abs_row, r.abs_col), (11, 2, true, true));
        assert_eq!(r.to_string(), "$C$12");
        assert!(parse_ref("A0").is_none());
        assert!(parse_ref("1A").is_none());
        assert!(parse_ref("ABCD1").is_none());
    }

    #[test]
    fn rewriting_references() {
        let shift = |r: CellRef| {
            Some(CellRef {
                row: if r.abs_row { r.row } else { r.row + 1 },
                ..r
            })
        };
        assert_eq!(rewrite_refs("A1+SUM(B2:$C$3)", shift), "A2+SUM(B3:$C$3)");
        assert_eq!(rewrite_refs("A1 + B1", |_| None), "#REF! + #REF!");
        assert_eq!(rewrite_refs("1 $ 2", shift), "1 $ 2");
    }
}
