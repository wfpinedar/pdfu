//! `File` de punta a punta con los fixtures de `tests/fixtures/`
//! (generados por `tests/fixtures/generate.py`).

use std::fmt::Write as _;
use std::sync::Arc;

use pdfu_syntax::{File, Object, ObjectId, SyntaxErrorKind, Version, XrefEntry};

const CONTENT: &[u8] = b"BT /F1 24 Tf 72 720 Td (Hola, pdfu) Tj ET";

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

/// Bytes del stream de contenido (objeto 4) de un fixture de una página.
fn content_of(file: &File) -> Vec<u8> {
    let object = file.get(id(4)).expect("object 4 loads");
    let stream = object.as_stream().expect("object 4 is a stream");
    file.raw_stream_data(stream)
        .expect("stream belongs to this file")
        .to_vec()
}

#[test]
fn minimal_structure() {
    let file = open("minimal.pdf");

    assert_eq!(file.version(), Version::PDF_1_7);
    assert_eq!(file.xref().len(), 6);
    assert_eq!(file.xref().get(0), Some(XrefEntry::Free));
    assert_eq!(file.trailer().get(b"Size"), Some(&Object::Integer(6)));

    let root = file
        .trailer()
        .get(b"Root")
        .and_then(Object::as_reference)
        .unwrap();
    let catalog = file.get(root).unwrap();
    let pages_ref = catalog.as_dict().unwrap().get(b"Pages").unwrap();
    let pages = file.resolve(pages_ref).unwrap();
    assert_eq!(
        pages.as_dict().unwrap().get(b"Count"),
        Some(&Object::Integer(1))
    );

    assert_eq!(content_of(&file), CONTENT);
}

#[test]
fn objects_are_cached_and_shared() {
    let file = open("minimal.pdf");
    let first = file.get(id(1)).unwrap();
    let second = file.get(id(1)).unwrap();
    assert!(Arc::ptr_eq(&first, &second));
}

#[test]
fn missing_free_and_wrong_generation_objects_are_null() {
    let file = open("minimal.pdf");
    assert!(file.get(id(0)).unwrap().is_null(), "free entry");
    assert!(file.get(id(999)).unwrap().is_null(), "not in xref");
    assert!(
        file.get(ObjectId::new(1, 7)).unwrap().is_null(),
        "generation mismatch"
    );
}

#[test]
fn resolve_passes_direct_objects_through() {
    let file = open("minimal.pdf");
    let direct = Object::Integer(5);
    assert_eq!(*file.resolve(&direct).unwrap(), Object::Integer(5));
}

#[test]
fn incremental_update_wins_over_original() {
    let file = open("incremental.pdf");

    assert_eq!(content_of(&file), b"BT /F1 24 Tf 72 720 Td (Editado) Tj ET");
    assert_eq!(file.xref().len(), 7, "objects 0-5 from the base plus 6");

    // El trailer más reciente manda y aporta /Info.
    assert_eq!(file.trailer().get(b"Size"), Some(&Object::Integer(7)));
    let info = file
        .trailer()
        .get(b"Info")
        .and_then(Object::as_reference)
        .unwrap();
    let title = file.get(info).unwrap();
    assert_eq!(
        title
            .as_dict()
            .unwrap()
            .get(b"Title")
            .and_then(Object::as_string)
            .unwrap()
            .as_bytes(),
        b"Incremental"
    );

    // Los objetos no modificados siguen viniendo de la sección original.
    let catalog = file.get(id(1)).unwrap();
    assert!(catalog.as_dict().unwrap().contains_key(b"Pages"));
}

#[test]
fn indirect_stream_length_is_resolved() {
    let file = open("indirect-length.pdf");
    assert_eq!(content_of(&file), CONTENT);
    assert_eq!(
        *file.get(id(6)).unwrap(),
        Object::Integer(i64::try_from(CONTENT.len()).unwrap())
    );
}

#[test]
fn wrong_stream_length_is_recovered() {
    let file = open("wrong-length.pdf");
    assert_eq!(content_of(&file), CONTENT);
}

#[test]
fn junk_before_header_uses_relative_offsets() {
    let file = open("junk-before-header.pdf");
    assert!(file.header().offset > 0);
    assert_eq!(content_of(&file), CONTENT);
    assert!(file.get(id(1)).unwrap().as_dict().is_some());
}

#[test]
fn every_object_of_every_fixture_loads() {
    for name in [
        "minimal.pdf",
        "incremental.pdf",
        "indirect-length.pdf",
        "wrong-length.pdf",
        "junk-before-header.pdf",
    ] {
        let file = open(name);
        for (number, entry) in file.xref().iter() {
            if let XrefEntry::InUse { generation, .. } = entry {
                let object = file.get(ObjectId::new(number, generation));
                assert!(object.is_ok(), "{name}: object {number}: {object:?}");
            }
        }
    }
}

#[test]
fn self_referencing_length_is_detected_and_recovered() {
    // /Length 1 0 R dentro del propio objeto 1: ciclo. Se recupera buscando endstream.
    let mut pdf = b"%PDF-1.4\n".to_vec();
    let object_offset = pdf.len();
    pdf.extend_from_slice(b"1 0 obj\n<< /Length 1 0 R >>\nstream\nDATA\nendstream\nendobj\n");
    let xref_offset = pdf.len();
    pdf.extend_from_slice(
        format!(
            "xref\n0 2\n0000000000 65535 f \n{object_offset:010} 00000 n \n\
             trailer\n<< /Size 2 >>\nstartxref\n{xref_offset}\n%%EOF\n"
        )
        .as_bytes(),
    );

    let file = File::parse(pdf).unwrap();
    let object = file.get(id(1)).unwrap();
    assert_eq!(
        file.raw_stream_data(object.as_stream().unwrap()).unwrap(),
        b"DATA"
    );
}

/// Archivo con `body` tras la cabecera y una xref clásica cuyas entradas en
/// uso tienen los offsets `offsets` (objetos 1, 2, ...).
fn with_offsets(body: &[u8], offsets: impl Fn(usize) -> Vec<usize>) -> Vec<u8> {
    let mut pdf = b"%PDF-1.4\n".to_vec();
    let start = pdf.len();
    pdf.extend_from_slice(body);
    let xref_offset = pdf.len();
    let offsets = offsets(start);
    let mut xref = format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1);
    for offset in offsets {
        writeln!(xref, "{offset:010} 00000 n ").expect("escribir en un String no falla");
    }
    write!(
        xref,
        "trailer\n<< /Size 3 >>\nstartxref\n{xref_offset}\n%%EOF\n"
    )
    .expect("escribir en un String no falla");
    pdf.extend_from_slice(xref.as_bytes());
    pdf
}

#[test]
fn entry_pointing_to_another_object_reads_as_null_if_undefined() {
    // La xref dice que el objeto 2 está donde está el 1, y el 2 no existe
    // en el archivo: referencia a un objeto no definido (§7.3.10).
    let pdf = with_offsets(b"1 0 obj 42 endobj\n", |start| vec![start, start]);
    let file = File::parse(pdf).unwrap();
    assert_eq!(*file.get(id(1)).unwrap(), Object::Integer(42));
    assert_eq!(*file.get(id(2)).unwrap(), Object::Null);
}

#[test]
fn entry_outside_the_file_reads_as_null_if_undefined() {
    let pdf = with_offsets(b"1 0 obj 42 endobj\n", |start| vec![start, 1 << 30]);
    let file = File::parse(pdf).unwrap();
    assert_eq!(*file.get(id(2)).unwrap(), Object::Null);
}

#[test]
fn broken_object_at_its_offset_is_still_an_error() {
    // El objeto 2 existe donde dice la xref, pero está mal formado: eso no
    // se disimula como `null`.
    let pdf = with_offsets(
        b"1 0 obj 42 endobj\n2 0 obj << /A (abc >> endobj\n",
        |start| vec![start, start + 18],
    );
    let file = File::parse(pdf).unwrap();
    assert_eq!(*file.get(id(1)).unwrap(), Object::Integer(42));
    assert_eq!(
        file.get(id(2)).unwrap_err().kind(),
        &SyntaxErrorKind::UnterminatedString
    );
}

#[test]
fn structural_errors_on_open() {
    let kind = |bytes: &[u8]| File::parse(bytes.to_vec()).unwrap_err().kind().clone();

    assert_eq!(kind(b"not a pdf"), SyntaxErrorKind::MissingHeader);
    assert_eq!(
        kind(b"%PDF-1.7\n1 0 obj 1 endobj\n"),
        SyntaxErrorKind::MissingStartXref
    );
    // `startxref` apunta a un objeto que no es un xref stream.
    assert_eq!(
        kind(b"%PDF-1.7\n1 0 obj <</Type/XRef>> endobj\nstartxref\n9\n%%EOF"),
        SyntaxErrorKind::InvalidXref
    );
}

#[test]
fn invalid_header_is_tolerated_when_the_rest_is_readable() {
    let minimal = open("minimal.pdf").bytes().to_vec();
    assert!(minimal.starts_with(b"%PDF-1.7\n"));
    // Mismo tamaño que la cabecera original: los offsets siguen valiendo.
    for header in [&b"%XYZ-1.7"[..], b"%PDF-1.x", b"%PDF-9.9"] {
        let mut bytes = minimal.clone();
        bytes[..header.len()].copy_from_slice(header);
        let file = File::parse(bytes).unwrap_or_else(|e| panic!("{header:?}: {e}"));
        assert_eq!(file.version(), Version::PDF_1_7, "{header:?}");
        assert_eq!(file.header().offset, 0, "{header:?}");
        assert!(!file.is_recovered(), "{header:?}");
        assert_eq!(content_of(&file), content_of(&open("minimal.pdf")));
    }
}

#[test]
fn catalog_written_directly_in_the_trailer_is_accepted() {
    // Sin cabecera válida ni xref, y con `/Root` directo en el trailer.
    let file = File::parse(
        b"%PDF-1.\n1 0 obj\n<</Type/Pages/Kids[]/Count 0>>\nendobj\n\
          trailer<</Root<</Pages 1 0 R>>>>"
            .to_vec(),
    )
    .unwrap();
    assert!(file.is_recovered());
    let root = file.trailer().get(b"Root").unwrap().as_dict().unwrap();
    assert_eq!(root.get(b"Pages").unwrap().as_reference(), Some(id(1)));
}

#[test]
fn file_can_be_shared_across_threads() {
    let file = Arc::new(open("incremental.pdf"));
    let handles: Vec<_> = (0..4)
        .map(|_| {
            let file = Arc::clone(&file);
            std::thread::spawn(move || content_of(&file))
        })
        .collect();
    for handle in handles {
        assert_eq!(
            handle.join().unwrap(),
            b"BT /F1 24 Tf 72 720 Td (Editado) Tj ET"
        );
    }
}

#[test]
fn many_streams_without_endstream_load_in_linear_time() {
    // 20 000 streams con /Length incorrecto y sin `endstream`: buscarlo de
    // forma lineal en cada uno costaría ~10^10 comparaciones.
    const COUNT: u32 = 20_000;
    let mut pdf = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for number in 1..=COUNT {
        offsets.push(pdf.len());
        pdf.extend_from_slice(
            format!("{number} 0 obj << /Length 999999 >> stream\nxx\nendobj\n").as_bytes(),
        );
    }
    let xref_offset = pdf.len();
    pdf.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", COUNT + 1).as_bytes());
    for offset in &offsets {
        pdf.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} >>\nstartxref\n{xref_offset}\n%%EOF\n",
            COUNT + 1
        )
        .as_bytes(),
    );

    let start = std::time::Instant::now();
    let file = File::parse(pdf).unwrap();
    for number in 1..=COUNT {
        assert_eq!(
            file.get(id(number)).unwrap_err().kind(),
            &SyntaxErrorKind::UnterminatedStream
        );
    }
    assert!(
        start.elapsed() < std::time::Duration::from_secs(10),
        "took {:?}",
        start.elapsed()
    );
}
