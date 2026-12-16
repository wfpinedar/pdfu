//! `ASCII85Decode` (§7.4.3): grupos de 5 caracteres `!`–`u` por cada 4
//! bytes, `z` para cuatro ceros y `~>` como fin de datos.
//!
//! Se toleran el prefijo `<~` de PostScript y la ausencia de `~>`.

use super::{Filter, FilterError, ensure_room, is_whitespace, salvage};

const BASE: u64 = 85;

pub(super) fn decode(input: &[u8], limit: usize) -> Result<Vec<u8>, FilterError> {
    let start = input
        .iter()
        .position(|&b| !is_whitespace(b))
        .unwrap_or(input.len());
    let trimmed = input.get(start..).unwrap_or_default();
    let body = trimmed.strip_prefix(b"<~").unwrap_or(trimmed);

    let mut output = Vec::with_capacity((body.len() / 5 * 4).min(limit));
    let mut group = [0u8; 5];
    let mut filled = 0;

    for &byte in body {
        match byte {
            b'~' => break,
            b'z' if filled == 0 => {
                ensure_room(&output, 4, limit)?;
                output.extend_from_slice(&[0; 4]);
            }
            b'!'..=b'u' => {
                group[filled] = byte - b'!';
                filled += 1;
                if filled == 5 {
                    let Some(word) = group_value(group) else {
                        return salvage(Filter::Ascii85, "group out of range", output);
                    };
                    ensure_room(&output, 4, limit)?;
                    output.extend_from_slice(&word.to_be_bytes());
                    filled = 0;
                }
            }
            _ if is_whitespace(byte) => {}
            _ => return salvage(Filter::Ascii85, "invalid character", output),
        }
    }

    // Grupo final de n caracteres: se completa con `u` y aporta n - 1 bytes.
    match filled {
        0 => {}
        1 => {
            tracing::warn!("ASCII85Decode final group with a single character, ignored");
        }
        n => {
            group[n..].fill(b'u' - b'!');
            let Some(word) = group_value(group) else {
                return salvage(Filter::Ascii85, "group out of range", output);
            };
            ensure_room(&output, n - 1, limit)?;
            output.extend_from_slice(&word.to_be_bytes()[..n - 1]);
        }
    }
    Ok(output)
}

/// Valor de un grupo de 5 dígitos en base 85, si cabe en 32 bits.
fn group_value(digits: [u8; 5]) -> Option<u32> {
    let value = digits
        .iter()
        .fold(0u64, |acc, &digit| acc * BASE + u64::from(digit));
    u32::try_from(value).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// Codificador de referencia (sin abreviar con `z`).
    fn encode(data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        for chunk in data.chunks(4) {
            let mut word = [0u8; 4];
            word[..chunk.len()].copy_from_slice(chunk);
            let mut value = u32::from_be_bytes(word);
            let mut digits = [0u8; 5];
            for slot in digits.iter_mut().rev() {
                *slot = u8::try_from(value % 85).unwrap() + b'!';
                value /= 85;
            }
            out.extend_from_slice(&digits[..=chunk.len()]);
        }
        out.extend_from_slice(b"~>");
        out
    }

    #[test]
    fn decodes_a_known_sample() {
        // "Man " en Ascii85 es "9jqo^".
        assert_eq!(decode(b"9jqo^~>", usize::MAX).unwrap(), b"Man ");
        assert_eq!(
            decode(b"<~9jqo^BlbD-BleB1DJ+*+F(f,q~>", usize::MAX).unwrap(),
            b"Man is distinguished"
        );
    }

    #[test]
    fn z_means_four_zero_bytes_only_at_group_start() {
        assert_eq!(decode(b"z9jqo^~>", usize::MAX).unwrap(), b"\0\0\0\0Man ");
        assert_eq!(
            decode(b"9jzqo^~>", usize::MAX),
            Err(FilterError::InvalidData {
                filter: Filter::Ascii85,
                reason: "invalid character"
            })
        );
    }

    #[test]
    fn partial_final_groups() {
        assert_eq!(decode(b"9jqo~>", usize::MAX).unwrap(), b"Man");
        assert_eq!(decode(b"9j~>", usize::MAX).unwrap(), b"M");
        // Un solo carácter final no codifica ningún byte.
        assert_eq!(decode(b"9jqo^9~>", usize::MAX).unwrap(), b"Man ");
    }

    #[test]
    fn whitespace_missing_end_and_trailing_data() {
        assert_eq!(decode(b" 9j\nqo ^", usize::MAX).unwrap(), b"Man ");
        assert_eq!(decode(b"9jqo^~>junk", usize::MAX).unwrap(), b"Man ");
    }

    #[test]
    fn out_of_range_groups() {
        // "s8W-!" = 2^32 - 1 es el máximo; "s8W-\"" = 2^32 ya no cabe.
        assert_eq!(decode(b"s8W-!~>", usize::MAX).unwrap(), [0xFF; 4]);
        assert!(decode(b"s8W-\"~>", usize::MAX).is_err());
        assert_eq!(decode(b"9jqo^s8W-\"~>", usize::MAX).unwrap(), b"Man ");
        // FF FF FF se codifica "s8W*"; "s8W-" completado con `u` se desborda.
        assert_eq!(decode(b"s8W*~>", usize::MAX).unwrap(), [0xFF; 3]);
        assert!(decode(b"s8W-~>", usize::MAX).is_err());
    }

    proptest! {
        #[test]
        fn round_trip(data in proptest::collection::vec(any::<u8>(), 0..512)) {
            prop_assert_eq!(decode(&encode(&data), usize::MAX).unwrap(), data);
        }

        #[test]
        fn never_panics(data in proptest::collection::vec(any::<u8>(), 0..512)) {
            let _ = decode(&data, 64);
        }
    }
}
