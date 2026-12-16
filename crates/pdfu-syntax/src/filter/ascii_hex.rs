//! `ASCIIHexDecode` (§7.4.2): dos dígitos hexadecimales por byte, espacios
//! ignorados y `>` como fin de datos.

use super::{Filter, FilterError, ensure_room, is_whitespace, salvage};

pub(super) fn decode(input: &[u8], limit: usize) -> Result<Vec<u8>, FilterError> {
    let mut output = Vec::with_capacity((input.len() / 2).min(limit));
    let mut high: Option<u8> = None;

    for &byte in input {
        if is_whitespace(byte) {
            continue;
        }
        if byte == b'>' {
            break;
        }
        let Some(digit) = hex_value(byte) else {
            return salvage(Filter::AsciiHex, "invalid hex digit", output);
        };
        match high.take() {
            None => high = Some(digit),
            Some(h) => {
                ensure_room(&output, 1, limit)?;
                output.push(h << 4 | digit);
            }
        }
    }

    // Un número impar de dígitos equivale a un 0 final (§7.4.2).
    if let Some(h) = high {
        ensure_room(&output, 1, limit)?;
        output.push(h << 4);
    }
    Ok(output)
}

fn hex_value(byte: u8) -> Option<u8> {
    char::from(byte)
        .to_digit(16)
        .and_then(|d| u8::try_from(d).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::fmt::Write as _;

    #[test]
    fn decodes_with_whitespace_and_mixed_case() {
        assert_eq!(decode(b"48 6f\n6C\t61>", usize::MAX).unwrap(), b"Hola");
    }

    #[test]
    fn odd_digit_count_pads_with_zero() {
        assert_eq!(decode(b"901FA>", usize::MAX).unwrap(), [0x90, 0x1F, 0xA0]);
    }

    #[test]
    fn stops_at_end_marker_and_tolerates_its_absence() {
        assert_eq!(decode(b"41>42", usize::MAX).unwrap(), b"A");
        assert_eq!(decode(b"4142", usize::MAX).unwrap(), b"AB");
        assert_eq!(decode(b">", usize::MAX).unwrap(), b"");
    }

    #[test]
    fn invalid_digits() {
        assert_eq!(decode(b"4142zz>", usize::MAX).unwrap(), b"AB");
        assert_eq!(
            decode(b"zz>", usize::MAX),
            Err(FilterError::InvalidData {
                filter: Filter::AsciiHex,
                reason: "invalid hex digit"
            })
        );
    }

    proptest! {
        #[test]
        fn round_trip(data in proptest::collection::vec(any::<u8>(), 0..512)) {
            let mut encoded = String::new();
            for byte in &data {
                write!(encoded, "{byte:02x} ").unwrap();
            }
            encoded.push('>');
            prop_assert_eq!(decode(encoded.as_bytes(), usize::MAX).unwrap(), data);
        }

        #[test]
        fn never_panics(data in proptest::collection::vec(any::<u8>(), 0..512)) {
            let _ = decode(&data, 64);
        }
    }
}
