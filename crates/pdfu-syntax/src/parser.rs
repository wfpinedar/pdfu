//! Parser de objetos (ISO 32000-2, §7.3) sobre el [`Lexer`].

use crate::error::{SyntaxError, SyntaxErrorKind};
use crate::lexer::{Lexer, Token};
use crate::object::{Dictionary, Name, Object, ObjectId, PdfString, Stream};

/// Profundidad máxima de arrays y diccionarios anidados. Evita desbordar la
/// pila con archivos maliciosos (`[[[[…`).
pub const MAX_NESTING: usize = 256;

/// Función que resuelve un `/Length` indirecto (`/Length 8 0 R`) a su valor.
pub type LengthResolver<'r> = dyn FnMut(ObjectId) -> Option<usize> + 'r;

/// Función que devuelve la posición del primer `endstream` en o después de un
/// offset. `File` la responde con un índice, para que buscar `endstream` en
/// muchos streams con `/Length` incorrecto no tenga coste cuadrático.
pub(crate) type EndstreamFinder<'r> = dyn Fn(usize) -> Option<usize> + 'r;

/// Parser de objetos PDF.
///
/// ```
/// use pdfu_syntax::{Object, Parser};
///
/// let object = Parser::new(b"<< /Kids [3 0 R] /Count 1 >>").parse_object().unwrap();
/// let dict = object.as_dict().unwrap();
/// assert_eq!(dict.get(b"Count"), Some(&Object::Integer(1)));
/// ```
pub struct Parser<'a, 'r> {
    lexer: Lexer<'a>,
    resolve_length: Option<&'r mut LengthResolver<'r>>,
    find_endstream: Option<&'r EndstreamFinder<'r>>,
}

impl std::fmt::Debug for Parser<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Parser")
            .field("position", &self.lexer.position())
            .finish_non_exhaustive()
    }
}

impl<'a, 'r> Parser<'a, 'r> {
    /// Parser al principio del búfer.
    pub fn new(data: &'a [u8]) -> Self {
        Self::at(data, 0)
    }

    /// Parser en una posición concreta del búfer.
    pub fn at(data: &'a [u8], pos: usize) -> Self {
        Self {
            lexer: Lexer::at(data, pos),
            resolve_length: None,
            find_endstream: None,
        }
    }

    /// Permite resolver `/Length` indirectos al leer streams. Sin él, la
    /// longitud se deduce buscando `endstream`.
    #[must_use]
    pub fn with_length_resolver(mut self, resolver: &'r mut LengthResolver<'r>) -> Self {
        self.resolve_length = Some(resolver);
        self
    }

    /// Usa `finder` en lugar de una búsqueda lineal para localizar `endstream`.
    #[must_use]
    pub(crate) fn with_endstream_finder(mut self, finder: &'r EndstreamFinder<'r>) -> Self {
        self.find_endstream = Some(finder);
        self
    }

    /// Posición actual en el búfer.
    pub fn position(&self) -> usize {
        self.lexer.position()
    }

    /// Lee un objeto directo (o un stream, si el diccionario va seguido de `stream`).
    ///
    /// # Errors
    ///
    /// Cualquier [`SyntaxError`] léxico o estructural, con el offset donde ocurrió.
    pub fn parse_object(&mut self) -> Result<Object, SyntaxError> {
        let (start, token) = self.expect_token()?;
        self.object_from(start, token, 0)
    }

    /// Lee un objeto indirecto `n g obj … endobj`.
    ///
    /// Un `endobj` ausente se tolera (es un error frecuente en PDFs reales).
    ///
    /// # Errors
    ///
    /// Si no hay una cabecera `n g obj` válida o el objeto está mal formado.
    pub fn parse_indirect_object(&mut self) -> Result<(ObjectId, Object), SyntaxError> {
        self.lexer.skip_whitespace();
        let start = self.lexer.position();
        let id = self.indirect_header().ok_or_else(|| {
            SyntaxError::new(
                SyntaxErrorKind::UnexpectedToken {
                    expected: "indirect object header `n g obj`",
                },
                start,
            )
        })?;

        let object = self.parse_object()?;

        if let Ok(Some((_, Token::Keyword(b"endobj")))) = self.lexer.peek_token() {
            let _ = self.lexer.next_token();
        } else {
            tracing::debug!(object = %id, "missing endobj");
        }
        Ok((id, object))
    }

    fn indirect_header(&mut self) -> Option<ObjectId> {
        let Ok(Some((_, Token::Integer(number)))) = self.lexer.next_token() else {
            return None;
        };
        let Ok(Some((_, Token::Integer(generation)))) = self.lexer.next_token() else {
            return None;
        };
        let Ok(Some((_, Token::Keyword(b"obj")))) = self.lexer.next_token() else {
            return None;
        };
        object_id(number, generation)
    }

    fn expect_token(&mut self) -> Result<(usize, Token<'a>), SyntaxError> {
        let end = self.lexer.data().len();
        self.lexer
            .next_token()?
            .ok_or_else(|| SyntaxError::new(SyntaxErrorKind::UnexpectedEof, end))
    }

    fn object_from(
        &mut self,
        start: usize,
        token: Token<'a>,
        depth: usize,
    ) -> Result<Object, SyntaxError> {
        if depth > MAX_NESTING {
            return Err(SyntaxError::new(SyntaxErrorKind::NestingTooDeep, start));
        }
        Ok(match token {
            Token::Integer(value) => self.integer_or_reference(value),
            Token::Real(value) => Object::Real(value),
            Token::String(bytes) => Object::String(PdfString::literal(bytes)),
            Token::HexString(bytes) => Object::String(PdfString::hex(bytes)),
            Token::Name(bytes) => Object::Name(Name::new(bytes)),
            Token::ArrayStart => self.array(depth)?,
            Token::DictStart => {
                let dict = self.dictionary(depth)?;
                self.stream_or_dictionary(dict)?
            }
            Token::Keyword(b"true") => Object::Boolean(true),
            Token::Keyword(b"false") => Object::Boolean(false),
            Token::Keyword(b"null") => Object::Null,
            Token::Keyword(_) | Token::ArrayEnd | Token::DictEnd => {
                return Err(SyntaxError::new(
                    SyntaxErrorKind::UnexpectedToken { expected: "object" },
                    start,
                ));
            }
        })
    }

    /// `n g R` es una referencia; si no, `n` es un entero suelto.
    fn integer_or_reference(&mut self, number: i64) -> Object {
        let mut ahead = self.lexer.clone();
        if let (Ok(Some((_, Token::Integer(generation)))), Ok(Some((_, Token::Keyword(b"R"))))) =
            (ahead.next_token(), ahead.next_token())
            && let Some(id) = object_id(number, generation)
        {
            self.lexer = ahead;
            return Object::Reference(id);
        }
        Object::Integer(number)
    }

    fn array(&mut self, depth: usize) -> Result<Object, SyntaxError> {
        let mut items = Vec::new();
        loop {
            let (start, token) = self.expect_token()?;
            if token == Token::ArrayEnd {
                return Ok(Object::Array(items));
            }
            items.push(self.object_from(start, token, depth + 1)?);
        }
    }

    fn dictionary(&mut self, depth: usize) -> Result<Dictionary, SyntaxError> {
        let mut dict = Dictionary::new();
        loop {
            let (start, token) = self.expect_token()?;
            match token {
                Token::DictEnd => return Ok(dict),
                Token::Name(key) => {
                    let (value_start, value_token) = self.expect_token()?;
                    let value = self.object_from(value_start, value_token, depth + 1)?;
                    dict.insert(Name::new(key), value);
                }
                _ => {
                    return Err(SyntaxError::new(
                        SyntaxErrorKind::UnexpectedToken {
                            expected: "name or `>>`",
                        },
                        start,
                    ));
                }
            }
        }
    }

    fn stream_or_dictionary(&mut self, dict: Dictionary) -> Result<Object, SyntaxError> {
        let Ok(Some((_, Token::Keyword(b"stream")))) = self.lexer.peek_token() else {
            return Ok(Object::Dictionary(dict));
        };
        let _ = self.lexer.next_token();
        let data = self.lexer.data();

        // Tras `stream` va CRLF o LF (§7.3.8.1); se tolera un CR solo.
        let mut start = self.lexer.position();
        if data[start..].starts_with(b"\r\n") {
            start += 2;
        } else if matches!(data.get(start), Some(b'\n' | b'\r')) {
            start += 1;
        }

        let declared = match dict.get(b"Length") {
            Some(Object::Integer(length)) => usize::try_from(*length).ok(),
            Some(Object::Reference(id)) => self.resolve_length.as_mut().and_then(|f| f(*id)),
            _ => None,
        };

        let checked = declared
            .and_then(|length| start.checked_add(length))
            .filter(|&end| end <= data.len())
            .and_then(|end| endstream_after(data, end).map(|after| (end, after)));

        let (end, after) = if let Some(found) = checked {
            found
        } else {
            let found = match self.find_endstream {
                Some(find) => find(start),
                None => find_keyword(data, start, ENDSTREAM),
            };
            let (end, after) = endstream_bounds(data, start, found)?;
            tracing::debug!(
                offset = start,
                ?declared,
                actual = end - start,
                "stream /Length is missing or wrong; recovered by scanning for endstream"
            );
            (end, after)
        };

        self.lexer.set_position(after);
        Ok(Object::Stream(Stream::new(dict, start..end)))
    }
}

/// Si en `pos` (tras espacios) aparece `endstream`, devuelve la posición siguiente.
fn endstream_after(data: &[u8], pos: usize) -> Option<usize> {
    let mut lexer = Lexer::at(data, pos);
    match lexer.next_token() {
        Ok(Some((_, Token::Keyword(b"endstream")))) => Some(lexer.position()),
        _ => None,
    }
}

const ENDSTREAM: &[u8] = b"endstream";

/// Primera aparición de `keyword` en o después de `start`.
pub(crate) fn find_keyword(data: &[u8], start: usize, keyword: &[u8]) -> Option<usize> {
    data.get(start..)?
        .windows(keyword.len())
        .position(|window| window == keyword)
        .map(|relative| start + relative)
}

/// Todas las posiciones de `endstream` en `data`, en orden.
pub(crate) fn endstream_positions(data: &[u8]) -> Vec<usize> {
    data.windows(ENDSTREAM.len())
        .enumerate()
        .filter(|(_, window)| *window == ENDSTREAM)
        .map(|(pos, _)| pos)
        .collect()
}

/// Límites de los datos dado el `endstream` encontrado (si lo hay). El fin
/// de línea previo no forma parte de los datos.
fn endstream_bounds(
    data: &[u8],
    start: usize,
    found: Option<usize>,
) -> Result<(usize, usize), SyntaxError> {
    const KEYWORD: &[u8] = ENDSTREAM;
    let found = found
        .filter(|&found| found >= start)
        .ok_or_else(|| SyntaxError::new(SyntaxErrorKind::UnterminatedStream, start))?;

    let mut end = found;
    if end > start && data[end - 1] == b'\n' {
        end -= 1;
    }
    if end > start && data[end - 1] == b'\r' {
        end -= 1;
    }
    Ok((end, found + KEYWORD.len()))
}

fn object_id(number: i64, generation: i64) -> Option<ObjectId> {
    Some(ObjectId::new(
        u32::try_from(number).ok()?,
        u16::try_from(generation).ok()?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(input: &[u8]) -> Object {
        Parser::new(input).parse_object().unwrap()
    }

    fn parse_error(input: &[u8]) -> SyntaxError {
        Parser::new(input).parse_object().unwrap_err()
    }

    fn name(value: &str) -> Object {
        Object::Name(value.into())
    }

    #[test]
    fn simple_objects() {
        assert_eq!(parse(b"null"), Object::Null);
        assert_eq!(parse(b"true"), Object::Boolean(true));
        assert_eq!(parse(b"false"), Object::Boolean(false));
        assert_eq!(parse(b"-12"), Object::Integer(-12));
        assert_eq!(parse(b"3.5"), Object::Real(3.5));
        assert_eq!(parse(b"/Type"), name("Type"));
        assert_eq!(parse(b"(hi)"), Object::String(PdfString::literal("hi")));
        assert_eq!(parse(b"<6869>"), Object::String(PdfString::hex("hi")));
    }

    #[test]
    fn references_versus_integers() {
        assert_eq!(parse(b"12 0 R"), Object::Reference(ObjectId::new(12, 0)));
        assert_eq!(
            parse(b"[1 2 3 0 R 4]"),
            Object::Array(vec![
                Object::Integer(1),
                Object::Integer(2),
                Object::Reference(ObjectId::new(3, 0)),
                Object::Integer(4),
            ])
        );
        assert_eq!(
            parse(b"[1 2]"),
            Object::Array(vec![Object::Integer(1), Object::Integer(2)])
        );
    }

    #[test]
    fn negative_numbers_do_not_form_references() {
        let error = parse_error(b"[-1 0 R]");
        assert_eq!(
            error.kind(),
            &SyntaxErrorKind::UnexpectedToken { expected: "object" }
        );
        assert_eq!(error.offset(), 6, "points at the stray R");
    }

    #[test]
    fn nested_arrays_and_dictionaries() {
        let object = parse(b"<< /Type /Page /MediaBox [0 0 612.5 792] /Res << /F [/A] >> >>");
        let dict = object.as_dict().unwrap();
        assert_eq!(dict.get(b"Type"), Some(&name("Page")));
        assert_eq!(
            dict.get(b"MediaBox"),
            Some(&Object::Array(vec![
                Object::Integer(0),
                Object::Integer(0),
                Object::Real(612.5),
                Object::Integer(792),
            ]))
        );
        let res = dict.get(b"Res").and_then(Object::as_dict).unwrap();
        assert_eq!(res.get(b"F"), Some(&Object::Array(vec![name("A")])));
    }

    #[test]
    fn empty_containers() {
        assert_eq!(parse(b"[]"), Object::Array(vec![]));
        assert_eq!(parse(b"<<>>"), Object::Dictionary(Dictionary::new()));
    }

    #[test]
    fn structural_errors_report_offsets() {
        let unterminated = parse_error(b"[1 2");
        assert_eq!(unterminated.kind(), &SyntaxErrorKind::UnexpectedEof);
        assert_eq!(unterminated.offset(), 4);

        let bad_key = parse_error(b"<< 1 2 >>");
        assert_eq!(
            bad_key.kind(),
            &SyntaxErrorKind::UnexpectedToken {
                expected: "name or `>>`"
            }
        );
        assert_eq!(bad_key.offset(), 3);

        assert_eq!(
            parse_error(b"]").kind(),
            &SyntaxErrorKind::UnexpectedToken { expected: "object" }
        );
        assert_eq!(parse_error(b"").kind(), &SyntaxErrorKind::UnexpectedEof);
    }

    #[test]
    fn nesting_is_limited() {
        let ok = format!("{}{}", "[".repeat(MAX_NESTING), "]".repeat(MAX_NESTING));
        assert!(Parser::new(ok.as_bytes()).parse_object().is_ok());

        let deep = "[".repeat(100_000);
        assert_eq!(
            parse_error(deep.as_bytes()).kind(),
            &SyntaxErrorKind::NestingTooDeep
        );
    }

    #[test]
    fn indirect_object_with_and_without_endobj() {
        let mut parser = Parser::new(b"7 1 obj (x) endobj 8 0 obj 42");
        assert_eq!(
            parser.parse_indirect_object().unwrap(),
            (ObjectId::new(7, 1), Object::String(PdfString::literal("x")))
        );
        assert_eq!(
            parser.parse_indirect_object().unwrap(),
            (ObjectId::new(8, 0), Object::Integer(42))
        );
    }

    #[test]
    fn indirect_object_requires_header() {
        let error = Parser::new(b"  7 obj 1 endobj")
            .parse_indirect_object()
            .unwrap_err();
        assert!(matches!(
            error.kind(),
            SyntaxErrorKind::UnexpectedToken { .. }
        ));
        assert_eq!(error.offset(), 2);
    }

    #[test]
    fn stream_with_correct_length() {
        let input = b"<< /Length 5 >>\nstream\r\nHELLOendstream";
        let mut parser = Parser::new(input);
        let object = parser.parse_object().unwrap();
        let stream = object.as_stream().unwrap();
        assert_eq!(&input[stream.raw_range()], b"HELLO");
        assert_eq!(parser.position(), input.len());
    }

    #[test]
    fn stream_with_wrong_length_is_recovered() {
        for length in ["3", "500", "-1"] {
            let input = format!("<< /Length {length} >>stream\nHELLO WORLD\nendstream");
            let object = parse(input.as_bytes());
            let range = object.as_stream().unwrap().raw_range();
            assert_eq!(&input.as_bytes()[range], b"HELLO WORLD", "/Length {length}");
        }
    }

    #[test]
    fn stream_with_indirect_length_uses_resolver() {
        let input = b"<< /Length 9 0 R >>stream\nAB\nendstream";
        let mut asked = Vec::new();
        let mut resolver = |id: ObjectId| {
            asked.push(id);
            Some(2)
        };
        let object = Parser::new(input)
            .with_length_resolver(&mut resolver)
            .parse_object()
            .unwrap();

        assert_eq!(asked, [ObjectId::new(9, 0)]);
        assert_eq!(&input[object.as_stream().unwrap().raw_range()], b"AB");
    }

    #[test]
    fn stream_without_endstream_is_an_error() {
        let error = parse_error(b"<< /Length 2 >>stream\nAB");
        assert_eq!(error.kind(), &SyntaxErrorKind::UnterminatedStream);
    }
}
