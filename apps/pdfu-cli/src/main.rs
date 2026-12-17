//! `pdfu`: operaciones PDF desde la terminal.
//!
//! La CLI usa los mismos crates que la GUI. Sirve para scripts y procesos por
//! lotes, y como forma rápida de probar cada hito sin interfaz gráfica.

use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context as _, bail};
use clap::{Parser, Subcommand};
use pdfu_document::{Document, DocumentError, Encryption, Metadata, PdfDate};
use pdfu_syntax::{EncryptionStatus, File, ObjectId, XrefEntry};
use serde_json::{Value, json};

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
    /// Muestra información básica de un PDF: metadatos, páginas y cifrado.
    Info {
        /// Archivo PDF.
        file: PathBuf,
        /// Escribir la información en JSON, para scripts.
        #[arg(long)]
        json: bool,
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
        Command::Info { file, json } => {
            let document = open_document(&file, password)?;
            if let Some(error) = document.metadata().xmp_error() {
                eprintln!("note: XMP metadata ignored: {error}");
            }
            if json {
                info_json(&file, &document, out)
            } else {
                info(&file, &document, out)
            }
        }
        Command::Pages { file } => pages(&file, password, out),
        Command::Objects { file, number } => objects(&file, password, number, out),
        Command::Stream { file, number, raw } => stream(&file, password, number, raw, out),
    }
}

fn info(path: &Path, document: &Document, out: &mut impl Write) -> anyhow::Result<()> {
    writeln!(out, "file:      {}", path.display())?;
    for (key, value) in metadata_lines(document.metadata()) {
        writeln!(out, "{:<11}{}", format!("{key}:"), printable(&value))?;
    }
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

/// Metadatos presentes, en el orden en que se muestran.
fn metadata_lines(metadata: &Metadata) -> Vec<(&'static str, String)> {
    let texts = [
        ("title", metadata.title()),
        ("author", metadata.author()),
        ("subject", metadata.subject()),
        ("keywords", metadata.keywords()),
        ("creator", metadata.creator()),
        ("producer", metadata.producer()),
    ];
    let dates = [
        ("created", metadata.creation_date()),
        ("modified", metadata.modification_date()),
    ];
    let pdfa = metadata.xmp().and_then(|xmp| xmp.pdfa.as_deref());
    texts
        .into_iter()
        .filter_map(|(key, value)| Some((key, value?.to_owned())))
        .chain(
            dates
                .into_iter()
                .filter_map(|(key, date)| Some((key, date?.to_string()))),
        )
        .chain(pdfa.map(|pdfa| ("conforms", pdfa.to_owned())))
        .collect()
}

/// Texto apto para la terminal: los caracteres de control (saltos de línea,
/// secuencias de escape) se muestran escapados en lugar de interpretarse.
fn printable(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_control() {
            shown.extend(c.escape_default());
        } else {
            shown.push(c);
        }
    }
    shown
}

fn info_json(path: &Path, document: &Document, out: &mut impl Write) -> anyhow::Result<()> {
    let metadata = document.metadata();
    let date = |date: Option<PdfDate>| date.map(|date| date.to_string());
    let info = metadata.info();
    let custom: serde_json::Map<String, Value> = info
        .custom
        .iter()
        .map(|(key, value)| (key.clone(), Value::from(value.as_str())))
        .collect();
    let report = json!({
        "file": path.display().to_string(),
        "version": document.version().to_string(),
        "size": document.byte_len(),
        "pages": document.page_count(),
        "page_size": document.page(0).map(|page| {
            let (width, height) = page.size();
            json!({ "width": width, "height": height, "name": paper_name(width, height) })
        }),
        "metadata": {
            "title": metadata.title(),
            "author": metadata.author(),
            "subject": metadata.subject(),
            "keywords": metadata.keywords(),
            "creator": metadata.creator(),
            "producer": metadata.producer(),
            "created": date(metadata.creation_date()),
            "modified": date(metadata.modification_date()),
            "trapped": info.trapped,
            "pdfa": metadata.xmp().and_then(|xmp| xmp.pdfa.as_deref()),
            "custom": custom,
            "xmp": metadata.xmp().is_some(),
            "xmp_error": metadata.xmp_error(),
        },
        "encryption": document.encryption().map(encryption_json),
    });
    serde_json::to_writer_pretty(&mut *out, &report)?;
    writeln!(out)?;
    Ok(())
}

fn encryption_json(encryption: &Encryption) -> Value {
    let permissions = encryption.permissions();
    let owner = encryption.status() == &EncryptionStatus::OwnerPassword;
    json!({
        "cipher": encryption.cipher().map(|cipher| cipher.to_string()),
        "revision": encryption.revision(),
        "status": encryption.status().to_string(),
        "permissions": {
            "print": owner || permissions.can_print(),
            "print_high_quality": owner || permissions.can_print_high_quality(),
            "modify": owner || permissions.can_modify(),
            "copy": owner || permissions.can_copy(),
            "annotate": owner || permissions.can_annotate(),
            "fill_forms": owner || permissions.can_fill_forms(),
            "accessibility": owner || permissions.can_extract_for_accessibility(),
            "assemble": owner || permissions.can_assemble(),
        },
    })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn printable_escapes_control_characters() {
        assert_eq!(printable("Título — ñandú"), "Título — ñandú");
        assert_eq!(printable("a\nb\tc"), "a\\nb\\tc");
        assert_eq!(printable("\u{1b}[31mrojo"), "\\u{1b}[31mrojo");
    }

    #[test]
    fn paper_names_ignore_orientation() {
        assert_eq!(paper_name(842.0, 595.0), Some("A4"));
        assert_eq!(paper_name(600.0, 800.0), None);
    }
}
