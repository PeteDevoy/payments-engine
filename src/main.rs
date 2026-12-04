//! `payments-engine transactions.csv > accounts.csv`
//!
//! Account balances go to stdout. Skipped rows and refused transactions are reported on stderr
//! as warnings. Exit codes: 0 on success (even with warnings), 1 if the run failed, 2 for
//! wrong arguments.

use std::ffi::OsString;
use std::fmt::Display;
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::process::ExitCode;
use std::thread;

use payments_engine::csv_io::chunked::{ChunkedReader, CHUNK_SIZE};
use payments_engine::csv_io::input::{InputError, Row, TransactionReader};
use payments_engine::csv_io::output::{write_accounts, OutputError};
use payments_engine::engine::Engine;
use thiserror::Error;

#[derive(Debug, Error)]
enum CliError {
    #[error("usage: payments-engine <transactions.csv>")]
    Usage,
    #[error("cannot open {}: {source}", path.display())]
    Open { path: PathBuf, source: io::Error },
    #[error(transparent)]
    Input(#[from] InputError),
    #[error(transparent)]
    Output(#[from] OutputError),
    #[error("failed to write warnings: {0}")]
    Warnings(io::Error),
}

fn main() -> ExitCode {
    match run(std::env::args_os().skip(1)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            // swallow stderr write failure; lean on OS and error exit code instead
            let _ = writeln!(io::stderr(), "error: {error}");
            match error {
                CliError::Usage => ExitCode::from(2),
                _ => ExitCode::FAILURE,
            }
        }
    }
}

fn run(args: impl Iterator<Item = OsString>) -> Result<(), CliError> {
    let path = parse_args(args)?;
    let file = open(path.clone())?;
    // A file can be split and parsed in parallel; a pipe, such as `/dev/stdin`, cannot.
    let engine = if file.metadata().is_ok_and(|metadata| metadata.is_file()) {
        let open_again = move || File::open(&path);
        apply_all(ChunkedReader::new(file, open_again, workers(), CHUNK_SIZE)?)?
    } else {
        apply_all(TransactionReader::new(file)?)?
    };
    write_accounts(io::stdout().lock(), engine.accounts())?;
    Ok(())
}

/// The input path: the first and only argument.
fn parse_args(mut args: impl Iterator<Item = OsString>) -> Result<PathBuf, CliError> {
    match (args.next(), args.next()) {
        (Some(path), None) => Ok(PathBuf::from(path)),
        _ => Err(CliError::Usage),
    }
}

fn open(path: PathBuf) -> Result<File, CliError> {
    File::open(&path).map_err(|source| CliError::Open { path, source })
}

/// One parsing thread per processor.
fn workers() -> NonZeroUsize {
    thread::available_parallelism().unwrap_or(NonZeroUsize::MIN)
}

/// Applies every row in input order, warning about skipped rows and refused transactions as
/// they come.
fn apply_all(reader: impl Iterator<Item = Result<Row, InputError>>) -> Result<Engine, CliError> {
    let mut engine = Engine::default();
    let mut warnings = BufWriter::new(io::stderr().lock());
    for row in reader {
        let row = match row {
            Ok(row) => row,
            Err(error @ InputError::InvalidRow { .. }) => {
                warn(&mut warnings, error)?;
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        if let Err(rejection) = engine.apply(row.transaction) {
            warn(
                &mut warnings,
                format_args!("line {}: {rejection}", row.line),
            )?;
        }
    }
    warnings.flush().map_err(CliError::Warnings)?;
    Ok(engine)
}

fn warn(warnings: &mut impl Write, message: impl Display) -> Result<(), CliError> {
    writeln!(warnings, "warning: {message}").map_err(CliError::Warnings)
}
