//! `FlateDecode` (§7.4.4): zlib (RFC 1950) sobre deflate (RFC 1951).
//!
//! El inflate lo hace `miniz_oxide` (Rust puro). Se usa su bucle de bajo
//! nivel, no `decompress_to_vec_*`, para saber exactamente cuántos bytes
//! salieron cuando el stream viene truncado o dañado.

use miniz_oxide::inflate::TINFLStatus;
use miniz_oxide::inflate::core::{DecompressorOxide, decompress, inflate_flags};

use super::{Filter, FilterError, salvage};

/// Tamaño inicial del búfer de salida respecto a la entrada.
const INITIAL_RATIO: usize = 4;
const MIN_INITIAL_LEN: usize = 1024;

pub(super) fn decode(input: &[u8], limit: usize) -> Result<Vec<u8>, FilterError> {
    // El checksum Adler-32 no se valida: los visores habituales tampoco lo
    // hacen y hay muchos PDFs con el checksum mal o ausente.
    let mut flags = inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF
        | inflate_flags::TINFL_FLAG_IGNORE_ADLER32;
    if has_zlib_header(input) {
        flags |= inflate_flags::TINFL_FLAG_PARSE_ZLIB_HEADER;
    } else if !input.is_empty() {
        tracing::warn!("FlateDecode stream without zlib header, decoding as raw deflate");
    }

    let initial = input
        .len()
        .saturating_mul(INITIAL_RATIO)
        .max(MIN_INITIAL_LEN)
        .min(limit);
    let mut output = vec![0; initial];
    let mut decompressor = Box::<DecompressorOxide>::default();
    let (mut in_pos, mut out_pos) = (0, 0);

    loop {
        let remaining = input.get(in_pos..).unwrap_or_default();
        let (status, consumed, produced) =
            decompress(&mut decompressor, remaining, &mut output, out_pos, flags);
        in_pos += consumed;
        out_pos += produced;

        match status {
            TINFLStatus::Done => break,
            TINFLStatus::HasMoreOutput => {
                if output.len() >= limit {
                    return Err(FilterError::LimitExceeded { limit });
                }
                let grown = output.len().saturating_mul(2).clamp(1, limit);
                output.resize(grown, 0);
            }
            TINFLStatus::FailedCannotMakeProgress | TINFLStatus::NeedsMoreInput => {
                // Truncado: es habitual y lo decodificado es válido.
                tracing::warn!(decoded = out_pos, "truncated FlateDecode stream");
                break;
            }
            _ => {
                output.truncate(out_pos);
                return salvage(Filter::Flate, "corrupt deflate data", output);
            }
        }
    }

    output.truncate(out_pos);
    Ok(output)
}

/// Cabecera zlib válida (RFC 1950 §2.2): método 8 (deflate), ventana de
/// hasta 32 KiB, sin diccionario predefinido y con el checksum de cabecera.
fn has_zlib_header(input: &[u8]) -> bool {
    match input {
        [cmf, flg, ..] => {
            cmf & 0x0F == 8
                && cmf >> 4 <= 7
                && flg & 0x20 == 0
                && (u16::from(*cmf) << 8 | u16::from(*flg)) % 31 == 0
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use miniz_oxide::deflate::{compress_to_vec, compress_to_vec_zlib};
    use proptest::prelude::*;

    const TEXT: &[u8] = b"BT /F1 24 Tf 72 720 Td (Hola, pdfu) Tj ET";

    #[test]
    fn decodes_zlib() {
        let encoded = compress_to_vec_zlib(TEXT, 6);
        assert_eq!(decode(&encoded, usize::MAX).unwrap(), TEXT);
    }

    #[test]
    fn decodes_raw_deflate_without_header() {
        let encoded = compress_to_vec(TEXT, 6);
        assert!(!has_zlib_header(&encoded));
        assert_eq!(decode(&encoded, usize::MAX).unwrap(), TEXT);
    }

    #[test]
    fn ignores_bad_checksum_and_trailing_garbage() {
        let mut encoded = compress_to_vec_zlib(TEXT, 6);
        let len = encoded.len();
        encoded[len - 1] ^= 0xFF;
        encoded.extend_from_slice(b"\r\nbasura");
        assert_eq!(decode(&encoded, usize::MAX).unwrap(), TEXT);
    }

    #[test]
    fn keeps_the_decoded_prefix_of_a_truncated_stream() {
        let text = TEXT.repeat(200);
        let encoded = compress_to_vec_zlib(&text, 0); // bloques sin comprimir
        let decoded = decode(&encoded[..encoded.len() / 2], usize::MAX).unwrap();
        assert!(decoded.len() > TEXT.len());
        assert!(text.starts_with(&decoded));
    }

    #[test]
    fn empty_input_is_empty_output() {
        assert_eq!(decode(b"", usize::MAX).unwrap(), b"");
    }

    #[test]
    fn garbage_is_an_error() {
        // Cabecera zlib válida seguida de un bloque deflate de tipo reservado (11).
        assert_eq!(
            decode(&[0x78, 0x9C, 0xFF, 0xFF], usize::MAX),
            Err(FilterError::InvalidData {
                filter: Filter::Flate,
                reason: "corrupt deflate data"
            })
        );
    }

    #[test]
    fn stops_at_the_output_limit() {
        let zeros = vec![0u8; 1 << 20];
        let bomb = compress_to_vec_zlib(&zeros, 9);
        assert!(bomb.len() < 2048);
        assert_eq!(
            decode(&bomb, 100_000),
            Err(FilterError::LimitExceeded { limit: 100_000 })
        );
        assert_eq!(decode(&bomb, 1 << 20).unwrap().len(), 1 << 20);
    }

    #[test]
    fn recognises_zlib_headers() {
        assert!(has_zlib_header(&[0x78, 0x9C]));
        assert!(has_zlib_header(&[0x78, 0x01]));
        assert!(has_zlib_header(&[0x78, 0xDA]));
        assert!(!has_zlib_header(&[0x78, 0x9D])); // checksum de cabecera
        assert!(!has_zlib_header(&[0x78, 0xBB])); // diccionario predefinido
        assert!(!has_zlib_header(&[0x78]));
    }

    proptest! {
        #[test]
        fn round_trip(data in proptest::collection::vec(any::<u8>(), 0..4096), level in 0u8..=10) {
            let encoded = compress_to_vec_zlib(&data, level);
            prop_assert_eq!(decode(&encoded, usize::MAX).unwrap(), data);
        }

        #[test]
        fn never_panics(data in proptest::collection::vec(any::<u8>(), 0..512)) {
            let _ = decode(&data, 1 << 16);
        }
    }
}
