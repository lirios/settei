// SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
// SPDX-License-Identifier: GPL-3.0-or-later

//! Compiles `*.settei.xml` and `*.settei.override` files into `settei-schemas.compiled`.

use std::fs;
use std::io;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use settei::qml_lint;
use settei::schema::{COMPILED_FILE_NAME, CompiledSchemas, is_compiled_file};

/// Compile *.settei.xml and *.settei.override files into settei-schemas.compiled.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Directory containing the schema and override files
    directory: PathBuf,

    /// Where to write settei-schemas.compiled (default: DIRECTORY)
    #[arg(long, value_name = "DIR")]
    targetdir: Option<PathBuf>,

    /// Abort on any error instead of skipping the offending file or override
    #[arg(long)]
    strict: bool,

    /// Validate only; write nothing
    #[arg(long)]
    dry_run: bool,

    /// Also check the Settings blocks of the QML files below this directory
    #[arg(long, value_name = "DIR")]
    qml_dir: Option<PathBuf>,
}

fn main() -> ExitCode {
    match run(Args::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: Args) -> Result<(), String> {
    let compiled =
        CompiledSchemas::compile_dir(&args.directory, args.strict).map_err(|e| e.to_string())?;
    for warning in &compiled.warnings {
        eprintln!("warning: {warning}");
    }

    if let Some(qml_dir) = &args.qml_dir {
        if let Err(errors) = qml_lint::validate_qml_dir(qml_dir, &compiled) {
            for error in &errors {
                eprintln!("{error}");
            }
            return Err(format!("{} QML error(s)", errors.len()));
        }
    }

    if args.dry_run {
        return Ok(());
    }

    let target = args.targetdir.unwrap_or(args.directory);
    if compiled.schemas.is_empty() {
        eprintln!("No schemas found: nothing to compile.");
        // Do not leave schemas behind that no longer exist.
        let stale = target.join(COMPILED_FILE_NAME);
        if is_compiled_file(&stale) {
            match fs::remove_file(&stale) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => {
                    return Err(format!("{}: {e}", stale.display()));
                }
                _ => eprintln!("Removed {}.", stale.display()),
            }
        }
        return Ok(());
    }
    compiled.write_to_dir(&target).map_err(|e| e.to_string())?;
    Ok(())
}
