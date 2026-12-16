//! `cargo +nightly fuzz run parse_file`
//!
//! Abre la entrada como PDF completo, resuelve todos los objetos de la xref y
//! decodifica sus streams (con un límite de salida pequeño).
//! Invariantes: sin pánicos, sin bucles infinitos, sin desbordar la pila.
//! La CI usa los fixtures de `tests/fixtures/` como corpus semilla.
#![no_main]

use libfuzzer_sys::fuzz_target;
use pdfu_syntax::{DecodeLimits, File, ObjectId, XrefEntry};

fuzz_target!(|data: &[u8]| {
    let Ok(file) = File::parse(data.to_vec()) else {
        return;
    };
    let ids: Vec<ObjectId> = file
        .xref()
        .iter()
        .filter_map(|(number, entry)| match entry {
            XrefEntry::InUse { generation, .. } => Some(ObjectId::new(number, generation)),
            XrefEntry::Compressed { .. } => Some(ObjectId::new(number, 0)),
            _ => None,
        })
        .collect();
    for id in ids {
        if let Ok(object) = file.get(id) {
            if let Some(stream) = object.as_stream() {
                let _ = file.decode_stream_with(stream, DecodeLimits::new(1 << 24));
            }
        }
    }
});
