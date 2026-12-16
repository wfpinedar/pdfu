//! Tabla de referencias cruzadas y trailer (ISO 32000-2, §7.5.4 y §7.5.5).

use std::collections::{BTreeMap, HashSet};

use crate::error::{SyntaxError, SyntaxErrorKind};
use crate::lexer::{Lexer, Token};
use crate::object::{Dictionary, Object};
use crate::parser::Parser;

/// Entrada de la tabla de referencias cruzadas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum XrefEntry {
    /// Objeto libre (borrado o nunca usado).
    Free,
    /// Objeto en uso en un offset del archivo.
    InUse {
        /// Offset de `n g obj`.
        offset: usize,
        /// Generación esperada.
        generation: u16,
    },
}

/// Tabla de referencias cruzadas ya fusionada (todas las secciones de la
/// cadena `/Prev`, con prioridad para las más recientes).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Xref {
    entries: BTreeMap<u32, XrefEntry>,
}

impl Xref {
    /// Entrada de un número de objeto.
    pub fn get(&self, number: u32) -> Option<XrefEntry> {
        self.entries.get(&number).copied()
    }

    /// Entradas ordenadas por número de objeto.
    pub fn iter(&self) -> impl Iterator<Item = (u32, XrefEntry)> + '_ {
        self.entries.iter().map(|(&number, &entry)| (number, entry))
    }

    /// Número de entradas.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// `true` si no hay entradas.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Claves del trailer que describen la cadena y no se heredan al fusionar.
const CHAIN_KEYS: [&[u8]; 2] = [b"Prev", b"XRefStm"];

/// Busca el último `startxref` y devuelve el offset que lo sigue.
pub(crate) fn find_startxref(data: &[u8]) -> Result<usize, SyntaxError> {
    const KEYWORD: &[u8] = b"startxref";
    let missing = || SyntaxError::new(SyntaxErrorKind::MissingStartXref, data.len());

    let keyword_at = data
        .windows(KEYWORD.len())
        .rposition(|window| window == KEYWORD)
        .ok_or_else(missing)?;

    let mut lexer = Lexer::at(data, keyword_at + KEYWORD.len());
    match lexer.next_token() {
        Ok(Some((_, Token::Integer(offset)))) => usize::try_from(offset)
            .ok()
            .filter(|&offset| offset < data.len())
            .ok_or_else(|| SyntaxError::new(SyntaxErrorKind::MissingStartXref, keyword_at)),
        _ => Err(SyntaxError::new(
            SyntaxErrorKind::MissingStartXref,
            keyword_at,
        )),
    }
}

/// Lee la cadena de secciones xref desde `start`, siguiendo `/Prev`.
///
/// `header_offset` es el desplazamiento de `%PDF-` en el archivo: si hay
/// basura delante, los offsets suelen ser relativos a la cabecera y se reintenta
/// sumándolo.
pub(crate) fn read_xref_chain(
    data: &[u8],
    start: usize,
    header_offset: usize,
) -> Result<(Xref, Dictionary), SyntaxError> {
    let mut xref = Xref::default();
    let mut trailer: Option<Dictionary> = None;
    let mut visited = HashSet::new();
    let mut next = Some(start);

    while let Some(offset) = next.take() {
        if !visited.insert(offset) {
            tracing::warn!(offset, "cycle in xref /Prev chain; stopping");
            break;
        }

        let section = match read_section_tolerant(data, offset, header_offset) {
            Ok(section) => section,
            // La sección más reciente es imprescindible; las antiguas, no.
            Err(error) if trailer.is_none() => return Err(error),
            Err(error) => {
                tracing::warn!(%error, "ignoring unreadable older xref section");
                break;
            }
        };

        for (number, entry) in section.entries {
            xref.entries.entry(number).or_insert(entry);
        }

        next = section
            .trailer
            .get(b"Prev")
            .and_then(Object::as_integer)
            .and_then(|prev| usize::try_from(prev).ok());

        match &mut trailer {
            None => trailer = Some(section.trailer),
            Some(newest) => {
                for (key, value) in section.trailer.iter() {
                    if !newest.contains_key(key.as_bytes()) && !CHAIN_KEYS.contains(&key.as_bytes())
                    {
                        newest.insert(key.clone(), value.clone());
                    }
                }
            }
        }
    }

    let trailer = trailer.ok_or_else(|| SyntaxError::new(SyntaxErrorKind::InvalidXref, start))?;
    Ok((xref, trailer))
}

#[derive(Debug)]
struct Section {
    entries: Vec<(u32, XrefEntry)>,
    trailer: Dictionary,
}

fn read_section_tolerant(
    data: &[u8],
    offset: usize,
    header_offset: usize,
) -> Result<Section, SyntaxError> {
    match read_section(data, offset) {
        Err(error) if header_offset > 0 => {
            read_section(data, offset + header_offset).map_err(|_| error)
        }
        result => result,
    }
}

fn read_section(data: &[u8], offset: usize) -> Result<Section, SyntaxError> {
    let mut lexer = Lexer::at(data, offset);
    let invalid = |at: usize| SyntaxError::new(SyntaxErrorKind::InvalidXref, at);

    match lexer.next_token()? {
        Some((_, Token::Keyword(b"xref"))) => {}
        // `n g obj` en el offset: es un xref stream (PDF 1.5+).
        Some((at, Token::Integer(_))) => {
            return Err(SyntaxError::new(SyntaxErrorKind::UnsupportedXrefStream, at));
        }
        Some((at, _)) => return Err(invalid(at)),
        None => return Err(invalid(offset)),
    }

    let mut entries = Vec::new();
    loop {
        let (at, token) = lexer.next_token()?.ok_or_else(|| invalid(data.len()))?;
        match token {
            Token::Integer(first) => {
                let Some((_, Token::Integer(count))) = lexer.next_token()? else {
                    return Err(invalid(at));
                };
                let first = u32::try_from(first).map_err(|_| invalid(at))?;
                let count = u32::try_from(count).map_err(|_| invalid(at))?;
                for index in 0..count {
                    let number = first.checked_add(index).ok_or_else(|| invalid(at))?;
                    entries.push((number, read_entry(&mut lexer)?));
                }
            }
            Token::Keyword(b"trailer") => {
                let mut parser = Parser::at(data, lexer.position());
                return match parser.parse_object()? {
                    Object::Dictionary(trailer) => Ok(Section { entries, trailer }),
                    _ => Err(SyntaxError::new(
                        SyntaxErrorKind::UnexpectedToken {
                            expected: "trailer dictionary",
                        },
                        lexer.position(),
                    )),
                };
            }
            _ => return Err(invalid(at)),
        }
    }
}

/// `oooooooooo ggggg n|f`. Se lee por tokens para tolerar espacios y finales
/// de línea no estándar.
fn read_entry(lexer: &mut Lexer<'_>) -> Result<XrefEntry, SyntaxError> {
    let start = lexer.position();
    let invalid = || SyntaxError::new(SyntaxErrorKind::InvalidXref, start);

    let (Some((_, Token::Integer(offset))), Some((_, Token::Integer(generation)))) =
        (lexer.next_token()?, lexer.next_token()?)
    else {
        return Err(invalid());
    };
    match lexer.next_token()? {
        Some((_, Token::Keyword(b"n"))) => Ok(XrefEntry::InUse {
            offset: usize::try_from(offset).map_err(|_| invalid())?,
            generation: u16::try_from(generation).map_err(|_| invalid())?,
        }),
        Some((_, Token::Keyword(b"f"))) => Ok(XrefEntry::Free),
        _ => Err(invalid()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_last_startxref() {
        let data = b"%PDF-1.4\nstartxref\n1\n%%EOF\nmore\nstartxref\n9\n%%EOF\n";
        assert_eq!(find_startxref(data).unwrap(), 9);
    }

    #[test]
    fn startxref_errors() {
        assert_eq!(
            find_startxref(b"%PDF-1.4 no trailer").unwrap_err().kind(),
            &SyntaxErrorKind::MissingStartXref
        );
        assert_eq!(
            find_startxref(b"startxref\nabc").unwrap_err().kind(),
            &SyntaxErrorKind::MissingStartXref
        );
        // El offset debe caer dentro del archivo.
        assert_eq!(
            find_startxref(b"startxref\n999999\n%%EOF")
                .unwrap_err()
                .kind(),
            &SyntaxErrorKind::MissingStartXref
        );
    }

    #[test]
    fn reads_section_with_several_subsections() {
        let data = b"xref\n0 2\n0000000000 65535 f\r\n0000000017 00000 n\r\n\
                     5 1\n0000000099 00002 n \ntrailer\n<< /Size 6 >>";

        let section = read_section(data, 0).unwrap();

        assert_eq!(
            section.entries,
            [
                (0, XrefEntry::Free),
                (
                    1,
                    XrefEntry::InUse {
                        offset: 17,
                        generation: 0
                    }
                ),
                (
                    5,
                    XrefEntry::InUse {
                        offset: 99,
                        generation: 2
                    }
                ),
            ]
        );
        assert_eq!(section.trailer.get(b"Size"), Some(&Object::Integer(6)));
    }

    #[test]
    fn section_errors() {
        let kind = |data: &[u8]| read_section(data, 0).unwrap_err().kind().clone();
        assert_eq!(
            kind(b"7 0 obj << /Type /XRef >>"),
            SyntaxErrorKind::UnsupportedXrefStream
        );
        assert_eq!(kind(b"nothing here"), SyntaxErrorKind::InvalidXref);
        assert_eq!(
            kind(b"xref\n0 1\n0000000000 65535 x\ntrailer<<>>"),
            SyntaxErrorKind::InvalidXref
        );
        assert_eq!(
            kind(b"xref\n0 2\n0000000000 65535 f\n"),
            SyntaxErrorKind::InvalidXref
        );
        assert!(matches!(
            kind(b"xref\n0 0\ntrailer [1]"),
            SyntaxErrorKind::UnexpectedToken { .. }
        ));
    }

    #[test]
    fn chain_prefers_newest_entries_and_merges_trailers() {
        // Sección antigua en 0; la nueva (en `newest`) apunta a ella con /Prev 0.
        let mut data =
            b"xref\n0 2\n0000000000 65535 f\n0000000010 00000 n\ntrailer\n<< /Size 2 /Root 1 0 R /Info 9 0 R >>\n"
                .to_vec();
        let newest = data.len();
        data.extend_from_slice(
            b"xref\n1 1\n0000000500 00000 n\ntrailer\n<< /Size 2 /Root 1 0 R /Prev 0 >>\n",
        );

        let (xref, trailer) = read_xref_chain(&data, newest, 0).unwrap();

        assert_eq!(
            xref.get(1),
            Some(XrefEntry::InUse {
                offset: 500,
                generation: 0
            })
        );
        assert_eq!(xref.get(0), Some(XrefEntry::Free));
        assert_eq!(xref.len(), 2);
        assert!(
            trailer.contains_key(b"Info"),
            "inherited from older trailer"
        );
        assert_eq!(trailer.get(b"Prev"), Some(&Object::Integer(0)));
    }

    #[test]
    fn chain_survives_prev_cycles_and_broken_older_sections() {
        let cyclic = b"xref\n0 0\ntrailer\n<< /Size 1 /Prev 0 >>";
        assert!(read_xref_chain(cyclic, 0, 0).is_ok());

        let broken_prev = b"xref\n0 0\ntrailer\n<< /Size 1 /Prev 3 >>";
        assert!(read_xref_chain(broken_prev, 0, 0).is_ok());
    }
}
