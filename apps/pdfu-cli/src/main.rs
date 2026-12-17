//! `pdfu`: operaciones PDF desde la terminal.
//!
//! La CLI usa los mismos crates que la GUI. Sirve para scripts y procesos por
//! lotes, y como forma rápida de probar cada hito sin interfaz gráfica.

use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context as _, bail};
use clap::{Parser, Subcommand};
use pdfu_document::{Document, DocumentError, Encryption};
use pdfu_syntax::{EncryptionStatus, File, ObjectId, XrefEntry};

#[derive(Debug, Parser)]
#[command(name = "pdfu", version, about = "Utilidad PDF en Rust puro")]
struct Cli {
    /// Contraseña de usuario o de propietario de un PDF cifrado. Sin ella se
    /// prueba la contraseña vacía.
    #[arg(long, global = true, env = "PDFU_PASSWORD", hide_env_values = true)]
    password: Option<String>,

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
    /// Lista las páginas con su tamaño visible y su rotación.
    Pages {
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
        /// Escribir los datos tal como están en el archivo, sin descifrar ni
        /// aplicar filtros.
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
    let password = cli.password.as_deref();
    match cli.command {
        Command::Info { file } => info(&file, password, out),
        Command::Pages { file } => pages(&file, password, out),
        Command::Objects { file, number } => objects(&file, password, number, out),
        Command::Stream { file, number, raw } => stream(&file, password, number, raw, out),
    }
}

fn info(path: &Path, password: Option<&str>, out: &mut impl Write) -> anyhow::Result<()> {
    let document = open_document(path, password)?;
    writeln!(out, "file:      {}", path.display())?;
    writeln!(out, "version:   {}", document.version())?;
    writeln!(out, "size:      {} bytes", document.byte_len())?;
    writeln!(out, "pages:     {}", document.page_count())?;
    if let Some(page) = document.page(0) {
        writeln!(out, "page size: {}", describe_size(page.size()))?;
    }
    match document.encryption() {
        None => writeln!(out, "encrypted: no")?,
        Some(encryption) => {
            writeln!(out, "encrypted: yes ({})", describe_encryption(encryption))?;
            writeln!(out, "allowed:   {}", describe_permissions(encryption))?;
        }
    }
    Ok(())
}

/// `AES-256, R6; user password`.
fn describe_encryption(encryption: &Encryption) -> String {
    let cipher = encryption
        .cipher()
        .map_or_else(|| "unknown cipher".to_owned(), |cipher| cipher.to_string());
    let revision = encryption
        .revision()
        .map_or_else(String::new, |revision| format!(", R{revision}"));
    format!("{cipher}{revision}; {}", encryption.status())
}

/// Permisos concedidos: todos con la contraseña de propietario.
fn describe_permissions(encryption: &Encryption) -> String {
    if encryption.status() == &EncryptionStatus::OwnerPassword {
        return "all (owner password)".to_owned();
    }
    let permissions = encryption.permissions();
    let granted: Vec<&str> = [
        (permissions.can_print(), "print"),
        (permissions.can_print_high_quality(), "print high quality"),
        (permissions.can_modify(), "modify"),
        (permissions.can_copy(), "copy"),
        (permissions.can_annotate(), "annotate"),
        (permissions.can_fill_forms(), "fill forms"),
        (permissions.can_extract_for_accessibility(), "accessibility"),
        (permissions.can_assemble(), "assemble"),
    ]
    .into_iter()
    .filter_map(|(granted, name)| granted.then_some(name))
    .collect();
    if granted.is_empty() {
        "none".to_owned()
    } else {
        granted.join(", ")
    }
}

fn pages(path: &Path, password: Option<&str>, out: &mut impl Write) -> anyhow::Result<()> {
    let document = open_document(path, password)?;
    writeln!(out, "page  object    rotate  size (pt)")?;
    for (number, page) in (1..).zip(document.pages()) {
        let object = page
            .id()
            .map_or_else(|| "direct".to_owned(), |id| format!("{id} R"));
        writeln!(
            out,
            "{number:>4}  {object:<8}  {:>5}°  {}",
            page.rotation().degrees(),
            describe_size(page.size())
        )?;
    }
    Ok(())
}

fn open_document(path: &Path, password: Option<&str>) -> anyhow::Result<Document> {
    let document = match Document::open_with_password(path, password.unwrap_or("")) {
        Ok(document) => document,
        Err(DocumentError::PasswordRequired) if password.is_some() => {
            bail!("cannot open {}: incorrect password", path.display())
        }
        Err(DocumentError::PasswordRequired) => bail!(
            "cannot open {}: the document is encrypted and needs a password (use --password)",
            path.display()
        ),
        Err(error) => {
            return Err(error).with_context(|| format!("cannot open {}", path.display()));
        }
    };
    if document.file().is_recovered() {
        eprintln!("note: damaged cross-reference table, rebuilt by scanning the file");
    }
    if document.pages_recovered() {
        eprintln!("note: damaged page tree, pages found by scanning the file");
    }
    Ok(document)
}

/// `612 x 792 (Letter)`: ancho y alto en puntos, con el nombre del formato
/// si es uno habitual.
fn describe_size((width, height): (f64, f64)) -> String {
    let size = format!("{} x {}", points(width), points(height));
    match paper_name(width, height) {
        Some(name) => format!("{size} ({name})"),
        None => size,
    }
}

/// Puntos con hasta dos decimales, sin ceros sobrantes.
fn points(value: f64) -> String {
    let text = format!("{value:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// Formato de papel habitual (en vertical o apaisado), con 1,5 pt de margen.
fn paper_name(width: f64, height: f64) -> Option<&'static str> {
    const PAPERS: [(&str, f64, f64); 6] = [
        ("A3", 841.89, 1190.55),
        ("A4", 595.28, 841.89),
        ("A5", 419.53, 595.28),
        ("Letter", 612.0, 792.0),
        ("Legal", 612.0, 1008.0),
        ("Tabloid", 792.0, 1224.0),
    ];
    let (short, long) = (width.min(height), width.max(height));
    PAPERS
        .iter()
        .find(|(_, w, h)| (short - w).abs() <= 1.5 && (long - h).abs() <= 1.5)
        .map(|&(name, ..)| name)
}

/// Archivo a nivel de objetos. Si está cifrado y no se puede descifrar se
/// abre igualmente, para inspeccionar su estructura.
fn open_file(path: &Path, password: Option<&str>) -> anyhow::Result<File> {
    let bytes = std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    let file = File::parse_with_password(bytes, password.unwrap_or(""))
        .with_context(|| format!("cannot parse {}", path.display()))?;
    if file.is_recovered() {
        eprintln!("note: damaged cross-reference table, rebuilt by scanning the file");
    }
    if let Some(encryption) = file.encryption()
        && !encryption.is_document_readable()
    {
        eprintln!(
            "note: encrypted file ({}): strings and streams are not decrypted",
            encryption.status()
        );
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

fn objects(
    path: &Path,
    password: Option<&str>,
    only: Option<u32>,
    out: &mut impl Write,
) -> anyhow::Result<()> {
    let file = open_file(path, password)?;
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

fn stream(
    path: &Path,
    password: Option<&str>,
    number: u32,
    raw: bool,
    out: &mut impl Write,
) -> anyhow::Result<()> {
    let file = open_file(path, password)?;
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
