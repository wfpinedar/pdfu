//! `RunLengthDecode` (§7.4.5): un byte de longitud `L` seguido de `L + 1`
//! bytes literales (`L` < 128) o de un byte repetido `257 - L` veces
//! (`L` > 128). `L` = 128 es el fin de datos.

use super::{FilterError, ensure_room};

const END_OF_DATA: u8 = 128;

pub(super) fn decode(input: &[u8], limit: usize) -> Result<Vec<u8>, FilterError> {
    let mut output = Vec::new();
    let mut rest = input;

    while let Some((&length, tail)) = rest.split_first() {
        rest = tail;
        match length {
            END_OF_DATA => break,
            0..END_OF_DATA => {
                let count = usize::from(length) + 1;
                let literal = rest.get(..count).unwrap_or(rest);
                ensure_room(&output, literal.len(), limit)?;
                output.extend_from_slice(literal);
                rest = &rest[literal.len()..];
                if literal.len() < count {
                    tracing::warn!("truncated RunLengthDecode literal run");
                }
            }
            _ => {
                let count = 257 - usize::from(length);
                let Some((&byte, tail)) = rest.split_first() else {
                    tracing::warn!("truncated RunLengthDecode repeat run");
                    break;
                };
                rest = tail;
                ensure_room(&output, count, limit)?;
                output.resize(output.len() + count, byte);
            }
        }
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// Codificador de referencia: repeticiones de 2 a 128 bytes y literales.
    fn encode(data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut literal: Vec<u8> = Vec::new();
        let flush = |literal: &mut Vec<u8>, out: &mut Vec<u8>| {
            for chunk in literal.chunks(128) {
                out.push(u8::try_from(chunk.len() - 1).unwrap());
                out.extend_from_slice(chunk);
            }
            literal.clear();
        };
        let mut i = 0;
        while i < data.len() {
            let run = data[i..]
                .iter()
                .take(128)
                .take_while(|&&b| b == data[i])
                .count();
            if run >= 2 {
                flush(&mut literal, &mut out);
                out.push(u8::try_from(257 - run).unwrap());
                out.push(data[i]);
                i += run;
            } else {
                literal.push(data[i]);
                i += 1;
            }
        }
        flush(&mut literal, &mut out);
        out.push(END_OF_DATA);
        out
    }

    #[test]
    fn literal_and_repeat_runs() {
        assert_eq!(
            decode(&[2, b'a', b'b', b'c', 254, b'x', 128], usize::MAX).unwrap(),
            b"abcxxx"
        );
        assert_eq!(decode(&[129, 0, 128], usize::MAX).unwrap(), [0; 128]);
    }

    #[test]
    fn stops_at_end_of_data_and_tolerates_its_absence() {
        assert_eq!(decode(&[0, b'a', 128, 0, b'b'], usize::MAX).unwrap(), b"a");
        assert_eq!(decode(&[0, b'a'], usize::MAX).unwrap(), b"a");
        assert_eq!(decode(&[], usize::MAX).unwrap(), b"");
    }

    #[test]
    fn keeps_truncated_runs() {
        assert_eq!(decode(&[4, b'a', b'b'], usize::MAX).unwrap(), b"ab");
        assert_eq!(decode(&[0, b'a', 200], usize::MAX).unwrap(), b"a");
    }

    #[test]
    fn enforces_the_output_limit() {
        assert_eq!(
            decode(&[129, 0, 129, 0], 200),
            Err(FilterError::LimitExceeded { limit: 200 })
        );
    }

    proptest! {
        #[test]
        fn round_trip(data in proptest::collection::vec(prop_oneof![any::<u8>(), Just(0u8)], 0..1024)) {
            prop_assert_eq!(decode(&encode(&data), usize::MAX).unwrap(), data);
        }

        #[test]
        fn never_panics(data in proptest::collection::vec(any::<u8>(), 0..512)) {
            let _ = decode(&data, 4096);
        }
    }
}
