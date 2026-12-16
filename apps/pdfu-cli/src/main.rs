//! `pdfu`: operaciones PDF desde la terminal.
//!
//! La CLI usa los mismos crates que la GUI. Sirve para scripts y procesos por
//! lotes, y como forma rápida de probar cada hito sin interfaz gráfica.

// Escribir en stdout es el propósito de una CLI.
#![allow(clippy::print_stdout)]

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Context as _;
use clap::{Parser, Subcommand};
use pdfu_document::Document;

#[derive(Debug, Parser)]
#[command(name = "pdfu", version, about = "Utilidad PDF en Rust puro")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Muestra información básica de un PDF.
    Info {
        /// Archivo PDF.
        file: PathBuf,
    },
}

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .init();

    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> anyhow::Result<()> {
    match cli.command {
        Command::Info { file } => {
            let document =
                Document::open(&file).with_context(|| format!("cannot open {}", file.display()))?;
            println!("file:    {}", file.display());
            println!("version: {}", document.version());
            println!("size:    {} bytes", document.byte_len());
        }
    }
    Ok(())
}
