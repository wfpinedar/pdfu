//! `cargo +nightly fuzz run decode_filters`
//!
//! Decodifica la entrada con un filtro y unos parámetros de predictor
//! elegidos por los primeros bytes. Invariantes: sin pánicos y salida dentro
//! del límite.
#![no_main]

use libfuzzer_sys::fuzz_target;
use pdfu_syntax::{DecodeLimits, Dictionary, Filter, FilterStep, Name, Object, decode};

const FILTERS: [Filter; 5] = [
    Filter::AsciiHex,
    Filter::Ascii85,
    Filter::Lzw,
    Filter::Flate,
    Filter::RunLength,
];
const PREDICTORS: [i64; 8] = [1, 2, 10, 11, 12, 13, 14, 15];
const BITS: [i64; 5] = [1, 2, 4, 8, 16];

fuzz_target!(|data: &[u8]| {
    let [selector, predictor, columns, shape, rest @ ..] = data else {
        return;
    };
    let mut params = Dictionary::new();
    let mut set = |key: &str, value: i64| {
        params.insert(Name::from(key), Object::Integer(value));
    };
    set("Predictor", PREDICTORS[usize::from(*predictor) % PREDICTORS.len()]);
    set("Columns", 1 + i64::from(*columns));
    set("Colors", 1 + i64::from(shape & 0x03));
    set("BitsPerComponent", BITS[usize::from(shape >> 2) % BITS.len()]);
    set("EarlyChange", i64::from((shape >> 5) & 1));

    let step = FilterStep {
        filter: FILTERS[usize::from(*selector) % FILTERS.len()],
        params: Some(params),
    };
    let limits = DecodeLimits::new(1 << 24);
    if let Ok(decoded) = decode(rest, &[step], limits) {
        assert!(decoded.data.len() <= limits.max_output());
    }
});
