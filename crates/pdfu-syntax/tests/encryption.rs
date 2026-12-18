//! Descifrado de punta a punta con los fixtures cifrados de
//! `tests/fixtures/generate.py`, generados por una implementación
//! independiente (Python y OpenSSL) y contrastados con poppler.

use pdfu_syntax::{Cipher, EncryptionStatus, File, Object, ObjectId, SyntaxErrorKind};

const CONTENT: &[u8] = b"BT /F1 24 Tf 72 720 Td (Hola, pdfu) Tj ET";

fn read(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn open(name: &str, password: &str) -> File {
    File::parse_with_password(read(name), password).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn id(number: u32) -> ObjectId {
    ObjectId::new(number, 0)
}

fn status(file: &File) -> EncryptionStatus {
    file.encryption().expect("encrypted").status().clone()
}

/// String `key` del diccionario `/Info`.
fn info_string(file: &File, key: &[u8]) -> Vec<u8> {
    let info = file.trailer().get(b"Info").expect("/Info");
    let info = file.resolve(info).expect("/Info loads");
    info.as_dict()
        .and_then(|dict| dict.get(key))
        .and_then(Object::as_string)
        .expect("string entry")
        .as_bytes()
        .to_vec()
}

/// Datos decodificados del stream `number`.
fn stream_data(file: &File, number: u32) -> Result<Vec<u8>, SyntaxErrorKind> {
    let object = file.get(id(number)).expect("stream loads");
    let stream = object.as_stream().expect("is a stream");
    file.decode_stream(stream)
        .map(|decoded| decoded.data.into_owned())
        .map_err(|error| error.kind().clone())
}

/// El archivo se lee completo: catálogo, contenido y título descifrados.
fn assert_readable(file: &File) {
    let root = file
        .trailer()
        .get(b"Root")
        .and_then(Object::as_reference)
        .expect("/Root");
    let catalog = file.get(root).expect("catalog loads");
    assert!(catalog.as_dict().is_some_and(|d| d.contains_key(b"Pages")));
    assert_eq!(stream_data(file, 4).as_deref(), Ok(CONTENT));
    assert_eq!(info_string(file, b"Title"), b"Secreto");
}

#[test]
fn every_revision_opens_with_its_passwords() {
    let cases: &[(&str, &str, EncryptionStatus, Cipher, i64)] = &[
        (
            "encrypted-rc4-40.pdf",
            "",
            EncryptionStatus::UserPassword,
            Cipher::Rc4 { key_bits: 40 },
            2,
        ),
        (
            "encrypted-rc4-40.pdf",
            "propietario",
            EncryptionStatus::OwnerPassword,
            Cipher::Rc4 { key_bits: 40 },
            2,
        ),
        (
            "encrypted-rc4-128.pdf",
            "usuario",
            EncryptionStatus::UserPassword,
            Cipher::Rc4 { key_bits: 128 },
            3,
        ),
        (
            "encrypted-rc4-128.pdf",
            "propietario",
            EncryptionStatus::OwnerPassword,
            Cipher::Rc4 { key_bits: 128 },
            3,
        ),
        (
            "encrypted-aes-128.pdf",
            "",
            EncryptionStatus::UserPassword,
            Cipher::Aes128,
            4,
        ),
        (
            "encrypted-aes-128.pdf",
            "propietario",
            EncryptionStatus::OwnerPassword,
            Cipher::Aes128,
            4,
        ),
        (
            "encrypted-aes-256.pdf",
            "",
            EncryptionStatus::UserPassword,
            Cipher::Aes256,
            6,
        ),
        (
            "encrypted-aes-256.pdf",
            "propietario",
            EncryptionStatus::OwnerPassword,
            Cipher::Aes256,
            6,
        ),
        (
            "encrypted-aes-256-password.pdf",
            "contraseña",
            EncryptionStatus::UserPassword,
            Cipher::Aes256,
            6,
        ),
        (
            "encrypted-aes-256-password.pdf",
            "propietario",
            EncryptionStatus::OwnerPassword,
            Cipher::Aes256,
            6,
        ),
    ];
    for (name, password, expected, cipher, revision) in cases {
        let file = open(name, password);
        let encryption = file.encryption().expect("encrypted");
        assert_eq!(encryption.status(), expected, "{name} {password:?}");
        assert_eq!(encryption.cipher(), Some(*cipher), "{name}");
        assert_eq!(encryption.revision(), Some(*revision), "{name}");
        assert_eq!(encryption.handler().as_bytes(), b"Standard");
        assert!(!file.is_recovered(), "{name}");
        assert_readable(&file);
    }
}

#[test]
fn streams_remember_their_object() {
    let file = open("encrypted-rc4-40.pdf", "");
    let contents = file.get(id(4)).expect("loads");
    assert_eq!(
        contents
            .as_stream()
            .and_then(pdfu_syntax::Stream::object_id),
        Some(id(4))
    );
}

#[test]
fn crypt_filters_metadata_and_object_streams() {
    let file = open("encrypted-aes-128.pdf", "");
    let encryption = file.encryption().expect("encrypted");
    assert!(!encryption.encrypts_metadata());
    // Metadatos en claro por /EncryptMetadata false.
    let metadata = stream_data(&file, 8).expect("metadata decodes");
    assert!(metadata.starts_with(b"<?xpacket"));
    // Filtro /Crypt identidad: datos en claro.
    assert_eq!(stream_data(&file, 9).as_deref(), Ok(&b"en claro"[..]));
    // Objeto de un object stream cifrado: su string no se descifra aparte.
    let compressed = file.get(id(7)).expect("loads");
    assert_eq!(
        compressed
            .as_dict()
            .and_then(|d| d.get(b"Subject"))
            .and_then(Object::as_string)
            .map(pdfu_syntax::PdfString::as_bytes),
        Some(&b"Dentro del object stream"[..])
    );
}

#[test]
fn without_the_password_the_file_opens_locked() {
    for (name, password) in [
        ("encrypted-rc4-128.pdf", ""),
        ("encrypted-rc4-128.pdf", "incorrecta"),
        ("encrypted-aes-256-password.pdf", ""),
        // Sin SASLprep la ñ descompuesta sería otra contraseña; con él, no,
        // pero «contrasena» sigue siendo incorrecta.
        ("encrypted-aes-256-password.pdf", "contrasena"),
    ] {
        let file = open(name, password);
        assert_eq!(status(&file), EncryptionStatus::PasswordRequired, "{name}");
        // La estructura se puede inspeccionar…
        let catalog = file.get(id(1)).expect("catalog loads");
        assert!(catalog.as_dict().is_some_and(|d| d.contains_key(b"Pages")));
        // …pero el contenido no se descifra.
        assert_eq!(stream_data(&file, 4), Err(SyntaxErrorKind::EncryptedData));
        assert_ne!(info_string(&file, b"Title"), b"Secreto");
    }
}

#[test]
fn unsupported_handlers_are_reported() {
    let file = open("encrypted-unsupported.pdf", "");
    assert_eq!(
        status(&file),
        EncryptionStatus::Unsupported("security handler /Adobe.PubSec".to_owned())
    );
    assert_eq!(
        file.encryption().and_then(pdfu_syntax::Encryption::cipher),
        None
    );
    assert_eq!(stream_data(&file, 4), Err(SyntaxErrorKind::EncryptedData));
}

#[test]
fn permissions_come_from_p() {
    let file = open("encrypted-rc4-128.pdf", "usuario");
    let permissions = file.encryption().expect("encrypted").permissions();
    assert!(permissions.can_print());
    assert!(permissions.can_copy());
    assert!(!permissions.can_modify());
    assert!(!permissions.can_annotate());
}

#[test]
fn unencrypted_files_have_no_encryption() {
    let file = open("minimal.pdf", "cualquiera");
    assert!(file.encryption().is_none());
}

#[test]
fn rebuilt_xref_decrypts_object_streams() {
    // Sin startxref válido hay que reconstruir: el trailer (con /Encrypt)
    // sale del xref stream y el catálogo, del object stream cifrado.
    let mut bytes = read("encrypted-aes-128.pdf");
    let at = bytes
        .windows(9)
        .rposition(|w| w == b"startxref")
        .expect("startxref");
    bytes.truncate(at);
    bytes.extend_from_slice(b"startxref\n99999999\n%%EOF\n");

    let file = File::parse(bytes).expect("opens");
    assert!(file.is_recovered());
    assert_eq!(status(&file), EncryptionStatus::UserPassword);
    assert_readable(&file);
}

#[test]
fn the_accepted_password_is_kept_for_other_readers() {
    assert_eq!(
        open("encrypted-rc4-128.pdf", "usuario").password(),
        Some("usuario")
    );
    assert_eq!(open("encrypted-aes-128.pdf", "").password(), Some(""));
    assert_eq!(
        File::parse(read("encrypted-aes-256-password.pdf"))
            .unwrap()
            .password(),
        None,
        "locked"
    );
    // AES-256 (R6): la forma normalizada con SASLprep, que es la que
    // aceptan otros lectores; el guion blando desaparece.
    assert_eq!(
        open("encrypted-aes-256-password.pdf", "contra\u{AD}seña").password(),
        Some("contraseña")
    );
    assert_eq!(open("minimal.pdf", "").password(), None, "not encrypted");
}
