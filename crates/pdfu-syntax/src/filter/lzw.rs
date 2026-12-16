//! `LZWDecode` (§7.4.4.2): códigos de 9 a 12 bits, empaquetados desde el bit
//! más significativo, con `ClearTable` (256) y `EOD` (257).
//!
//! `EarlyChange = 1` (por defecto) amplía el código un código antes de lo
//! estricto, como el LZW de TIFF. Con la tabla llena (4096 entradas) se
//! siguen leyendo códigos de 12 bits sin añadir entradas hasta un
//! `ClearTable`, igual que los visores habituales.

use super::{Filter, FilterError, ensure_room, salvage};

const CLEAR_TABLE: u16 = 256;
const END_OF_DATA: u16 = 257;
const FIRST_FREE: u16 = 258;
const MAX_ENTRIES: usize = 4096;
const MIN_CODE_LEN: u32 = 9;
const MAX_CODE_LEN: u32 = 12;

/// Entrada de la tabla: secuencia = secuencia de `prefix` + `last`.
#[derive(Debug, Clone, Copy)]
struct Entry {
    prefix: u16,
    last: u8,
    first: u8,
    len: u16,
}

struct Table {
    entries: Vec<Entry>,
}

impl Table {
    fn new() -> Self {
        let mut entries = Vec::with_capacity(MAX_ENTRIES);
        entries.extend((0..=255u8).map(|byte| Entry {
            prefix: 0,
            last: byte,
            first: byte,
            len: 1,
        }));
        // 256 y 257 son códigos de control: nunca se escriben.
        entries.extend(
            [Entry {
                prefix: 0,
                last: 0,
                first: 0,
                len: 0,
            }; 2],
        );
        Self { entries }
    }

    fn reset(&mut self) {
        self.entries.truncate(usize::from(FIRST_FREE));
    }

    /// Código que recibirá la siguiente entrada.
    fn next_code(&self) -> usize {
        self.entries.len()
    }

    fn is_full(&self) -> bool {
        self.entries.len() >= MAX_ENTRIES
    }

    fn get(&self, code: u16) -> Option<Entry> {
        self.entries
            .get(usize::from(code))
            .copied()
            .filter(|entry| entry.len > 0)
    }

    fn push(&mut self, prefix: u16, last: u8) {
        if self.is_full() {
            return;
        }
        if let Some(base) = self.get(prefix) {
            self.entries.push(Entry {
                prefix,
                last,
                first: base.first,
                len: base.len.saturating_add(1),
            });
        }
    }

    /// Escribe la secuencia de `entry` al final de `output`.
    fn write(&self, entry: Entry, output: &mut Vec<u8>) {
        let start = output.len();
        output.resize(start + usize::from(entry.len), 0);
        let mut current = entry;
        for slot in output[start..].iter_mut().rev() {
            *slot = current.last;
            current = self.entries[usize::from(current.prefix)];
        }
    }
}

/// Lector de bits desde el más significativo.
struct BitReader<'a> {
    data: &'a [u8],
    bit: usize,
}

impl BitReader<'_> {
    fn read(&mut self, width: u32) -> Option<u16> {
        let mut value = 0u16;
        for _ in 0..width {
            let byte = *self.data.get(self.bit / 8)?;
            let bit = (byte >> (7 - self.bit % 8)) & 1;
            value = (value << 1) | u16::from(bit);
            self.bit += 1;
        }
        Some(value)
    }
}

pub(super) fn decode(
    input: &[u8],
    early_change: bool,
    limit: usize,
) -> Result<Vec<u8>, FilterError> {
    let early = usize::from(early_change);
    let mut reader = BitReader {
        data: input,
        bit: 0,
    };
    let mut table = Table::new();
    let mut code_len = MIN_CODE_LEN;
    let mut previous: Option<u16> = None;
    let mut output = Vec::new();

    // Sin EOD, los datos terminan donde se acaban los bits (tolerado).
    while let Some(code) = reader.read(code_len) {
        match code {
            CLEAR_TABLE => {
                table.reset();
                code_len = MIN_CODE_LEN;
                previous = None;
                continue;
            }
            END_OF_DATA => break,
            _ => {}
        }

        let entry = match (previous, table.get(code)) {
            (None, Some(entry)) if entry.len == 1 => entry,
            (Some(prev), Some(entry)) => {
                table.push(prev, entry.first);
                entry
            }
            // Caso KwKwK: el código es el que se está definiendo ahora.
            (Some(prev), None) if usize::from(code) == table.next_code() && !table.is_full() => {
                let first = table.get(prev).map_or(0, |e| e.first);
                table.push(prev, first);
                match table.get(code) {
                    Some(entry) => entry,
                    None => return salvage(Filter::Lzw, "invalid code", output),
                }
            }
            _ => return salvage(Filter::Lzw, "invalid code", output),
        };

        ensure_room(&output, usize::from(entry.len), limit)?;
        table.write(entry, &mut output);
        previous = Some(code);

        if table.next_code() + early >= 1 << code_len && code_len < MAX_CODE_LEN {
            code_len += 1;
        }
    }

    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::collections::HashMap;

    /// Ejemplo de la norma (§7.4.4.2): `45 45 45 45 45 65 45 45 45 66`
    /// se codifica como los códigos `256 45 258 258 65 259 66 257`.
    const SPEC_ENCODED: [u8; 9] = [0x80, 0x0B, 0x60, 0x50, 0x22, 0x0C, 0x0C, 0x85, 0x01];
    const SPEC_DECODED: [u8; 10] = [45, 45, 45, 45, 45, 65, 45, 45, 45, 66];

    /// Escritor de bits desde el más significativo.
    #[derive(Default)]
    struct BitWriter {
        out: Vec<u8>,
        bits: u32,
        used: u32,
    }

    impl BitWriter {
        fn write(&mut self, code: u16, width: u32) {
            self.bits = (self.bits << width) | u32::from(code);
            self.used += width;
            while self.used >= 8 {
                self.used -= 8;
                self.out
                    .push(u8::try_from((self.bits >> self.used) & 0xFF).unwrap());
            }
        }

        fn finish(mut self) -> Vec<u8> {
            if self.used > 0 {
                self.out
                    .push(u8::try_from((self.bits << (8 - self.used)) & 0xFF).unwrap());
            }
            self.out
        }
    }

    /// Codificador de referencia. El ancho de cada código imita el estado
    /// del decodificador, que va una entrada por detrás del codificador.
    fn encode(data: &[u8], early_change: bool, clear_at_start: bool) -> Vec<u8> {
        let early = usize::from(early_change);
        let mut writer = BitWriter::default();
        let mut dict: HashMap<Vec<u8>, u16> = HashMap::new();
        let mut next = usize::from(FIRST_FREE);
        let mut decoder_next = usize::from(FIRST_FREE);
        let mut width = MIN_CODE_LEN;
        let mut first_since_clear = true;

        let emit = |code: u16,
                    writer: &mut BitWriter,
                    width: &mut u32,
                    decoder_next: &mut usize,
                    first: &mut bool| {
            writer.write(code, *width);
            if *first {
                *first = false;
            } else if *decoder_next < MAX_ENTRIES {
                *decoder_next += 1;
            }
            if *decoder_next + early >= 1 << *width && *width < MAX_CODE_LEN {
                *width += 1;
            }
        };
        let code_of = |seq: &[u8], dict: &HashMap<Vec<u8>, u16>| match seq {
            [byte] => u16::from(*byte),
            _ => dict[seq],
        };

        if clear_at_start {
            writer.write(CLEAR_TABLE, width);
        }
        let mut current: Vec<u8> = Vec::new();
        for &byte in data {
            let mut candidate = current.clone();
            candidate.push(byte);
            if candidate.len() == 1 || dict.contains_key(&candidate) {
                current = candidate;
                continue;
            }
            let code = code_of(&current, &dict);
            emit(
                code,
                &mut writer,
                &mut width,
                &mut decoder_next,
                &mut first_since_clear,
            );
            dict.insert(candidate, u16::try_from(next).unwrap());
            next += 1;
            current = vec![byte];
            // Vaciar la tabla antes de que el decodificador llegue al tope.
            if next >= MAX_ENTRIES - 1 {
                let code = code_of(&current, &dict);
                emit(
                    code,
                    &mut writer,
                    &mut width,
                    &mut decoder_next,
                    &mut first_since_clear,
                );
                writer.write(CLEAR_TABLE, width);
                dict.clear();
                next = usize::from(FIRST_FREE);
                decoder_next = usize::from(FIRST_FREE);
                width = MIN_CODE_LEN;
                first_since_clear = true;
                current.clear();
            }
        }
        if !current.is_empty() {
            let code = code_of(&current, &dict);
            emit(
                code,
                &mut writer,
                &mut width,
                &mut decoder_next,
                &mut first_since_clear,
            );
        }
        writer.write(END_OF_DATA, width);
        writer.finish()
    }

    #[test]
    fn decodes_the_specification_example() {
        assert_eq!(
            decode(&SPEC_ENCODED, true, usize::MAX).unwrap(),
            SPEC_DECODED
        );
        assert_eq!(encode(&SPEC_DECODED, true, true), SPEC_ENCODED);
    }

    #[test]
    fn tolerates_missing_end_of_data() {
        // 256 45 258 sin 257: los bits de relleno no forman un código completo.
        let mut writer = BitWriter::default();
        for code in [256, 45, 258] {
            writer.write(code, 9);
        }
        assert_eq!(
            decode(&writer.finish(), true, usize::MAX).unwrap(),
            [45, 45, 45]
        );
    }

    #[test]
    fn code_width_grows_one_code_early_by_default() {
        // Datos con pocas repeticiones: la tabla pasa de 511 entradas.
        let data: Vec<u8> = (0..2000u32)
            .map(|i| u8::try_from((i * 7 + i / 256) % 256).unwrap())
            .collect();
        for early in [true, false] {
            let encoded = encode(&data, early, false);
            assert_eq!(
                decode(&encoded, early, usize::MAX).unwrap(),
                data,
                "early = {early}"
            );
        }
        // Con otro EarlyChange los anchos no coinciden y la salida cambia.
        let encoded = encode(&data, true, false);
        assert_ne!(decode(&encoded, false, usize::MAX).ok(), Some(data));
    }

    #[test]
    fn survives_a_full_table_without_clear() {
        // Codificador mínimo que nunca vacía la tabla: el decodificador debe
        // seguir con códigos de 12 bits sin añadir entradas.
        let mut writer = BitWriter::default();
        let mut width = MIN_CODE_LEN;
        let mut expected = Vec::new();
        for i in 0..5000u32 {
            let byte = u16::try_from(i % 256).unwrap();
            writer.write(byte, width);
            expected.push(u8::try_from(byte).unwrap());
            let decoder_next =
                (usize::from(FIRST_FREE) + usize::try_from(i).unwrap()).min(MAX_ENTRIES);
            if decoder_next + 1 >= 1 << width && width < MAX_CODE_LEN {
                width += 1;
            }
        }
        assert_eq!(
            decode(&writer.finish(), true, usize::MAX).unwrap(),
            expected
        );
    }

    #[test]
    fn invalid_codes() {
        // Primer código tras ClearTable que no es un literal.
        let mut writer = BitWriter::default();
        writer.write(300, 9);
        assert_eq!(
            decode(&writer.finish(), true, usize::MAX),
            Err(FilterError::InvalidData {
                filter: Filter::Lzw,
                reason: "invalid code"
            })
        );
        // Código fuera de la tabla después de datos válidos: se conservan.
        let mut writer = BitWriter::default();
        for code in [65, 66, 400] {
            writer.write(code, 9);
        }
        assert_eq!(decode(&writer.finish(), true, usize::MAX).unwrap(), b"AB");
    }

    #[test]
    fn enforces_the_output_limit() {
        let data = vec![b'x'; 10_000];
        let encoded = encode(&data, true, true);
        assert_eq!(
            decode(&encoded, true, 1000),
            Err(FilterError::LimitExceeded { limit: 1000 })
        );
    }

    proptest! {
        #[test]
        fn round_trip(
            data in proptest::collection::vec(prop_oneof![any::<u8>(), Just(b'a'), Just(b'b')], 0..6000),
            early in any::<bool>(),
            clear in any::<bool>(),
        ) {
            let encoded = encode(&data, early, clear);
            prop_assert_eq!(decode(&encoded, early, usize::MAX).unwrap(), data);
        }

        #[test]
        fn never_panics(data in proptest::collection::vec(any::<u8>(), 0..1024), early in any::<bool>()) {
            let _ = decode(&data, early, 1 << 16);
        }
    }
}
