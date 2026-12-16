//! `pdfu`: operaciones PDF desde la terminal.
//!
//! La CLI usa los mismos crates que la GUI. Sirve para scripts y procesos por
//! lotes, y como forma rápida de probar cada hito sin interfaz gráfica.

use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context as _, bail};
use clap::{Parser, Subcommand};
use pdfu_document::Document;
use pdfu_syntax::{File, ObjectId, XrefEntry};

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
    /// Vuelca el trailer y los objetos en sintaxis PDF (para depurar).
    Objects {
        /// Archivo PDF.
        file: PathBuf,
        /// Mostrar solo este número de objeto.
        #[arg(long, short)]
        number: Option<u32>,
    },
    /// Escribe en la salida estándar los datos de un stream, decodificados.
    Stream {
        /// Archivo PDF.
        file: PathBuf,
        /// Número del objeto stream.
        number: u32,
        /// Escribir los datos tal como están en el archivo, sin aplicar filtros.
        #[arg(long)]
        raw: bool,
    },
}

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_writer(io::stderr)
        .init();

    let mut stdout = BufWriter::new(io::stdout().lock());
    let result = run(Cli::parse(), &mut stdout).and_then(|()| Ok(stdout.flush()?));

    match result {
        Ok(()) => ExitCode::SUCCESS,
        // `pdfu objects x.pdf | head`: cerrar la tubería no es un error.
        Err(error) if is_broken_pipe(&error) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn is_broken_pipe(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<io::Error>()
        .is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe)
}

fn run(cli: Cli, out: &mut impl Write) -> anyhow::Result<()> {
    match cli.command {
        Command::Info { file } => info(&file, out),
        Command::Objects { file, number } => objects(&file, number, out),
        Command::Stream { file, number, raw } => stream(&file, number, raw, out),
    }
}

fn info(path: &Path, out: &mut impl Write) -> anyhow::Result<()> {
    let document =
        Document::open(path).with_context(|| format!("cannot open {}", path.display()))?;
    writeln!(out, "file:    {}", path.display())?;
    writeln!(out, "version: {}", document.version())?;
    writeln!(out, "size:    {} bytes", document.byte_len())?;
    Ok(())
}

fn open_file(path: &Path) -> anyhow::Result<File> {
    let bytes = std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    let file = File::parse(bytes).with_context(|| format!("cannot parse {}", path.display()))?;
    if file.is_recovered() {
        eprintln!("note: damaged cross-reference table, rebuilt by scanning the file");
    }
    Ok(file)
}

/// Objetos en uso de la xref (también los comprimidos en object streams),
/// todos o solo el número `only`.
fn in_use_ids(file: &File, only: Option<u32>) -> Vec<ObjectId> {
    file.xref()
        .iter()
        .filter(|(number, _)| only.is_none_or(|n| n == *number))
        .filter_map(|(number, entry)| match entry {
            XrefEntry::InUse { generation, .. } => Some(ObjectId::new(number, generation)),
            XrefEntry::Compressed { .. } => Some(ObjectId::new(number, 0)),
            _ => None,
        })
        .collect()
}

fn objects(path: &Path, only: Option<u32>, out: &mut impl Write) -> anyhow::Result<()> {
    let file = open_file(path)?;
    let ids = in_use_ids(&file, only);

    match only {
        Some(number) if ids.is_empty() => bail!("object {number} is not in use in the xref"),
        Some(_) => {}
        None => writeln!(out, "trailer\n{}\n", file.trailer())?,
    }

    let mut failures = 0usize;
    for id in ids {
        match file.get(id) {
            Ok(object) => writeln!(out, "{id} obj\n{object}\nendobj\n")?,
            Err(error) => {
                failures += 1;
                eprintln!("error: object {id}: {error}");
            }
        }
    }
    if failures > 0 {
        bail!("{failures} object(s) could not be read");
    }
    Ok(())
}

fn stream(path: &Path, number: u32, raw: bool, out: &mut impl Write) -> anyhow::Result<()> {
    let file = open_file(path)?;
    let Some(&id) = in_use_ids(&file, Some(number)).first() else {
        bail!("object {number} is not in use in the xref");
    };
    let object = file
        .get(id)
        .with_context(|| format!("cannot read object {id}"))?;
    let Some(stream) = object.as_stream() else {
        bail!("object {id} is not a stream");
    };

    if raw {
        let data = file
            .raw_stream_data(stream)
            .context("stream data outside the file")?;
        out.write_all(data)?;
        return Ok(());
    }

    let decoded = file
        .decode_stream(stream)
        .with_context(|| format!("cannot decode object {id}"))?;
    out.write_all(&decoded.data)?;
    if !decoded.is_complete() {
        let pending: Vec<&str> = decoded.remaining.iter().map(|s| s.filter.name()).collect();
        eprintln!("note: filters left undecoded: {}", pending.join(", "));
    }
    Ok(())
}
