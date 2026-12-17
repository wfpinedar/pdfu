//! Filtros de streams (§7.4): convierten los datos codificados de un stream
//! en los datos que describe.
//!
//! - [`FilterStep::chain`] interpreta `/Filter` y `/DecodeParms`.
//! - [`decode`] aplica la cadena en orden, con un límite de tamaño de salida
//!   ([`DecodeLimits`]) contra bombas de descompresión.
//!
//! Los códecs de imagen (`DCTDecode`, `JPXDecode`, `JBIG2Decode`,
//! `CCITTFaxDecode`) y el filtro `Crypt` no identidad no se decodifican aquí:
//! la cadena se detiene en el primero y se devuelve en
//! [`Decoded::remaining`] para quien sepa tratarlo (el renderizador). El
//! `Crypt` inicial de un stream cifrado lo aplica antes
//! [`crate::File::decode_stream`].
//!
//! **Datos dañados.** Los PDFs reales traen streams truncados o con basura al
//! final. Igual que los visores habituales, se conserva lo decodificado hasta
//! el fallo (con un aviso de `tracing`). Solo es error si no se pudo
//! decodificar nada. Superar el límite de salida siempre es error: es una
//! protección, no un daño del archivo.

mod ascii85;
mod ascii_hex;
mod flate;
mod lzw;
mod predictor;
mod run_length;

use std::borrow::Cow;
use std::fmt;

use crate::object::{Dictionary, Name, Object};

use predictor::Predictor;

/// Límite por defecto del tamaño de los datos decodificados (512 MiB).
///
/// Cubre imágenes grandes sin comprimir y frena las bombas de descompresión.
pub const DEFAULT_MAX_DECODED_LEN: usize = 512 * 1024 * 1024;

/// Máximo de filtros encadenados en un stream. Los PDFs reales usan uno o dos.
pub const MAX_FILTER_CHAIN: usize = 32;

/// Límites al decodificar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecodeLimits {
    max_output: usize,
}

impl DecodeLimits {
    /// Límite con un tamaño máximo de salida en bytes, aplicado a cada filtro
    /// de la cadena.
    pub const fn new(max_output: usize) -> Self {
        Self { max_output }
    }

    /// Tamaño máximo de salida en bytes.
    pub const fn max_output(self) -> usize {
        self.max_output
    }
}

impl Default for DecodeLimits {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_DECODED_LEN)
    }
}

/// Filtros estándar (§7.4.1, tabla 6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Filter {
    /// `ASCIIHexDecode`.
    AsciiHex,
    /// `ASCII85Decode`.
    Ascii85,
    /// `LZWDecode`.
    Lzw,
    /// `FlateDecode` (zlib/deflate).
    Flate,
    /// `RunLengthDecode`.
    RunLength,
    /// `CCITTFaxDecode` (imágenes; no se decodifica aquí).
    CcittFax,
    /// `JBIG2Decode` (imágenes; no se decodifica aquí).
    Jbig2,
    /// `DCTDecode`, es decir, JPEG (imágenes; no se decodifica aquí).
    Dct,
    /// `JPXDecode`, es decir, JPEG 2000 (imágenes; no se decodifica aquí).
    Jpx,
    /// `Crypt` (§7.4.10). Solo se aplica el filtro identidad.
    Crypt,
}

impl Filter {
    /// Filtro a partir de su nombre, incluidas las abreviaturas de las
    /// imágenes en línea (§8.9.7, tabla 92): `Fl`, `AHx`, `LZW`…
    pub fn from_name(name: &[u8]) -> Option<Self> {
        Some(match name {
            b"ASCIIHexDecode" | b"AHx" => Self::AsciiHex,
            b"ASCII85Decode" | b"A85" => Self::Ascii85,
            b"LZWDecode" | b"LZW" => Self::Lzw,
            b"FlateDecode" | b"Fl" => Self::Flate,
            b"RunLengthDecode" | b"RL" => Self::RunLength,
            b"CCITTFaxDecode" | b"CCF" => Self::CcittFax,
            b"JBIG2Decode" => Self::Jbig2,
            b"DCTDecode" | b"DCT" => Self::Dct,
            b"JPXDecode" => Self::Jpx,
            b"Crypt" => Self::Crypt,
            _ => return None,
        })
    }

    /// Nombre completo del filtro, sin `/`.
    pub fn name(self) -> &'static str {
        match self {
            Self::AsciiHex => "ASCIIHexDecode",
            Self::Ascii85 => "ASCII85Decode",
            Self::Lzw => "LZWDecode",
            Self::Flate => "FlateDecode",
            Self::RunLength => "RunLengthDecode",
            Self::CcittFax => "CCITTFaxDecode",
            Self::Jbig2 => "JBIG2Decode",
            Self::Dct => "DCTDecode",
            Self::Jpx => "JPXDecode",
            Self::Crypt => "Crypt",
        }
    }

    /// Códec de imagen que esta capa no decodifica.
    pub fn is_image_codec(self) -> bool {
        matches!(self, Self::CcittFax | Self::Jbig2 | Self::Dct | Self::Jpx)
    }
}

impl fmt::Display for Filter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Un filtro de la cadena con sus parámetros (`/DecodeParms`).
#[derive(Debug, Clone, PartialEq)]
pub struct FilterStep {
    /// Filtro.
    pub filter: Filter,
    /// Parámetros, si los hay.
    pub params: Option<Dictionary>,
}

impl FilterStep {
    /// Filtro sin parámetros.
    pub fn new(filter: Filter) -> Self {
        Self {
            filter,
            params: None,
        }
    }

    /// Cadena de filtros a partir de los valores de `/Filter` y
    /// `/DecodeParms`, que deben venir ya resueltos (sin referencias).
    ///
    /// `/Filter` es un nombre o un array de nombres. `/DecodeParms` es un
    /// diccionario o un array alineado con los filtros (con `null` donde no
    /// hay parámetros). Si hay varios filtros y un solo diccionario, se usa
    /// para todos, como hacen los visores habituales.
    ///
    /// # Errors
    ///
    /// Filtro desconocido, entradas de tipo incorrecto o cadena más larga
    /// que [`MAX_FILTER_CHAIN`].
    ///
    /// # Examples
    ///
    /// ```
    /// use pdfu_syntax::{Filter, FilterStep, Name, Object};
    ///
    /// let filters = Object::Array(vec![
    ///     Object::Name(Name::from("ASCII85Decode")),
    ///     Object::Name(Name::from("FlateDecode")),
    /// ]);
    /// let chain = FilterStep::chain(Some(&filters), None).unwrap();
    /// assert_eq!(chain, [FilterStep::new(Filter::Ascii85), FilterStep::new(Filter::Flate)]);
    /// ```
    pub fn chain(
        filter: Option<&Object>,
        params: Option<&Object>,
    ) -> Result<Vec<Self>, FilterError> {
        let names: &[Object] = match filter {
            None | Some(Object::Null) => return Ok(Vec::new()),
            Some(single @ Object::Name(_)) => std::slice::from_ref(single),
            Some(Object::Array(names)) => names,
            Some(_) => return Err(FilterError::MalformedEntry),
        };
        if names.len() > MAX_FILTER_CHAIN {
            return Err(FilterError::ChainTooLong);
        }

        names
            .iter()
            .enumerate()
            .map(|(index, name)| {
                let name = name.as_name().ok_or(FilterError::MalformedEntry)?;
                let filter = Filter::from_name(name.as_bytes())
                    .ok_or_else(|| FilterError::UnknownFilter(name.clone()))?;
                let params = match params {
                    Some(Object::Array(all)) => all.get(index).and_then(Object::as_dict),
                    Some(other) => other.as_dict(),
                    None => None,
                };
                Ok(Self {
                    filter,
                    params: params.cloned(),
                })
            })
            .collect()
    }
}

/// Resultado de [`decode`].
#[derive(Debug, Clone, PartialEq)]
pub struct Decoded<'a> {
    /// Datos tras aplicar los filtros soportados. Prestados si no hubo que
    /// aplicar ninguno.
    pub data: Cow<'a, [u8]>,
    /// Filtros pendientes, empezando por el primero que no se decodifica en
    /// esta capa (códec de imagen o `Crypt`). Vacío si se aplicó toda la cadena.
    pub remaining: Vec<FilterStep>,
}

impl Decoded<'_> {
    /// Si se aplicó toda la cadena de filtros.
    pub fn is_complete(&self) -> bool {
        self.remaining.is_empty()
    }
}

/// Error al decodificar un stream.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum FilterError {
    /// Nombre de filtro que no está en la norma.
    #[error("unknown filter {0}")]
    UnknownFilter(Name),
    /// `/Filter` o `/DecodeParms` con un tipo incorrecto.
    #[error("malformed /Filter or /DecodeParms entry")]
    MalformedEntry,
    /// Más de [`MAX_FILTER_CHAIN`] filtros encadenados.
    #[error("filter chain longer than {MAX_FILTER_CHAIN} steps")]
    ChainTooLong,
    /// Parámetros fuera de rango (p. ej. `/BitsPerComponent 3`).
    #[error("invalid {filter} parameters: {reason}")]
    InvalidParameters {
        /// Filtro afectado.
        filter: Filter,
        /// Qué parámetro falla.
        reason: &'static str,
    },
    /// Datos dañados desde el principio: no se pudo decodificar nada.
    #[error("invalid {filter} data: {reason}")]
    InvalidData {
        /// Filtro afectado.
        filter: Filter,
        /// Qué se encontró.
        reason: &'static str,
    },
    /// La salida de un filtro supera [`DecodeLimits::max_output`].
    #[error("decoded data exceeds the limit of {limit} bytes")]
    LimitExceeded {
        /// Límite aplicado.
        limit: usize,
    },
}

/// Aplica la cadena de filtros a `data`.
///
/// Se detiene en el primer filtro que esta capa no decodifica (ver
/// [`Decoded::remaining`]).
///
/// # Errors
///
/// Parámetros inválidos, datos ilegibles desde el principio o salida mayor
/// que el límite.
///
/// # Examples
///
/// ```
/// use pdfu_syntax::{DecodeLimits, Filter, FilterStep, decode};
///
/// let decoded = decode(b"48 6F 6C 61>", &[FilterStep::new(Filter::AsciiHex)], DecodeLimits::default())?;
/// assert_eq!(&*decoded.data, b"Hola");
/// assert!(decoded.is_complete());
/// # Ok::<(), pdfu_syntax::FilterError>(())
/// ```
pub fn decode<'a>(
    data: &'a [u8],
    steps: &[FilterStep],
    limits: DecodeLimits,
) -> Result<Decoded<'a>, FilterError> {
    decode_cow(Cow::Borrowed(data), steps, limits)
}

/// Como [`decode`], con datos que pueden ser propios (p. ej. descifrados).
pub(crate) fn decode_cow<'a>(
    data: Cow<'a, [u8]>,
    steps: &[FilterStep],
    limits: DecodeLimits,
) -> Result<Decoded<'a>, FilterError> {
    let limit = limits.max_output();
    let mut current = data;

    for (index, step) in steps.iter().enumerate() {
        let params = step.params.as_ref();
        let next = match step.filter {
            Filter::AsciiHex => ascii_hex::decode(&current, limit)?,
            Filter::Ascii85 => ascii85::decode(&current, limit)?,
            Filter::RunLength => run_length::decode(&current, limit)?,
            Filter::Flate => {
                let predictor = Predictor::from_params(Filter::Flate, params)?;
                Predictor::apply(predictor, flate::decode(&current, limit)?)
            }
            Filter::Lzw => {
                let predictor = Predictor::from_params(Filter::Lzw, params)?;
                let early_change = lzw_early_change(params)?;
                Predictor::apply(predictor, lzw::decode(&current, early_change, limit)?)
            }
            Filter::Crypt if is_identity_crypt(params) => continue,
            Filter::Crypt | Filter::CcittFax | Filter::Jbig2 | Filter::Dct | Filter::Jpx => {
                return Ok(Decoded {
                    data: current,
                    remaining: steps[index..].to_vec(),
                });
            }
        };
        current = Cow::Owned(next);
    }

    Ok(Decoded {
        data: current,
        remaining: Vec::new(),
    })
}

/// `/EarlyChange` de LZW (§7.4.4.3, tabla 8): 1 por defecto.
fn lzw_early_change(params: Option<&Dictionary>) -> Result<bool, FilterError> {
    match params.and_then(|p| p.get(b"EarlyChange")) {
        None | Some(Object::Null) => Ok(true),
        Some(value) => value
            .as_integer()
            .map(|v| v != 0)
            .ok_or(FilterError::InvalidParameters {
                filter: Filter::Lzw,
                reason: "/EarlyChange must be an integer",
            }),
    }
}

/// `Crypt` sin `/Name` o con `/Name /Identity` no transforma los datos (§7.4.10).
fn is_identity_crypt(params: Option<&Dictionary>) -> bool {
    params
        .and_then(|p| p.get(b"Name"))
        .and_then(Object::as_name)
        .is_none_or(|name| name.as_bytes() == b"Identity")
}

/// Comprueba que añadir `additional` bytes a `output` no supera el límite.
fn ensure_room(output: &[u8], additional: usize, limit: usize) -> Result<(), FilterError> {
    match output.len().checked_add(additional) {
        Some(total) if total <= limit => Ok(()),
        _ => Err(FilterError::LimitExceeded { limit }),
    }
}

/// Política ante datos dañados: conserva lo decodificado, salvo que no haya nada.
fn salvage(filter: Filter, reason: &'static str, output: Vec<u8>) -> Result<Vec<u8>, FilterError> {
    if output.is_empty() {
        Err(FilterError::InvalidData { filter, reason })
    } else {
        tracing::warn!(
            %filter,
            reason,
            decoded = output.len(),
            "damaged stream data, keeping what was decoded"
        );
        Ok(output)
    }
}

/// Espacio en blanco de PDF (§7.2.3, tabla 1).
fn is_whitespace(byte: u8) -> bool {
    matches!(byte, b'\0' | b'\t' | b'\n' | b'\x0C' | b'\r' | b' ')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(s: &str) -> Object {
        Object::Name(Name::from(s))
    }

    fn dict(entries: &[(&str, Object)]) -> Dictionary {
        entries
            .iter()
            .map(|(k, v)| (Name::from(*k), v.clone()))
            .collect()
    }

    #[test]
    fn filter_names_and_abbreviations() {
        assert_eq!(Filter::from_name(b"FlateDecode"), Some(Filter::Flate));
        assert_eq!(Filter::from_name(b"Fl"), Some(Filter::Flate));
        assert_eq!(Filter::from_name(b"AHx"), Some(Filter::AsciiHex));
        assert_eq!(Filter::from_name(b"DCT"), Some(Filter::Dct));
        assert_eq!(Filter::from_name(b"flatedecode"), None);
        for filter in [
            Filter::AsciiHex,
            Filter::Ascii85,
            Filter::Lzw,
            Filter::Flate,
            Filter::RunLength,
            Filter::CcittFax,
            Filter::Jbig2,
            Filter::Dct,
            Filter::Jpx,
            Filter::Crypt,
        ] {
            assert_eq!(Filter::from_name(filter.name().as_bytes()), Some(filter));
        }
        assert!(Filter::Jpx.is_image_codec());
        assert!(!Filter::Flate.is_image_codec());
    }

    #[test]
    fn chain_without_filter_is_empty() {
        assert_eq!(FilterStep::chain(None, None), Ok(vec![]));
        assert_eq!(FilterStep::chain(Some(&Object::Null), None), Ok(vec![]));
        assert_eq!(
            FilterStep::chain(Some(&Object::Array(vec![])), None),
            Ok(vec![])
        );
    }

    #[test]
    fn chain_with_single_name_and_dict() {
        let params = dict(&[("Predictor", Object::Integer(12))]);
        let chain = FilterStep::chain(
            Some(&name("FlateDecode")),
            Some(&Object::Dictionary(params.clone())),
        );
        assert_eq!(
            chain,
            Ok(vec![FilterStep {
                filter: Filter::Flate,
                params: Some(params)
            }])
        );
    }

    #[test]
    fn chain_aligns_params_array_with_nulls() {
        let params = dict(&[("Columns", Object::Integer(4))]);
        let filters = Object::Array(vec![name("ASCII85Decode"), name("FlateDecode")]);
        let decode_parms = Object::Array(vec![Object::Null, Object::Dictionary(params.clone())]);
        let chain = FilterStep::chain(Some(&filters), Some(&decode_parms)).unwrap();
        assert_eq!(chain[0], FilterStep::new(Filter::Ascii85));
        assert_eq!(chain[1].params, Some(params));
    }

    #[test]
    fn chain_shares_a_single_dict_and_tolerates_short_arrays() {
        let params = dict(&[("Columns", Object::Integer(4))]);
        let filters = Object::Array(vec![name("A85"), name("Fl")]);
        let shared =
            FilterStep::chain(Some(&filters), Some(&Object::Dictionary(params.clone()))).unwrap();
        assert!(shared.iter().all(|s| s.params.as_ref() == Some(&params)));

        let short = FilterStep::chain(Some(&filters), Some(&Object::Array(vec![]))).unwrap();
        assert!(short.iter().all(|s| s.params.is_none()));
    }

    #[test]
    fn chain_errors() {
        assert_eq!(
            FilterStep::chain(Some(&name("Foo")), None),
            Err(FilterError::UnknownFilter(Name::from("Foo")))
        );
        assert_eq!(
            FilterStep::chain(Some(&Object::Integer(1)), None),
            Err(FilterError::MalformedEntry)
        );
        assert_eq!(
            FilterStep::chain(Some(&Object::Array(vec![Object::Integer(1)])), None),
            Err(FilterError::MalformedEntry)
        );
        let long = Object::Array(vec![name("AHx"); MAX_FILTER_CHAIN + 1]);
        assert_eq!(
            FilterStep::chain(Some(&long), None),
            Err(FilterError::ChainTooLong)
        );
    }

    #[test]
    fn decode_without_filters_borrows() {
        let decoded = decode(b"abc", &[], DecodeLimits::default()).unwrap();
        assert!(matches!(decoded.data, Cow::Borrowed(b"abc")));
        assert!(decoded.is_complete());
    }

    #[test]
    fn decode_applies_chain_in_order() {
        // "Hola" en hex, y ese texto a su vez en hex.
        let steps = [
            FilterStep::new(Filter::AsciiHex),
            FilterStep::new(Filter::AsciiHex),
        ];
        let decoded = decode(b"3438364636433631>", &steps, DecodeLimits::default()).unwrap();
        assert_eq!(&*decoded.data, b"Hola");
    }

    #[test]
    fn decode_stops_at_image_codecs() {
        let steps = [
            FilterStep::new(Filter::AsciiHex),
            FilterStep::new(Filter::Dct),
        ];
        let decoded = decode(b"FFD8FFD9>", &steps, DecodeLimits::default()).unwrap();
        assert_eq!(&*decoded.data, [0xFF, 0xD8, 0xFF, 0xD9]);
        assert_eq!(decoded.remaining, [FilterStep::new(Filter::Dct)]);
        assert!(!decoded.is_complete());
    }

    #[test]
    fn identity_crypt_is_skipped_but_other_crypt_filters_stop() {
        let identity = FilterStep {
            filter: Filter::Crypt,
            params: Some(dict(&[("Name", name("Identity"))])),
        };
        let steps = [identity, FilterStep::new(Filter::AsciiHex)];
        let decoded = decode(b"41>", &steps, DecodeLimits::default()).unwrap();
        assert_eq!(&*decoded.data, b"A");

        let named = FilterStep {
            filter: Filter::Crypt,
            params: Some(dict(&[("Name", name("StdCF"))])),
        };
        let decoded = decode(
            b"41>",
            std::slice::from_ref(&named),
            DecodeLimits::default(),
        )
        .unwrap();
        assert_eq!(decoded.remaining, [named]);
    }

    #[test]
    fn decode_enforces_the_output_limit() {
        let steps = [FilterStep::new(Filter::AsciiHex)];
        assert_eq!(
            decode(b"414243>", &steps, DecodeLimits::new(2)),
            Err(FilterError::LimitExceeded { limit: 2 })
        );
    }

    #[test]
    fn lzw_early_change_parameter() {
        assert_eq!(lzw_early_change(None), Ok(true));
        let zero = dict(&[("EarlyChange", Object::Integer(0))]);
        assert_eq!(lzw_early_change(Some(&zero)), Ok(false));
        let bad = dict(&[("EarlyChange", name("Yes"))]);
        assert!(lzw_early_change(Some(&bad)).is_err());
    }

    #[test]
    fn errors_display_in_english() {
        assert_eq!(
            FilterError::UnknownFilter(Name::from("Foo")).to_string(),
            "unknown filter /Foo"
        );
        assert_eq!(
            FilterError::InvalidData {
                filter: Filter::Flate,
                reason: "bad"
            }
            .to_string(),
            "invalid FlateDecode data: bad"
        );
    }
}
