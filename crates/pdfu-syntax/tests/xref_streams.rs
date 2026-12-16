//! Xref streams (PDF 1.5) y archivos híbridos de punta a punta, con
//! `xref-stream.pdf` y `hybrid.pdf` (generados por `generate.py`).

use pdfu_syntax::{File, Object, ObjectId, PdfString, Version, XrefEntry};

fn open(name: &str) -> File {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name);
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    File::parse(bytes).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn id(number: u32) -> ObjectId {
    ObjectId::new(number, 0)
}

fn decoded_stream(file: &File, number: u32) -> Vec<u8> {
    let object = file.get(id(number)).expect("object loads");
    let stream = object.as_stream().expect("object is a stream");
    file.decode_stream(stream)
        .expect("stream decodes")
        .data
        .into_owned()
}

#[test]
fn xref_stream_chain_is_merged() {
    let file = open("xref-stream.pdf");

    assert_eq!(file.version(), Version::new(1, 5));
    assert_eq!(file.trailer().get(b"Size"), Some(&Object::Integer(10)));
    assert_eq!(file.trailer().get(b"Info"), Some(&Object::Reference(id(7))));
    for key in [b"W".as_slice(), b"Index", b"Filter", b"Type", b"Length"] {
        assert!(
            !file.trailer().contains_key(key),
            "{key:?} leaked into the trailer"
        );
    }

    assert_eq!(file.xref().get(0), Some(XrefEntry::Free));
    assert_eq!(
        file.xref().get(5),
        Some(XrefEntry::Compressed {
            stream: 6,
            index: 0
        })
    );
    assert_eq!(
        file.xref().get(7),
        Some(XrefEntry::Compressed {
            stream: 6,
            index: 1
        })
    );
    assert_eq!(file.xref().len(), 10);
}

#[test]
fn objects_resolve_through_xref_streams() {
    let file = open("xref-stream.pdf");

    let root = file
        .trailer()
        .get(b"Root")
        .and_then(Object::as_reference)
        .unwrap();
    let catalog = file.get(root).unwrap();
    assert_eq!(
        catalog
            .as_dict()
            .unwrap()
            .get(b"Type")
            .and_then(Object::as_name)
            .unwrap(),
        b"Catalog".as_slice()
    );
    // La actualización incremental (segundo xref stream) reemplaza el contenido.
    assert_eq!(
        decoded_stream(&file, 4),
        b"BT /F1 24 Tf 72 720 Td (Editado) Tj ET"
    );
    // Los propios xref streams son objetos legibles.
    let xref_stream = file.get(id(9)).unwrap();
    assert_eq!(
        xref_stream
            .as_dict()
            .unwrap()
            .get(b"Type")
            .and_then(Object::as_name)
            .unwrap(),
        b"XRef".as_slice()
    );
}

#[test]
fn compressed_objects_are_read_from_object_streams() {
    let file = open("xref-stream.pdf");

    let font = file.get(id(5)).unwrap();
    assert_eq!(
        font.as_dict()
            .unwrap()
            .get(b"BaseFont")
            .and_then(Object::as_name)
            .unwrap(),
        b"Helvetica".as_slice()
    );
    let info = file.get(id(7)).unwrap();
    assert_eq!(
        info.as_dict()
            .unwrap()
            .get(b"Title")
            .and_then(Object::as_string)
            .map(PdfString::as_bytes),
        Some(b"Xref stream".as_slice())
    );
    // Generación distinta de 0: no es el objeto comprimido.
    assert!(file.get(ObjectId::new(5, 1)).unwrap().is_null());
}

#[test]
fn hybrid_file_reads_the_hidden_xref_stream() {
    let file = open("hybrid.pdf");

    // El objeto 6 solo aparece en el stream oculto.
    let producer = file.get(id(6)).unwrap();
    assert_eq!(
        producer
            .as_dict()
            .unwrap()
            .get(b"Producer")
            .and_then(Object::as_string)
            .map(PdfString::as_bytes),
        Some(b"pdfu fixtures".as_slice())
    );
    // El 7 está libre en la tabla clásica, pero el stream oculto manda.
    assert_eq!(
        file.xref().get(7),
        Some(XrefEntry::Compressed {
            stream: 8,
            index: 0
        })
    );
    let info = file.get(id(7)).unwrap();
    assert_eq!(
        info.as_dict()
            .unwrap()
            .get(b"Title")
            .and_then(Object::as_string)
            .map(PdfString::as_bytes),
        Some(b"Hibrido".as_slice())
    );
    // Lo que sí está en la tabla clásica sigue igual.
    assert!(matches!(file.xref().get(4), Some(XrefEntry::InUse { .. })));
    assert_eq!(
        decoded_stream(&file, 4),
        b"BT /F1 24 Tf 72 720 Td (Hola, pdfu) Tj ET"
    );
}
