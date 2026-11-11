mod app;
mod fileio;
mod formula;
mod line_input;
mod sheet;
mod terminal;
mod theme;
mod ui;
mod workbook;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;

use crate::app::App;
use crate::workbook::Workbook;

#[derive(Parser)]
#[command(version, about = env!("CARGO_PKG_DESCRIPTION"))]
struct Args {
    /// Spreadsheet to open (.gnx or .csv). A path that does not exist yet is created on first save.
    file: Option<PathBuf>,
}

fn run(args: Args) -> anyhow::Result<()> {
    let mut app = match args.file {
        Some(path) if path.exists() => App::new(Workbook::load(&path)?, Some(path)),
        Some(path) => App::new(Workbook::new(), Some(path)),
        None => App::new(Workbook::new(), None),
    };
    theme::init_default();
    let (mut terminal, _guard) = terminal::start()?;
    app.run(&mut terminal)
}

fn main() -> ExitCode {
    match run(Args::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("grid-nexus: {e:#}");
            ExitCode::FAILURE
        }
    }
}
