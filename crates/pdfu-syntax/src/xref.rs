//! Tabla de referencias cruzadas y trailer (ISO 32000-2, §7.5.4, §7.5.5 y §7.5.8).
//!
//! Cada sección de la cadena `/Prev` puede ser una tabla clásica (`xref`) o un
//! xref stream (PDF 1.5+). Los archivos híbridos (§7.5.8.4) tienen además un
//! xref stream "oculto" en `/XRefStm` para los lectores modernos.

use std::collections::{BTreeMap, HashSet};

use crate::error::{SyntaxError, SyntaxErrorKind};
use crate::filter::{DecodeLimits, FilterStep, decode};
use crate::lexer::{Lexer, Token};
use crate::object::{Dictionary, Object, Stream};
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
    /// Objeto guardado dentro de un object stream (solo en xref streams). Su
    /// generación es siempre 0.
    Compressed {
        /// Número del object stream que lo contiene.
        stream: u32,
        /// Posición del objeto dentro del object stream.
        index: u32,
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

    /// Añade una entrada si el número no tenía ninguna.
    pub(crate) fn insert_if_absent(&mut self, number: u32, entry: XrefEntry) {
        self.entries.entry(number).or_insert(entry);
    }
}

/// Claves del trailer que describen la cadena y no se heredan al fusionar.
pub(crate) const CHAIN_KEYS: [&[u8]; 2] = [b"Prev", b"XRefStm"];

/// Claves del diccionario de un xref stream que describen el stream y no
/// forman parte del trailer.
pub(crate) const STREAM_KEYS: [&[u8]; 10] = [
    b"Type",
    b"Length",
    b"Filter",
    b"DecodeParms",
    b"F",
    b"FFilter",
    b"FDecodeParms",
    b"DL",
    b"W",
    b"Index",
];

/// Ancho máximo de un campo de un xref stream, en bytes.
const MAX_FIELD_WIDTH: usize = 8;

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

        // Las secciones ya leídas son más recientes: sus entradas mandan.
        // En un híbrido, el `/XRefStm` cuenta como parte de esta sección y
        // completa lo que la tabla clásica omite o marca como libre.
        let hidden = section
            .trailer
            .get(b"XRefStm")
            .filter(|_| section.classic)
            .and_then(Object::as_integer)
            .and_then(|stm| usize::try_from(stm).ok())
            .and_then(
                |stm| match read_section_tolerant(data, stm, header_offset) {
                    Ok(hidden) if !hidden.classic => Some(hidden.entries),
                    Ok(_) => {
                        tracing::warn!(offset = stm, "/XRefStm does not point to a xref stream");
                        None
                    }
                    Err(error) => {
                        tracing::warn!(%error, "ignoring unreadable /XRefStm stream");
                        None
                    }
                },
            );
        let (free, used): (Vec<_>, Vec<_>) = section
            .entries
            .into_iter()
            .partition(|(_, entry)| *entry == XrefEntry::Free);
        for (number, entry) in used
            .into_iter()
            .chain(hidden.into_iter().flatten())
            .chain(free)
        {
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
    /// Tabla clásica (`true`) o xref stream (`false`).
    classic: bool,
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
        Some((at, Token::Integer(_))) => return read_stream_section(data, at),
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
                    Object::Dictionary(trailer) => Ok(Section {
                        entries,
                        trailer,
                        classic: true,
                    }),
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

/// Sección en forma de xref stream (§7.5.8): un stream `/Type /XRef` cuyas
/// filas tienen tres campos binarios de anchos `/W`, para los números de
/// objeto que indica `/Index`. Su diccionario hace de trailer.
fn read_stream_section(data: &[u8], offset: usize) -> Result<Section, SyntaxError> {
    let invalid = || SyntaxError::new(SyntaxErrorKind::InvalidXref, offset);

    // Las entradas del diccionario deben ser directas (§7.5.8.2): sin
    // resolutor de `/Length` (si fuera indirecto, se busca `endstream`).
    let (_, object) = Parser::at(data, offset).parse_indirect_object()?;
    let Object::Stream(stream) = object else {
        return Err(invalid());
    };
    let dict = &stream.dict;
    match dict.get(b"Type").and_then(Object::as_name) {
        Some(name) if name.as_bytes() == b"XRef" => {}
        None => tracing::warn!(offset, "xref stream without /Type /XRef"),
        Some(_) => return Err(invalid()),
    }

    let widths = field_widths(dict).ok_or_else(invalid)?;
    let subsections = subsections(dict).ok_or_else(invalid)?;
    let rows = decode_rows(data, &stream, offset)?;

    let row_len: usize = widths.iter().sum();
    let mut rows = rows.chunks_exact(row_len);
    let mut entries = Vec::new();
    'outer: for (first, count) in subsections {
        for index in 0..count {
            let Some(row) = rows.next() else {
                tracing::warn!(offset, "xref stream has fewer rows than /Index declares");
                break 'outer;
            };
            let number = first.checked_add(index).ok_or_else(invalid)?;
            if let Some(entry) = parse_row(row, widths) {
                entries.push((number, entry));
            }
        }
    }

    let trailer = dict
        .iter()
        .filter(|(key, _)| !STREAM_KEYS.contains(&key.as_bytes()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    Ok(Section {
        entries,
        trailer,
        classic: false,
    })
}

/// `/W [w1 w2 w3]`: enteros de 0 a 8 con al menos un campo no vacío.
fn field_widths(dict: &Dictionary) -> Option<[usize; 3]> {
    let [w1, w2, w3] = dict.get(b"W")?.as_array()? else {
        return None;
    };
    let width = |w: &Object| {
        w.as_integer()
            .and_then(|w| usize::try_from(w).ok())
            .filter(|&w| w <= MAX_FIELD_WIDTH)
    };
    let widths = [width(w1)?, width(w2)?, width(w3)?];
    (widths.iter().sum::<usize>() > 0).then_some(widths)
}

/// `/Index [first count …]`; por defecto `[0 Size]`.
fn subsections(dict: &Dictionary) -> Option<Vec<(u32, u32)>> {
    let to_u32 = |object: &Object| object.as_integer().and_then(|v| u32::try_from(v).ok());
    match dict.get(b"Index") {
        None => Some(vec![(0, to_u32(dict.get(b"Size")?)?)]),
        Some(index) => {
            let (pairs, rest) = index.as_array()?.as_chunks::<2>();
            if !rest.is_empty() {
                return None;
            }
            pairs
                .iter()
                .map(|[first, count]| Some((to_u32(first)?, to_u32(count)?)))
                .collect()
        }
    }
}

/// Datos del xref stream tras aplicar sus filtros.
fn decode_rows(data: &[u8], stream: &Stream, offset: usize) -> Result<Vec<u8>, SyntaxError> {
    let raw = data
        .get(stream.raw_range())
        .ok_or_else(|| SyntaxError::new(SyntaxErrorKind::UnexpectedEof, offset))?;
    let filter_error = |error| SyntaxError::new(SyntaxErrorKind::Filter(error), offset);
    let steps = FilterStep::chain(stream.dict.get(b"Filter"), stream.dict.get(b"DecodeParms"))
        .map_err(filter_error)?;
    let decoded = decode(raw, &steps, DecodeLimits::default()).map_err(filter_error)?;
    if !decoded.is_complete() {
        return Err(SyntaxError::new(SyntaxErrorKind::InvalidXref, offset));
    }
    Ok(decoded.data.into_owned())
}

/// Fila de un xref stream (§7.5.8.3, tabla 18). Los tipos desconocidos y los
/// valores fuera de rango se ignoran: equivalen a una referencia a `null`.
fn parse_row(row: &[u8], [w1, w2, _]: [usize; 3]) -> Option<XrefEntry> {
    let (kind, rest) = row.split_at(w1);
    let (second, third) = rest.split_at(w2);
    // Un primer campo de ancho 0 significa tipo 1.
    let kind = if w1 == 0 { 1 } else { field(kind) };
    match kind {
        0 => Some(XrefEntry::Free),
        1 => Some(XrefEntry::InUse {
            offset: usize::try_from(field(second)).ok()?,
            generation: u16::try_from(field(third)).ok()?,
        }),
        2 => Some(XrefEntry::Compressed {
            stream: u32::try_from(field(second)).ok()?,
            index: u32::try_from(field(third)).ok()?,
        }),
        _ => None,
    }
}

/// Entero big-endian de hasta 8 bytes (un campo vacío vale 0).
fn field(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(0, |value, &byte| (value << 8) | u64::from(byte))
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
    use proptest::prelude::*;

    /// Xref stream sin filtros como objeto 7, con `rows` como datos.
    fn xref_stream(dict: &str, rows: &[u8]) -> Vec<u8> {
        let mut data = format!(
            "7 0 obj\n<< /Type /XRef /Length {} {dict} >>\nstream\n",
            rows.len()
        )
        .into_bytes();
        data.extend_from_slice(rows);
        data.extend_from_slice(b"\nendstream\nendobj\n");
        data
    }

    fn in_use(offset: usize, generation: u16) -> XrefEntry {
        XrefEntry::InUse { offset, generation }
    }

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
            kind(b"7 0 obj << /Type /XRef >> endobj"),
            SyntaxErrorKind::InvalidXref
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

    #[test]
    fn reads_xref_stream_rows_and_trailer() {
        let rows = [0, 0, 0, 255, 1, 0, 17, 0, 2, 0, 7, 3];
        let data = xref_stream("/W [1 2 1] /Size 3 /Root 1 0 R", &rows);

        let section = read_section(&data, 0).unwrap();

        assert!(!section.classic);
        assert_eq!(
            section.entries,
            [
                (0, XrefEntry::Free),
                (1, in_use(17, 0)),
                (
                    2,
                    XrefEntry::Compressed {
                        stream: 7,
                        index: 3
                    }
                ),
            ]
        );
        assert_eq!(section.trailer.get(b"Size"), Some(&Object::Integer(3)));
        assert!(section.trailer.contains_key(b"Root"));
        for key in [b"W".as_slice(), b"Type", b"Length"] {
            assert!(!section.trailer.contains_key(key), "{key:?}");
        }
    }

    #[test]
    fn xref_stream_index_and_default_type() {
        // Primer campo de ancho 0: todas las filas son de tipo 1.
        let rows = [0, 10, 0, 0, 20, 1, 0, 30, 0];
        let data = xref_stream("/W [0 2 1] /Index [4 1 9 2] /Size 11", &rows);

        let section = read_section(&data, 0).unwrap();

        assert_eq!(
            section.entries,
            [(4, in_use(10, 0)), (9, in_use(20, 1)), (10, in_use(30, 0))]
        );
    }

    #[test]
    fn xref_stream_tolerates_short_data_and_unknown_types() {
        // /Index promete 5 filas pero hay 2 (y media); la de tipo 9 se ignora.
        let rows = [1, 0, 5, 0, 9, 0, 0, 0, 1, 0];
        let data = xref_stream("/W [1 2 1] /Size 5", &rows);

        let section = read_section(&data, 0).unwrap();

        assert_eq!(section.entries, [(0, in_use(5, 0))]);
    }

    #[test]
    fn xref_stream_errors() {
        let kind = |dict: &str| {
            read_section(&xref_stream(dict, &[1, 0, 0, 0]), 0)
                .unwrap_err()
                .kind()
                .clone()
        };
        for dict in [
            "/W [1 2] /Size 1",
            "/W [1 9 1] /Size 1",
            "/W [0 0 0] /Size 1",
            "/W [1 -2 1] /Size 1",
            "/W [1 2 1]",
            "/W [1 2 1] /Index [0]",
            "/W [1 2 1] /Size 1 /Type /XObject",
        ] {
            assert_eq!(kind(dict), SyntaxErrorKind::InvalidXref, "{dict}");
        }
        assert!(matches!(
            kind("/W [1 2 1] /Size 1 /Filter /Desconocido"),
            SyntaxErrorKind::Filter(_)
        ));
        assert_eq!(
            kind("/W [1 2 1] /Size 1 /Filter /DCTDecode"),
            SyntaxErrorKind::InvalidXref
        );
    }

    #[test]
    fn hybrid_xref_stream_fills_free_and_missing_entries() {
        // Stream oculto en 0: objeto 1 en 999, objeto 2 en 30, objeto 3 comprimido.
        let mut data = xref_stream(
            "/W [1 2 1] /Index [1 3]",
            &[1, 3, 231, 0, 1, 0, 30, 0, 2, 0, 7, 0],
        );
        let classic = data.len();
        data.extend_from_slice(
            b"xref\n0 3\n0000000000 65535 f\n0000000010 00000 n\n0000000000 00000 f\n\
              trailer\n<< /Size 4 /XRefStm 0 >>\n",
        );

        let (xref, trailer) = read_xref_chain(&data, classic, 0).unwrap();

        assert_eq!(xref.get(0), Some(XrefEntry::Free));
        assert_eq!(
            xref.get(1),
            Some(in_use(10, 0)),
            "classic in-use entry wins"
        );
        assert_eq!(
            xref.get(2),
            Some(in_use(30, 0)),
            "stream fills a free entry"
        );
        assert_eq!(
            xref.get(3),
            Some(XrefEntry::Compressed {
                stream: 7,
                index: 0
            })
        );
        assert_eq!(trailer.get(b"Size"), Some(&Object::Integer(4)));
    }

    #[test]
    fn unreadable_hidden_stream_is_ignored() {
        let data = b"xref\n0 1\n0000000000 65535 f\ntrailer\n<< /Size 1 /XRefStm 9999 >>\n";
        let (xref, _) = read_xref_chain(data, 0, 0).unwrap();
        assert_eq!(xref.len(), 1);
    }

    #[test]
    fn chain_mixes_xref_streams_and_classic_tables() {
        // Tabla clásica antigua en 0; xref stream nuevo con /Prev 0.
        let mut data =
            b"xref\n0 2\n0000000000 65535 f\n0000000010 00000 n\ntrailer\n<< /Size 2 /Info 5 0 R >>\n"
                .to_vec();
        let newest = data.len();
        data.extend_from_slice(&xref_stream(
            "/W [1 2 1] /Index [1 1] /Size 2 /Prev 0",
            &[1, 1, 244, 0],
        ));

        let (xref, trailer) = read_xref_chain(&data, newest, 0).unwrap();

        assert_eq!(xref.get(1), Some(in_use(500, 0)));
        assert_eq!(xref.get(0), Some(XrefEntry::Free));
        assert!(trailer.contains_key(b"Info"));
    }

    proptest! {
        /// Cualquier conjunto de filas válidas se lee tal cual.
        #[test]
        fn xref_stream_round_trip(
            rows in proptest::collection::vec((0u8..3, any::<u32>(), any::<u16>()), 0..64),
            first in 0u32..1000,
        ) {
            let mut encoded = Vec::new();
            for (kind, second, third) in &rows {
                encoded.push(*kind);
                encoded.extend_from_slice(&second.to_be_bytes());
                encoded.extend_from_slice(&third.to_be_bytes());
            }
            let dict = format!("/W [1 4 2] /Index [{first} {}]", rows.len());
            let section = read_section(&xref_stream(&dict, &encoded), 0).unwrap();

            let expected: Vec<_> = rows
                .iter()
                .zip(first..)
                .map(|(&(kind, second, third), number)| {
                    let entry = match kind {
                        0 => XrefEntry::Free,
                        1 => in_use(usize::try_from(second).unwrap(), third),
                        _ => XrefEntry::Compressed { stream: second, index: u32::from(third) },
                    };
                    (number, entry)
                })
                .collect();
            prop_assert_eq!(section.entries, expected);
        }

        #[test]
        fn xref_stream_never_panics(
            widths in (0i64..10, 0i64..10, 0i64..10),
            index in proptest::collection::vec(0i64..100, 0..6),
            rows in proptest::collection::vec(any::<u8>(), 0..256),
        ) {
            let index: Vec<String> = index.iter().map(i64::to_string).collect();
            let dict = format!(
                "/W [{} {} {}] /Index [{}] /Size 50",
                widths.0, widths.1, widths.2, index.join(" ")
            );
            let _ = read_section(&xref_stream(&dict, &rows), 0);
        }
    }
}
