//! Predictores de `FlateDecode` y `LZWDecode` (§7.4.4.4, tabla 8).
//!
//! - `/Predictor 2`: predictor horizontal de TIFF.
//! - `/Predictor 10`–`15`: predictores PNG. El valor es orientativo: cada
//!   fila lleva un byte con su tipo de filtro (RFC 2083 §6).

use crate::object::{Dictionary, Object};

use super::{Filter, FilterError};

const MAX_COLORS: i64 = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Tiff,
    Png,
}

/// Parámetros de un predictor ya validados.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Predictor {
    kind: Kind,
    colors: usize,
    bits: u8,
    columns: usize,
    /// Bytes de una fila de muestras (sin el byte de tipo de PNG).
    row_len: usize,
    /// Bytes por píxel, al menos 1 (distancia del vecino izquierdo en PNG).
    bytes_per_pixel: usize,
}

impl Predictor {
    /// Lee `/Predictor`, `/Colors`, `/BitsPerComponent` y `/Columns`.
    ///
    /// Devuelve `None` si no hay predictor. Un `/Predictor` desconocido se
    /// trata como ausente (con un aviso), como hacen los visores habituales.
    pub(super) fn from_params(
        filter: Filter,
        params: Option<&Dictionary>,
    ) -> Result<Option<Self>, FilterError> {
        let Some(params) = params else {
            return Ok(None);
        };
        let invalid = |reason| FilterError::InvalidParameters { filter, reason };
        let integer = |key: &[u8], default: i64| match params.get(key) {
            None | Some(Object::Null) => Ok(default),
            Some(value) => value
                .as_integer()
                .ok_or(invalid("predictor parameters must be integers")),
        };

        let kind = match integer(b"Predictor", 1)? {
            1 => return Ok(None),
            2 => Kind::Tiff,
            10..=15 => Kind::Png,
            other => {
                tracing::warn!(%filter, predictor = other, "unknown predictor, ignoring it");
                return Ok(None);
            }
        };
        let colors = integer(b"Colors", 1)?;
        if !(1..=MAX_COLORS).contains(&colors) {
            return Err(invalid("/Colors must be between 1 and 32"));
        }
        let bits = match integer(b"BitsPerComponent", 8)? {
            1 => 1,
            2 => 2,
            4 => 4,
            8 => 8,
            16 => 16,
            _ => return Err(invalid("/BitsPerComponent must be 1, 2, 4, 8 or 16")),
        };
        let columns = integer(b"Columns", 1)?;
        if columns < 1 {
            return Err(invalid("/Columns must be positive"));
        }

        let too_wide = || invalid("row is too wide");
        let colors = usize::try_from(colors).map_err(|_| too_wide())?;
        let columns = usize::try_from(columns).map_err(|_| too_wide())?;
        let bits_per_pixel = colors * usize::from(bits);
        let row_bits = bits_per_pixel.checked_mul(columns).ok_or_else(too_wide)?;

        Ok(Some(Self {
            kind,
            colors,
            bits,
            columns,
            row_len: row_bits.div_ceil(8),
            bytes_per_pixel: bits_per_pixel.div_ceil(8),
        }))
    }

    /// Deshace el predictor, si lo hay. Nunca agranda los datos, así que no
    /// necesita límite de salida. Una última fila incompleta se procesa igual.
    pub(super) fn apply(predictor: Option<Self>, data: Vec<u8>) -> Vec<u8> {
        match predictor {
            None => data,
            Some(p) if p.kind == Kind::Png => p.png(&data),
            Some(p) => p.tiff(data),
        }
    }

    fn png(&self, data: &[u8]) -> Vec<u8> {
        let stride = self.row_len + 1;
        let mut output = Vec::with_capacity(data.len());
        // Fila anterior; la primera fila tiene encima una fila de ceros.
        let mut previous = vec![0; self.row_len.min(data.len())];
        let mut unknown_types = 0usize;

        for chunk in data.chunks(stride) {
            let Some((&row_type, encoded)) = chunk.split_first() else {
                continue;
            };
            let start = output.len();
            output.extend_from_slice(encoded);
            let row = &mut output[start..];
            let above = &previous[..row.len()];
            if !unfilter_png_row(row_type, row, above, self.bytes_per_pixel) {
                unknown_types += 1;
            }
            previous[..row.len()].copy_from_slice(row);
        }

        if unknown_types > 0 {
            tracing::warn!(
                rows = unknown_types,
                "unknown PNG row types, rows left as is"
            );
        }
        output
    }

    fn tiff(&self, mut data: Vec<u8>) -> Vec<u8> {
        let colors = self.colors;
        for row in data.chunks_mut(self.row_len) {
            match self.bits {
                8 => {
                    for i in colors..row.len() {
                        row[i] = row[i].wrapping_add(row[i - colors]);
                    }
                }
                16 => {
                    let step = 2 * colors;
                    let mut i = step;
                    while i + 1 < row.len() {
                        let left = u16::from_be_bytes([row[i - step], row[i - step + 1]]);
                        let current = u16::from_be_bytes([row[i], row[i + 1]]);
                        let [high, low] = current.wrapping_add(left).to_be_bytes();
                        row[i] = high;
                        row[i + 1] = low;
                        i += 2;
                    }
                }
                bits => tiff_sub_byte_row(row, colors, self.columns, bits),
            }
        }
        data
    }
}

/// Deshace el filtro PNG de una fila. Devuelve `false` si el tipo es
/// desconocido (la fila queda sin tocar).
fn unfilter_png_row(row_type: u8, row: &mut [u8], above: &[u8], bpp: usize) -> bool {
    match row_type {
        0 => {}
        1 => {
            for i in bpp..row.len() {
                row[i] = row[i].wrapping_add(row[i - bpp]);
            }
        }
        2 => {
            for (byte, up) in row.iter_mut().zip(above) {
                *byte = byte.wrapping_add(*up);
            }
        }
        3 => {
            for i in 0..row.len() {
                let left = if i >= bpp { row[i - bpp] } else { 0 };
                row[i] = row[i].wrapping_add(floor_average(left, above[i]));
            }
        }
        4 => {
            for i in 0..row.len() {
                let (left, upper_left) = if i >= bpp {
                    (row[i - bpp], above[i - bpp])
                } else {
                    (0, 0)
                };
                row[i] = row[i].wrapping_add(paeth(left, above[i], upper_left));
            }
        }
        _ => return false,
    }
    true
}

/// `⌊(a + b) / 2⌋` sin desbordar.
fn floor_average(a: u8, b: u8) -> u8 {
    (a >> 1) + (b >> 1) + (a & b & 1)
}

/// Predictor de Paeth (RFC 2083 §6.6).
fn paeth(left: u8, above: u8, upper_left: u8) -> u8 {
    let (a, b, c) = (i16::from(left), i16::from(above), i16::from(upper_left));
    let p = a + b - c;
    let (pa, pb, pc) = ((p - a).abs(), (p - b).abs(), (p - c).abs());
    if pa <= pb && pa <= pc {
        left
    } else if pb <= pc {
        above
    } else {
        upper_left
    }
}

/// Predictor TIFF con muestras de 1, 2 o 4 bits empaquetadas desde el bit
/// más significativo. Los bits de relleno al final de la fila no se tocan.
fn tiff_sub_byte_row(row: &mut [u8], colors: usize, columns: usize, bits: u8) {
    let width = usize::from(bits);
    let mask = (1u8 << bits) - 1;
    let samples = (colors * columns).min(row.len() * 8 / width);
    let mut left = [0u8; 32];

    for sample in 0..samples {
        let bit = sample * width;
        let byte = bit / 8;
        let shift = 8 - width - bit % 8;
        let value = (row[byte] >> shift) & mask;
        let color = sample % colors;
        let decoded = value.wrapping_add(left[color]) & mask;
        row[byte] = (row[byte] & !(mask << shift)) | (decoded << shift);
        left[color] = decoded;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::object::Name;
    use proptest::prelude::*;

    fn params(entries: &[(&str, i64)]) -> Dictionary {
        entries
            .iter()
            .map(|(k, v)| (Name::from(*k), Object::Integer(*v)))
            .collect()
    }

    fn predictor(entries: &[(&str, i64)]) -> Predictor {
        Predictor::from_params(Filter::Flate, Some(&params(entries)))
            .unwrap()
            .unwrap()
    }

    #[test]
    fn no_params_or_predictor_one_means_no_predictor() {
        assert_eq!(Predictor::from_params(Filter::Flate, None), Ok(None));
        let one = params(&[("Predictor", 1), ("Columns", 5)]);
        assert_eq!(Predictor::from_params(Filter::Flate, Some(&one)), Ok(None));
        let unknown = params(&[("Predictor", 7)]);
        assert_eq!(
            Predictor::from_params(Filter::Flate, Some(&unknown)),
            Ok(None)
        );
    }

    #[test]
    fn rejects_invalid_parameters() {
        for bad in [
            params(&[("Predictor", 12), ("Colors", 0)]),
            params(&[("Predictor", 12), ("Colors", 33)]),
            params(&[("Predictor", 12), ("BitsPerComponent", 3)]),
            params(&[("Predictor", 12), ("Columns", 0)]),
            params(&[("Predictor", 12), ("Columns", i64::MAX)]),
        ] {
            assert!(matches!(
                Predictor::from_params(Filter::Flate, Some(&bad)),
                Err(FilterError::InvalidParameters {
                    filter: Filter::Flate,
                    ..
                })
            ));
        }
        let mut real = Dictionary::default();
        real.insert(Name::from("Predictor"), Object::Real(12.0));
        assert!(Predictor::from_params(Filter::Lzw, Some(&real)).is_err());
    }

    #[test]
    fn row_geometry() {
        let p = predictor(&[("Predictor", 12), ("Colors", 3), ("Columns", 5)]);
        assert_eq!((p.row_len, p.bytes_per_pixel), (15, 3));
        let p = predictor(&[("Predictor", 12), ("BitsPerComponent", 1), ("Columns", 10)]);
        assert_eq!((p.row_len, p.bytes_per_pixel), (2, 1));
        let p = predictor(&[("Predictor", 2), ("Colors", 2), ("BitsPerComponent", 16)]);
        assert_eq!((p.row_len, p.bytes_per_pixel), (4, 4));
    }

    #[test]
    fn png_row_types() {
        // Columnas = 2 bytes, 1 byte por píxel.
        let p = Some(predictor(&[("Predictor", 15), ("Columns", 2)]));
        let data = vec![
            0, 10, 20, // None
            1, 5, 1, // Sub: 5, 6
            2, 1, 1, // Up: 6, 7
            3, 2, 2, // Average: 2 + 3 = 5, 2 + ⌊(5 + 7) / 2⌋ = 8
            4, 1, 1, // Paeth: 1 + 5 = 6, 1 + paeth(6, 8, 5) = 1 + 8 = 9
        ];
        assert_eq!(Predictor::apply(p, data), [10, 20, 5, 6, 6, 7, 5, 8, 6, 9]);
    }

    #[test]
    fn png_tolerates_partial_rows_and_unknown_types() {
        let p = Some(predictor(&[("Predictor", 12), ("Columns", 3)]));
        assert_eq!(Predictor::apply(p, vec![2, 1, 2, 3, 2, 1]), [1, 2, 3, 2]);
        assert_eq!(Predictor::apply(p, vec![9, 1, 2, 3]), [1, 2, 3]);
        assert_eq!(Predictor::apply(p, vec![]), Vec::<u8>::new());
    }

    #[test]
    fn png_with_huge_columns_does_not_allocate_a_full_row() {
        let p = Some(predictor(&[("Predictor", 12), ("Columns", 1 << 40)]));
        assert_eq!(Predictor::apply(p, vec![1, 1, 1, 1]), [1, 2, 3]);
    }

    #[test]
    fn tiff_8_and_16_bits() {
        let p = Some(predictor(&[
            ("Predictor", 2),
            ("Colors", 2),
            ("Columns", 3),
        ]));
        // Dos filas de 3 píxeles RG.
        let data = vec![1, 2, 1, 1, 1, 1, 9, 9, 255, 1, 0, 0];
        assert_eq!(
            Predictor::apply(p, data),
            [1, 2, 2, 3, 3, 4, 9, 9, 8, 10, 8, 10]
        );

        let p = Some(predictor(&[
            ("Predictor", 2),
            ("BitsPerComponent", 16),
            ("Columns", 2),
        ]));
        assert_eq!(
            Predictor::apply(p, vec![0x01, 0xFF, 0x00, 0x01]),
            [0x01, 0xFF, 0x02, 0x00]
        );
    }

    #[test]
    fn tiff_sub_byte_samples() {
        // 1 bit, 1 color, 8 columnas: cada bit es diferencia del anterior (XOR).
        let p = Some(predictor(&[
            ("Predictor", 2),
            ("BitsPerComponent", 1),
            ("Columns", 8),
        ]));
        assert_eq!(Predictor::apply(p, vec![0b1000_0000]), [0b1111_1111]);

        // 4 bits, 2 colores, 2 columnas: muestras 1,2 | 1,1 → 1,2,2,3.
        let p = Some(predictor(&[
            ("Predictor", 2),
            ("BitsPerComponent", 4),
            ("Colors", 2),
            ("Columns", 2),
        ]));
        assert_eq!(Predictor::apply(p, vec![0x12, 0x11]), [0x12, 0x23]);

        // 2 bits, 3 columnas: los 2 bits de relleno no cambian.
        let p = Some(predictor(&[
            ("Predictor", 2),
            ("BitsPerComponent", 2),
            ("Columns", 3),
        ]));
        assert_eq!(Predictor::apply(p, vec![0b01_01_01_11]), [0b01_10_11_11]);
    }

    #[test]
    fn paeth_matches_the_png_specification() {
        assert_eq!(paeth(6, 8, 5), 8);
        assert_eq!(paeth(10, 10, 10), 10);
        assert_eq!(paeth(0, 0, 255), 0);
        assert_eq!(paeth(255, 0, 0), 255);
    }

    /// Codificador PNG de referencia con el tipo de fila dado.
    fn png_encode(rows: &[Vec<u8>], row_type: u8, bpp: usize) -> Vec<u8> {
        let mut out = Vec::new();
        let mut previous = vec![0u8; rows.first().map_or(0, Vec::len)];
        for row in rows {
            out.push(row_type);
            for i in 0..row.len() {
                let a = if i >= bpp { row[i - bpp] } else { 0 };
                let b = previous[i];
                let c = if i >= bpp { previous[i - bpp] } else { 0 };
                let prediction = match row_type {
                    0 => 0,
                    1 => a,
                    2 => b,
                    3 => floor_average(a, b),
                    _ => paeth(a, b, c),
                };
                out.push(row[i].wrapping_sub(prediction));
            }
            previous.clone_from(row);
        }
        out
    }

    proptest! {
        #[test]
        fn png_round_trip(
            colors in 1i64..=4,
            columns in 1i64..=16,
            rows in 0usize..8,
            row_type in 0u8..=4,
            seed in proptest::collection::vec(any::<u8>(), 256),
        ) {
            let p = predictor(&[("Predictor", 10 + i64::from(row_type)), ("Colors", colors), ("Columns", columns)]);
            let image: Vec<Vec<u8>> = (0..rows)
                .map(|r| (0..p.row_len).map(|i| seed[(r * 31 + i) % seed.len()]).collect())
                .collect();
            let encoded = png_encode(&image, row_type, p.bytes_per_pixel);
            prop_assert_eq!(Predictor::apply(Some(p), encoded), image.concat());
        }

        #[test]
        fn never_panics(
            predictor_value in prop_oneof![Just(2i64), 10i64..=15],
            colors in 1i64..=32,
            bits in prop_oneof![Just(1i64), Just(2), Just(4), Just(8), Just(16)],
            columns in 1i64..=100,
            data in proptest::collection::vec(any::<u8>(), 0..512),
        ) {
            let p = predictor(&[
                ("Predictor", predictor_value),
                ("Colors", colors),
                ("BitsPerComponent", bits),
                ("Columns", columns),
            ]);
            let len = data.len();
            let out = Predictor::apply(Some(p), data);
            prop_assert!(out.len() <= len);
        }
    }
}
