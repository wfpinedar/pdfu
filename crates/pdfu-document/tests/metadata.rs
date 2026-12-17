//! Metadatos: diccionario de información, XMP y la vista combinada.
//!
//! Los valores esperados del diccionario de información coinciden con los de
//! `pdfinfo -isodates -enc UTF-8 -custom` (poppler) sobre los mismos archivos.

use std::path::PathBuf;

use pdfu_document::{Document, PdfDate};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn open(name: &str) -> Document {
    Document::open(fixture(name)).unwrap_or_else(|error| panic!("{name}: {error}"))
}

fn iso(date: Option<PdfDate>) -> Option<String> {
    date.map(|date| date.to_string())
}

#[test]
fn info_dictionary_in_every_text_encoding() {
    let document = open("metadata.pdf");
    let info = document.metadata().info();
    // UTF-16BE en un objeto indirecto.
    assert_eq!(info.title.as_deref(), Some("Título — ñandú"));
    // PDFDocEncoding: 0xE9 é, 0x84 raya, 0x95 Ł.
    assert_eq!(info.author.as_deref(), Some("Ana Pérez — Łukasz"));
    // UTF-8 con BOM (PDF 2.0).
    assert_eq!(info.subject.as_deref(), Some("Metadatos de prueba ✓"));
    assert_eq!(info.keywords.as_deref(), Some("pdf, rust"));
    assert_eq!(info.creator.as_deref(), Some("Editor de pruebas"));
    assert_eq!(info.producer.as_deref(), Some("pdfu fixtures"));
    assert_eq!(info.trapped.as_deref(), Some("False"));
    assert_eq!(
        iso(info.creation_date).as_deref(),
        Some("2026-12-17T10:30:00-05:00")
    );
    // Sin zona horaria: pdfinfo la supone UTC, pdfu no la inventa.
    assert_eq!(
        iso(info.modification_date).as_deref(),
        Some("2026-12-18T00:00:00")
    );
    // Las entradas vacías no cuentan.
    assert_eq!(info.custom, [("Proyecto".to_owned(), "pdfu".to_owned())]);
    assert_eq!(info.invalid_dates, Vec::<(String, String)>::new());
}

#[test]
fn info_wins_over_xmp() {
    let metadata = open("metadata.pdf").metadata().clone();
    let xmp = metadata.xmp().unwrap();
    assert_eq!(xmp.title.as_deref(), Some("Título XMP"));
    assert_eq!(xmp.creators, ["Otra persona"]);
    assert_eq!(metadata.title(), Some("Título — ñandú"));
    assert_eq!(metadata.author(), Some("Ana Pérez — Łukasz"));
    assert!(metadata.xmp_error().is_none());
}

#[test]
fn compressed_xmp_fills_in_a_missing_info_dictionary() {
    let document = open("xmp-metadata.pdf");
    let metadata = document.metadata();
    let info = metadata.info();
    assert!(info.title.is_none());
    assert!(info.creation_date.is_none());
    assert_eq!(
        info.invalid_dates,
        [("CreationDate".to_owned(), "ayer".to_owned())]
    );

    let xmp = metadata.xmp().unwrap();
    assert_eq!(xmp.pdfa.as_deref(), Some("PDF/A-2b"));
    assert_eq!(xmp.keywords.as_deref(), Some("pdf, rust"));
    assert!(xmp.packet().starts_with("<?xpacket begin="));

    assert_eq!(metadata.title(), Some("Solo XMP"));
    assert_eq!(metadata.author(), Some("Ana; Luis"));
    assert_eq!(metadata.subject(), Some("Resumen"));
    assert_eq!(metadata.keywords(), Some("pdf, rust"));
    assert_eq!(metadata.creator(), Some("Editor"));
    assert_eq!(metadata.producer(), Some("pdfu fixtures"));
    assert_eq!(
        iso(metadata.creation_date()).as_deref(),
        Some("2026-12-17T10:30:00Z")
    );
    assert_eq!(
        iso(metadata.modification_date()).as_deref(),
        Some("2026-12-18T08:00:00+01:00")
    );
}

#[test]
fn invalid_xmp_is_reported_without_losing_the_rest() {
    let document = open("broken-xmp.pdf");
    let metadata = document.metadata();
    assert!(metadata.xmp().is_none());
    let error = metadata.xmp_error().unwrap();
    assert!(error.starts_with("invalid XMP: "), "{error}");
    assert!(error.contains("'dc'"), "{error}");
    assert_eq!(metadata.title(), Some("Con XMP roto"));
    assert_eq!(document.page_count(), 1);
}

#[test]
fn documents_without_metadata() {
    let metadata = open("minimal.pdf").metadata().clone();
    assert_eq!(metadata.info(), &pdfu_document::DocumentInfo::default());
    assert!(metadata.xmp().is_none());
    assert!(metadata.xmp_error().is_none());
    assert!(metadata.title().is_none());
}

#[test]
fn encrypted_strings_and_unencrypted_xmp() {
    for (name, password) in [
        ("encrypted-rc4-40.pdf", ""),
        ("encrypted-rc4-128.pdf", "usuario"),
        ("encrypted-aes-128.pdf", ""),
        ("encrypted-aes-256.pdf", ""),
        ("encrypted-aes-256-password.pdf", "contraseña"),
    ] {
        let document = Document::open_with_password(fixture(name), password)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(document.metadata().title(), Some("Secreto"), "{name}");
    }
    // /EncryptMetadata false: el XMP va en claro y se lee tal cual.
    let document = open("encrypted-aes-128.pdf");
    let xmp = document.metadata().xmp().unwrap();
    assert!(xmp.title.is_none());
    assert!(document.metadata().xmp_error().is_none());
}

#[test]
fn metadata_is_read_once_and_shared_by_clones() {
    let document = open("metadata.pdf");
    let copy = document.clone();
    assert!(std::ptr::eq(document.metadata(), copy.metadata()));
}
