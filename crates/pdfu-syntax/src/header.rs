//! Cabecera del archivo: `%PDF-<mayor>.<menor>` (ISO 32000-2, §7.5.2).

use std::fmt;

use crate::error::{SyntaxError, SyntaxErrorKind};

pub(crate) const MARKER: &[u8] = b"%PDF-";

/// Bytes iniciales donde se busca la cabecera.
///
/// La norma exige que esté en el byte 0, pero en la práctica hay archivos con
/// basura delante (cabeceras de correo, BOM, etc.) y los lectores habituales
/// buscan en el primer kilobyte. Hacemos lo mismo.
pub const HEADER_SEARCH_WINDOW: usize = 1024;

/// Versión de la especificación PDF declarada en la cabecera.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version {
    /// Versión mayor (1 o 2).
    pub major: u8,
    /// Versión menor (0–9).
    pub minor: u8,
}

impl Version {
    /// PDF 1.7 (ISO 32000-1:2008).
    pub const PDF_1_7: Self = Self::new(1, 7);
    /// PDF 2.0 (ISO 32000-2).
    pub const PDF_2_0: Self = Self::new(2, 0);

    /// Crea una versión.
    pub const fn new(major: u8, minor: u8) -> Self {
        Self { major, minor }
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

/// Resultado de leer la cabecera.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    /// Versión declarada.
    pub version: Version,
    /// Offset donde empieza `%PDF-`. Distinto de 0 en archivos con basura
    /// delante: en ellos los offsets de la xref suelen ser relativos a este punto.
    pub offset: usize,
}

/// Lee la cabecera `%PDF-x.y` de un archivo.
///
/// # Errors
///
/// - [`SyntaxErrorKind::MissingHeader`] si `%PDF-` no empieza dentro de los
///   primeros [`HEADER_SEARCH_WINDOW`] bytes.
/// - [`SyntaxErrorKind::MalformedVersion`] si no le sigue `dígito.dígito`.
/// - [`SyntaxErrorKind::UnsupportedVersion`] si la versión mayor no es 1 ni 2.
///
/// # Examples
///
/// ```
/// use pdfu_syntax::{parse_header, Version};
///
/// let header = parse_header(b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n").unwrap();
/// assert_eq!(header.version, Version::PDF_1_7);
/// assert_eq!(header.offset, 0);
/// ```
pub fn parse_header(input: &[u8]) -> Result<Header, SyntaxError> {
    let offset =
        find_marker(input).ok_or_else(|| SyntaxError::new(SyntaxErrorKind::MissingHeader, 0))?;
    let version_start = offset + MARKER.len();

    let (major, minor) = match input.get(version_start..) {
        Some(&[major @ b'0'..=b'9', b'.', minor @ b'0'..=b'9', ..]) => (major - b'0', minor - b'0'),
        _ => {
            return Err(SyntaxError::new(
                SyntaxErrorKind::MalformedVersion,
                version_start,
            ));
        }
    };

    if !(1..=2).contains(&major) {
        return Err(SyntaxError::new(
            SyntaxErrorKind::UnsupportedVersion { major, minor },
            version_start,
        ));
    }

    Ok(Header {
        version: Version::new(major, minor),
        offset,
    })
}

/// Posición de `%PDF-` si empieza dentro de la ventana de búsqueda.
fn find_marker(input: &[u8]) -> Option<usize> {
    input
        .windows(MARKER.len())
        .take(HEADER_SEARCH_WINDOW)
        .position(|window| window == MARKER)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(input: &[u8]) -> SyntaxErrorKind {
        parse_header(input).unwrap_err().kind().clone()
    }

    #[test]
    fn parses_common_versions() {
        for (input, expected) in [
            (&b"%PDF-1.0"[..], Version::new(1, 0)),
            (b"%PDF-1.4\r\n", Version::new(1, 4)),
            (b"%PDF-1.7\n%\xE2\xE3\xCF\xD3", Version::PDF_1_7),
            (b"%PDF-2.0\n", Version::PDF_2_0),
        ] {
            let header = parse_header(input).unwrap();
            assert_eq!(header.version, expected, "input: {input:?}");
            assert_eq!(header.offset, 0);
        }
    }

    #[test]
    fn tolerates_garbage_before_header() {
        let mut input = b"From: someone@example.com\r\n\r\n".to_vec();
        let garbage_len = input.len();
        input.extend_from_slice(b"%PDF-1.5\n");

        let header = parse_header(&input).unwrap();

        assert_eq!(header.offset, garbage_len);
        assert_eq!(header.version, Version::new(1, 5));
    }

    #[test]
    fn marker_must_start_inside_search_window() {
        let mut at_limit = vec![b' '; HEADER_SEARCH_WINDOW - 1];
        at_limit.extend_from_slice(b"%PDF-1.7");
        assert_eq!(
            parse_header(&at_limit).unwrap().offset,
            HEADER_SEARCH_WINDOW - 1
        );

        let mut past_limit = vec![b' '; HEADER_SEARCH_WINDOW];
        past_limit.extend_from_slice(b"%PDF-1.7");
        assert_eq!(kind(&past_limit), SyntaxErrorKind::MissingHeader);
    }

    #[test]
    fn rejects_missing_header() {
        assert_eq!(kind(b""), SyntaxErrorKind::MissingHeader);
        assert_eq!(kind(b"%PD"), SyntaxErrorKind::MissingHeader);
        assert_eq!(kind(b"%!PS-Adobe-3.0"), SyntaxErrorKind::MissingHeader);
    }

    #[test]
    fn rejects_malformed_version_with_offset() {
        let error = parse_header(b"%PDF-x.7").unwrap_err();
        assert_eq!(error.kind(), &SyntaxErrorKind::MalformedVersion);
        assert_eq!(error.offset(), 5);

        assert_eq!(kind(b"%PDF-"), SyntaxErrorKind::MalformedVersion);
        assert_eq!(kind(b"%PDF-1"), SyntaxErrorKind::MalformedVersion);
        assert_eq!(kind(b"%PDF-1,7"), SyntaxErrorKind::MalformedVersion);
    }

    #[test]
    fn rejects_unknown_major_versions() {
        assert_eq!(
            kind(b"%PDF-3.0"),
            SyntaxErrorKind::UnsupportedVersion { major: 3, minor: 0 }
        );
        assert_eq!(
            kind(b"%PDF-0.9"),
            SyntaxErrorKind::UnsupportedVersion { major: 0, minor: 9 }
        );
    }

    #[test]
    fn versions_are_ordered_and_displayed() {
        assert!(Version::new(1, 4) < Version::PDF_1_7);
        assert!(Version::PDF_1_7 < Version::PDF_2_0);
        assert_eq!(Version::PDF_2_0.to_string(), "2.0");
    }
}
