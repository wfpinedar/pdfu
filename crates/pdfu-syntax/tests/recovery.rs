//! Recuperación de archivos dañados de punta a punta (fixtures generados por
//! `tests/fixtures/generate.py`).

use pdfu_syntax::{File, Name, Object, ObjectId, PdfString, SyntaxErrorKind, XrefEntry};

const CONTENT: &[u8] = b"BT /F1 24 Tf 72 720 Td (Hola, pdfu) Tj ET";

fn read(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn open(name: &str) -> File {
    File::parse(read(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn id(number: u32) -> ObjectId {
    ObjectId::new(number, 0)
}

/// Comprueba que `/Root` lleva a un catálogo con su árbol de páginas.
fn assert_catalog(file: &File) {
    let root = file
        .trailer()
        .get(b"Root")
        .and_then(Object::as_reference)
        .expect("/Root");
    let catalog = file.get(root).expect("catalog loads");
    let pages = catalog
        .as_dict()
        .and_then(|d| d.get(b"Pages"))
        .expect("/Pages");
    let pages = file.resolve(pages).expect("page tree loads");
    assert_eq!(
        pages.as_dict().and_then(|d| d.get(b"Count")),
        Some(&Object::Integer(1))
    );
}

fn content(file: &File) -> Vec<u8> {
    let object = file.get(id(4)).expect("object 4 loads");
    let stream = object.as_stream().expect("object 4 is a stream");
    file.decode_stream(stream)
        .expect("content decodes")
        .data
        .into_owned()
}

#[test]
fn intact_files_are_not_rebuilt() {
    for name in [
        "minimal.pdf",
        "incremental.pdf",
        "xref-stream.pdf",
        "hybrid.pdf",
    ] {
        assert!(!open(name).is_recovered(), "{name}");
    }
}

#[test]
fn file_without_xref_or_trailer() {
    let file = open("no-xref.pdf");

    assert!(file.is_recovered());
    assert_eq!(file.trailer().get(b"Size"), Some(&Object::Integer(6)));
    assert_catalog(&file);
    assert_eq!(content(&file), CONTENT);
}

#[test]
fn broken_startxref_keeps_the_newest_definitions() {
    let file = open("broken-incremental.pdf");

    assert!(file.is_recovered());
    assert_catalog(&file);
    assert_eq!(content(&file), b"BT /F1 24 Tf 72 720 Td (Editado) Tj ET");
    // El trailer combina ambos `trailer`, sin las claves de la cadena.
    assert_eq!(file.trailer().get(b"Info"), Some(&Object::Reference(id(6))));
    assert!(!file.trailer().contains_key(b"Prev"));
}

#[test]
fn shifted_offsets_are_fixed_object_by_object() {
    let file = open("shifted-offsets.pdf");

    // La xref se lee bien: no se reconstruye, se corrige cada objeto.
    assert!(!file.is_recovered());
    assert_catalog(&file);
    assert_eq!(content(&file), CONTENT);
}

#[test]
fn readable_xref_whose_root_is_not_a_catalog_is_rebuilt() {
    let file = open("bad-root-entry.pdf");

    assert!(file.is_recovered());
    assert_catalog(&file);
    assert_eq!(content(&file), CONTENT);
}

#[test]
fn readable_xref_without_the_page_tree_is_rebuilt() {
    // PDFBOX-3148-2-fuzzed y unreadablemetadata (py-pdf) en el corpus.
    let file = open("missing-pages-entry.pdf");

    assert!(file.is_recovered());
    assert_catalog(&file);
    assert_eq!(content(&file), CONTENT);
}

#[test]
fn compressed_entry_without_its_object_stream_is_found_by_scanning() {
    let file = open("missing-objstm.pdf");

    assert!(!file.is_recovered());
    assert_eq!(
        file.xref().get(5),
        Some(XrefEntry::Compressed {
            stream: 9,
            index: 0
        })
    );
    let font = file.get(id(5)).unwrap();
    assert_eq!(
        font.as_dict()
            .and_then(|d| d.get(b"BaseFont"))
            .and_then(Object::as_name)
            .map(Name::as_bytes),
        Some(&b"Helvetica"[..])
    );
}

#[test]
fn modern_file_with_catalog_inside_an_object_stream() {
    let file = open("broken-objstm.pdf");

    assert!(file.is_recovered());
    assert_eq!(
        file.xref().get(1),
        Some(XrefEntry::Compressed {
            stream: 6,
            index: 0
        })
    );
    assert_catalog(&file);
    assert_eq!(content(&file), CONTENT);
    // /Info viene del diccionario del xref stream.
    let info = file
        .trailer()
        .get(b"Info")
        .and_then(Object::as_reference)
        .unwrap();
    let title = file.get(info).unwrap();
    assert_eq!(
        title
            .as_dict()
            .and_then(|d| d.get(b"Title"))
            .and_then(Object::as_string)
            .map(PdfString::as_bytes),
        Some(b"Recuperado".as_slice())
    );
    assert!(!file.trailer().contains_key(b"W"));
}

#[test]
fn files_without_a_catalog_keep_the_original_error() {
    let error = File::parse(b"%PDF-1.7\n1 0 obj 1 endobj\n".to_vec()).unwrap_err();
    assert_eq!(error.kind(), &SyntaxErrorKind::MissingStartXref);
}

#[test]
fn truncated_files_recover_what_is_left() {
    // Cortar un PDF a la mitad pierde la xref; lo anterior al corte se recupera.
    let bytes = read("minimal.pdf");
    let cut = bytes
        .windows(8)
        .position(|w| w == b"5 0 obj\n")
        .expect("object 5 in minimal.pdf");
    let file = File::parse(bytes[..cut].to_vec()).unwrap();

    assert!(file.is_recovered());
    assert_catalog(&file);
    assert_eq!(content(&file), CONTENT);
    assert!(file.get(id(5)).unwrap().is_null());
}
