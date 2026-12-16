//! Decodificación de streams de punta a punta con `tests/fixtures/filters.pdf`.
//!
//! El fixture lo codifica `generate.py` con zlib, `base64` y codificadores
//! propios en Python, independientes de los decodificadores de Rust.

use pdfu_syntax::{
    DecodeLimits, File, Filter, FilterError, FilterStep, Name, ObjectId, SyntaxErrorKind,
};

const CONTENT: &[u8] = b"BT /F1 24 Tf 72 720 Td (Hola, pdfu) Tj ET";
const PNG_ROWS: [u8; 12] = [1, 0, 0x0F, 0, 1, 1, 0x2C, 0, 2, 0, 5, 1];
const FAKE_JPEG: [u8; 4] = [0xFF, 0xD8, 0xFF, 0xD9];

fn open() -> File {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/filters.pdf");
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    File::parse(bytes).expect("filters.pdf parses")
}

fn long_text() -> Vec<u8> {
    (0..60)
        .flat_map(|i| {
            format!("{i}: El veloz murcielago hindu comia feliz cardillo y kiwi.\n").into_bytes()
        })
        .collect()
}

fn run_length_data() -> Vec<u8> {
    let mut data = b"a".repeat(10);
    data.extend_from_slice(b"bcdefg");
    data.extend_from_slice(&[0; 200]);
    data
}

/// Decodifica el stream del objeto `number` y exige la cadena completa.
fn decoded(file: &File, number: u32) -> Vec<u8> {
    let object = file.get(ObjectId::new(number, 0)).expect("object loads");
    let stream = object.as_stream().expect("object is a stream");
    let decoded = file
        .decode_stream(stream)
        .unwrap_or_else(|e| panic!("object {number}: {e}"));
    assert!(
        decoded.is_complete(),
        "object {number}: {:?}",
        decoded.remaining
    );
    decoded.data.into_owned()
}

#[test]
fn every_standard_filter_decodes() {
    let file = open();
    let cases: [(u32, &str, Vec<u8>); 9] = [
        (4, "FlateDecode", CONTENT.to_vec()),
        (6, "FlateDecode + PNG Up", PNG_ROWS.to_vec()),
        (7, "LZWDecode", long_text()),
        (8, "ASCIIHexDecode", CONTENT.to_vec()),
        (9, "ASCII85Decode", CONTENT.to_vec()),
        (10, "RunLengthDecode", run_length_data()),
        (11, "ASCII85Decode + FlateDecode", CONTENT.to_vec()),
        (13, "DecodeParms indirecto", PNG_ROWS.to_vec()),
        (16, "LZWDecode con EarlyChange 0", long_text()),
    ];
    for (number, label, expected) in cases {
        assert_eq!(
            decoded(&file, number),
            expected,
            "{label} (objeto {number})"
        );
    }
}

#[test]
fn image_codecs_are_left_for_the_renderer() {
    let file = open();
    let object = file.get(ObjectId::new(12, 0)).unwrap();
    let decoded = file.decode_stream(object.as_stream().unwrap()).unwrap();

    assert_eq!(&*decoded.data, FAKE_JPEG);
    assert_eq!(decoded.remaining, [FilterStep::new(Filter::Dct)]);
}

#[test]
fn unknown_filter_reports_the_stream_offset() {
    let file = open();
    let object = file.get(ObjectId::new(15, 0)).unwrap();
    let stream = object.as_stream().unwrap();
    let error = file.decode_stream(stream).unwrap_err();

    assert_eq!(
        error.kind(),
        &SyntaxErrorKind::Filter(FilterError::UnknownFilter(Name::from("Desconocido")))
    );
    assert_eq!(error.offset(), stream.raw_range().start);
    assert_eq!(&file.bytes()[error.offset()..][..5], b"datos");
}

#[test]
fn decoding_respects_custom_limits() {
    let file = open();
    let object = file.get(ObjectId::new(7, 0)).unwrap();
    let stream = object.as_stream().unwrap();
    let error = file
        .decode_stream_with(stream, DecodeLimits::new(100))
        .unwrap_err();

    assert_eq!(
        error.kind(),
        &SyntaxErrorKind::Filter(FilterError::LimitExceeded { limit: 100 })
    );
}

#[test]
fn unfiltered_streams_are_borrowed_from_the_file() {
    let bytes = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/minimal.pdf"),
    )
    .unwrap();
    let file = File::parse(bytes).unwrap();
    let object = file.get(ObjectId::new(4, 0)).unwrap();
    let decoded = file.decode_stream(object.as_stream().unwrap()).unwrap();

    assert!(matches!(decoded.data, std::borrow::Cow::Borrowed(CONTENT)));
}

/// Vector de una implementación ajena: LZW de libtiff (ver `lzw_libtiff.py`),
/// con códigos de 9 a 12 bits y `ClearTable` con la tabla llena.
#[test]
fn lzw_matches_libtiff() {
    let encoded = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/lzw-libtiff.bin"),
    )
    .unwrap();
    let mut state: u32 = 1;
    let expected: Vec<u8> = (0..128 * 64)
        .map(|_| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345) & 0x7FFF_FFFF;
            (state >> 16).to_le_bytes()[0]
        })
        .collect();

    let decoded = pdfu_syntax::decode(
        &encoded,
        &[FilterStep::new(Filter::Lzw)],
        DecodeLimits::default(),
    )
    .unwrap();
    assert_eq!(&*decoded.data, expected);
}
