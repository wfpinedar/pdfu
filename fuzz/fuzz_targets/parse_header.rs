//! `cargo +nightly fuzz run parse_header`
//!
//! Invariantes: no hay pánicos y los offsets de error están dentro de la entrada.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    match pdfu_syntax::parse_header(data) {
        Ok(header) => assert!(header.offset < pdfu_syntax::HEADER_SEARCH_WINDOW),
        Err(error) => assert!(error.offset() <= data.len()),
    }
});
