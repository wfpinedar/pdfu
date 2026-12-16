//! Object streams de punta a punta con `object-streams.pdf` (ver
//! `tests/fixtures/README.md`).

use std::sync::Arc;

use pdfu_syntax::{File, Object, ObjectId, PdfString, SyntaxErrorKind};

fn open() -> File {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/object-streams.pdf");
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    File::parse(bytes).expect("object-streams.pdf parses")
}

fn id(number: u32) -> ObjectId {
    ObjectId::new(number, 0)
}

fn string(object: &Object) -> Option<&[u8]> {
    object.as_string().map(PdfString::as_bytes)
}

#[test]
fn objects_of_every_kind() {
    let file = open();

    let font = file.get(id(5)).unwrap();
    assert_eq!(
        font.as_dict()
            .unwrap()
            .get(b"Subtype")
            .and_then(Object::as_name)
            .unwrap(),
        b"Type1".as_slice()
    );
    assert_eq!(
        file.get(id(10)).unwrap().as_array().unwrap(),
        [
            Object::Integer(1),
            Object::Integer(2),
            Object::Reference(ObjectId::new(3, 0))
        ]
    );
    assert_eq!(*file.get(id(11)).unwrap(), Object::Integer(42));
}

#[test]
fn incremental_update_replaces_a_compressed_object() {
    let file = open();
    let info = file.get(id(7)).unwrap();
    assert_eq!(
        info.as_dict()
            .and_then(|d| d.get(b"Title"))
            .and_then(string),
        Some(b"v2".as_slice())
    );
}

#[test]
fn wrong_index_is_resolved_by_number() {
    let file = open();
    assert_eq!(
        string(&file.get(id(14)).unwrap()),
        Some(b"con indice incorrecto".as_slice())
    );
}

#[test]
fn decode_parms_inside_its_own_stream_is_a_cycle() {
    let file = open();
    let error = file.get(id(13)).unwrap_err();
    assert_eq!(error.kind(), &SyntaxErrorKind::ReferenceCycle(id(13)));
}

#[test]
fn object_stream_cache_is_shared_across_threads() {
    let file = Arc::new(open());
    let handles: Vec<_> = (0..4)
        .map(|_| {
            let file = Arc::clone(&file);
            std::thread::spawn(move || {
                [5, 10, 11, 14]
                    .into_iter()
                    .all(|number| file.get(id(number)).is_ok())
            })
        })
        .collect();
    for handle in handles {
        assert!(handle.join().unwrap());
    }
}
