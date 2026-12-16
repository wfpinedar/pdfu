//! Propiedades de `parse_header` sobre entradas generadas al azar.

use pdfu_syntax::{HEADER_SEARCH_WINDOW, Version, parse_header};
use proptest::prelude::*;

proptest! {
    /// El parser nunca entra en pánico, sea cual sea la entrada.
    #[test]
    fn never_panics(input in proptest::collection::vec(any::<u8>(), 0..2048)) {
        let _ = parse_header(&input);
    }

    /// Si la ventana no contiene `%PDF-` antes, una cabecera válida en
    /// cualquier posición de la ventana se encuentra con su offset exacto.
    #[test]
    fn finds_valid_header_at_any_offset(
        prefix in proptest::collection::vec(any::<u8>().prop_filter("sin '%'", |b| *b != b'%'), 0..HEADER_SEARCH_WINDOW),
        major in 1u8..=2,
        minor in 0u8..=9,
        suffix in proptest::collection::vec(any::<u8>(), 0..64),
    ) {
        let mut input = prefix.clone();
        input.extend_from_slice(format!("%PDF-{major}.{minor}").as_bytes());
        input.extend_from_slice(&suffix);

        let header = parse_header(&input).unwrap();

        prop_assert_eq!(header.offset, prefix.len());
        prop_assert_eq!(header.version, Version::new(major, minor));
    }

    /// Un error siempre apunta dentro de los límites de la entrada (o a 0).
    #[test]
    fn error_offsets_are_in_bounds(input in proptest::collection::vec(any::<u8>(), 0..2048)) {
        if let Err(error) = parse_header(&input) {
            prop_assert!(error.offset() <= input.len());
        }
    }
}
