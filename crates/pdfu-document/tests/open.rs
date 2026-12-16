//! Apertura de documentos desde disco con los fixtures compartidos.

use std::path::PathBuf;

use pdfu_document::{Document, DocumentError};
use pdfu_syntax::Version;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

#[test]
fn opens_minimal_pdf() {
    let path = fixture("minimal.pdf");
    let expected_len = std::fs::metadata(&path).unwrap().len();

    let document = Document::open(&path).unwrap();

    assert_eq!(document.version(), Version::PDF_1_7);
    assert_eq!(document.byte_len() as u64, expected_len);
    assert!(document.bytes().starts_with(b"%PDF-1.7"));
}

#[test]
fn reports_missing_file_as_io_error_with_path() {
    let path = fixture("does-not-exist.pdf");

    let error = Document::open(&path).unwrap_err();

    match error {
        DocumentError::Io { path: reported, .. } => assert_eq!(reported, path),
        other => panic!("expected Io error, got {other:?}"),
    }
}

#[test]
fn rejects_non_pdf_bytes() {
    let error = Document::from_bytes(b"just some text".to_vec()).unwrap_err();
    assert!(matches!(error, DocumentError::Syntax(_)));
}

#[test]
fn debug_output_does_not_dump_file_bytes() {
    let document = Document::open(fixture("minimal.pdf")).unwrap();
    let debug = format!("{document:?}");
    assert!(debug.contains("byte_len"));
    assert!(!debug.contains("Helvetica"));
}
