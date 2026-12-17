//! Documentos cifrados: contraseñas, errores y adjuntos cifrados.

use std::path::PathBuf;

use pdfu_document::{Cipher, Document, DocumentError};
use pdfu_syntax::{EncryptionStatus, ObjectId, SyntaxErrorKind};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

#[test]
fn empty_user_password_opens_without_asking() {
    let document = Document::open(fixture("encrypted-aes-256.pdf")).unwrap();
    assert!(document.is_encrypted());
    let encryption = document.encryption().unwrap();
    assert_eq!(encryption.status(), &EncryptionStatus::UserPassword);
    assert_eq!(encryption.cipher(), Some(Cipher::Aes256));
    assert_eq!(document.page_count(), 1);
}

#[test]
fn catalog_inside_an_encrypted_object_stream() {
    let document = Document::open(fixture("encrypted-aes-128.pdf")).unwrap();
    assert_eq!(document.page_count(), 1);
    assert!(!document.pages_recovered());
    assert!(document.catalog().contains_key(b"Metadata"));
}

#[test]
fn password_required_and_incorrect_passwords() {
    let path = fixture("encrypted-rc4-128.pdf");
    assert!(matches!(
        Document::open(&path),
        Err(DocumentError::PasswordRequired)
    ));
    assert!(matches!(
        Document::open_with_password(&path, "Usuario"),
        Err(DocumentError::PasswordRequired)
    ));

    let bytes = std::fs::read(&path).unwrap();
    let document = Document::from_bytes_with_password(bytes, "propietario").unwrap();
    assert_eq!(
        document.encryption().unwrap().status(),
        &EncryptionStatus::OwnerPassword
    );
    assert_eq!(document.page_count(), 1);
}

#[test]
fn unsupported_encryption_says_why() {
    let error = Document::open(fixture("encrypted-unsupported.pdf")).unwrap_err();
    assert!(
        matches!(&error, DocumentError::UnsupportedEncryption(reason) if reason == "security handler /Adobe.PubSec"),
        "{error:?}"
    );
    assert_eq!(
        error.to_string(),
        "unsupported encryption: security handler /Adobe.PubSec"
    );
}

#[test]
fn only_attachments_need_the_password() {
    let path = fixture("encrypted-attachment.pdf");
    let attachment = |document: &Document| {
        let object = document.file().get(ObjectId::new(7, 0)).unwrap();
        let stream = object.as_stream().unwrap().clone();
        document
            .file()
            .decode_stream(&stream)
            .map(|decoded| decoded.data.into_owned())
            .map_err(|error| error.kind().clone())
    };

    // Sin contraseña el documento se lee, pero el adjunto no.
    let document = Document::open(&path).unwrap();
    let encryption = document.encryption().unwrap();
    assert_eq!(encryption.status(), &EncryptionStatus::PasswordRequired);
    assert!(encryption.is_document_readable());
    assert_eq!(encryption.cipher(), Some(Cipher::Aes256));
    assert_eq!(document.page_count(), 1);
    assert_eq!(attachment(&document), Err(SyntaxErrorKind::EncryptedData));

    let document = Document::open_with_password(&path, "adjunto").unwrap();
    assert_eq!(
        document.encryption().unwrap().status(),
        &EncryptionStatus::UserPassword
    );
    assert_eq!(
        attachment(&document).as_deref(),
        Ok(&b"Adjunto secreto"[..])
    );
}
