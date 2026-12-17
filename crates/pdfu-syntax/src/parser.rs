//! Parser de objetos (ISO 32000-2, §7.3) sobre el [`Lexer`].
//!
//! Dentro de arrays y diccionarios el parser es tolerante, como pdf.js y
//! poppler, porque los archivos reales traen basura que no debe impedir leer
//! el resto del objeto:
//!
//! - Se saltan los bytes que no pueden empezar un token (`)` o `>`
//!   sueltos), los números mal formados, las palabras clave que no son un
//!   valor (`/Arial,Unicode MS` deja un `MS` suelto; `26  R` sin generación,
//!   un `R`) y, en el lugar de una clave, cualquier objeto que no sea un
//!   nombre.
//! - Una clave sin valor válido se descarta.
//! - Un `>>` dentro de un array, o una palabra clave que solo aparece fuera
//!   de los objetos (`obj`, `endobj`, `stream`…), cierra los contenedores
//!   abiertos: les faltaba el `]` o el `>>`.
//!
//! El final de la entrada en mitad de un objeto sigue siendo un error: un
//! objeto truncado no se completa.

use crate::error::{SyntaxError, SyntaxErrorKind};
use crate::lexer::{Lexer, Token};
use crate::object::{Dictionary, Name, Object, ObjectId, PdfString, Stream};

/// Profundidad máxima de arrays y diccionarios anidados. Evita desbordar la
/// pila con archivos maliciosos (`[[[[…`).
pub const MAX_NESTING: usize = 256;

/// Palabras clave que nunca aparecen dentro de un objeto: si una aparece en
/// un array o un diccionario, es que no se cerró.
const STRUCTURAL_KEYWORDS: [&[u8]; 7] = [
    b"obj",
    b"endobj",
    b"stream",
    b"endstream",
    b"xref",
    b"trailer",
    b"startxref",
];

fn is_structural(token: &Token<'_>) -> bool {
    matches!(token, Token::Keyword(keyword) if STRUCTURAL_KEYWORDS.contains(keyword))
}

/// Palabras clave que son un valor (§7.3.2 y §7.3.9).
fn is_value_keyword(keyword: &[u8]) -> bool {
    matches!(keyword, b"true" | b"false" | b"null")
}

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
    /// Un `endobj` ausente se tolera (es un error frecuente en PDFs reales),
    /// y un objeto vacío (`1 0 obj endobj`) vale `null`.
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

        if let Ok(Some((_, Token::Keyword(b"endobj")))) = self.lexer.peek_token() {
            let _ = self.lexer.next_token();
            tracing::debug!(object = %id, "empty object, read as null");
            return Ok((id, Object::Null));
        }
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

    /// Siguiente token dentro de un array o un diccionario, saltando los
    /// bytes que no pueden empezar un token y los números mal formados.
    fn container_token(&mut self) -> Result<(usize, Token<'a>), SyntaxError> {
        loop {
            match self.lexer.next_token() {
                Ok(Some(found)) => return Ok(found),
                Ok(None) => {
                    let end = self.lexer.data().len();
                    return Err(SyntaxError::new(SyntaxErrorKind::UnexpectedEof, end));
                }
                Err(error) => match error.kind() {
                    SyntaxErrorKind::UnexpectedByte(_) => {
                        tracing::debug!(%error, "stray byte skipped");
                        self.lexer.set_position(error.offset() + 1);
                    }
                    SyntaxErrorKind::InvalidNumber => {
                        tracing::debug!(%error, "malformed number skipped");
                        self.lexer.skip_run_at(error.offset());
                    }
                    _ => return Err(error),
                },
            }
        }
    }

    fn array(&mut self, depth: usize) -> Result<Object, SyntaxError> {
        let mut items = Vec::new();
        loop {
            let (start, token) = self.container_token()?;
            match token {
                Token::ArrayEnd => break,
                // Le faltaba el `]`: el token queda para quien lo contiene.
                Token::DictEnd => {
                    tracing::debug!(offset = start, "array closed by `>>`");
                    self.lexer.set_position(start);
                    break;
                }
                ref token if is_structural(token) => {
                    tracing::debug!(offset = start, "unterminated array");
                    self.lexer.set_position(start);
                    break;
                }
                Token::Keyword(keyword) if !is_value_keyword(keyword) => {
                    tracing::debug!(offset = start, "stray keyword in array skipped");
                }
                token => items.push(self.object_from(start, token, depth + 1)?),
            }
        }
        Ok(Object::Array(items))
    }

    fn dictionary(&mut self, depth: usize) -> Result<Dictionary, SyntaxError> {
        let mut dict = Dictionary::new();
        loop {
            let (start, token) = self.container_token()?;
            match token {
                Token::DictEnd => return Ok(dict),
                Token::Name(key) => {
                    let (value_start, value) = self.container_token()?;
                    match value {
                        Token::DictEnd => {
                            tracing::debug!(offset = value_start, "key without value dropped");
                            return Ok(dict);
                        }
                        ref value if is_structural(value) => {
                            tracing::debug!(offset = value_start, "unterminated dictionary");
                            self.lexer.set_position(value_start);
                            return Ok(dict);
                        }
                        Token::Keyword(keyword) if !is_value_keyword(keyword) => {
                            tracing::debug!(offset = value_start, "invalid value, key dropped");
                        }
                        Token::ArrayEnd => {
                            tracing::debug!(offset = value_start, "invalid value, key dropped");
                        }
                        value => {
                            let value = self.object_from(value_start, value, depth + 1)?;
                            dict.insert(Name::new(key), value);
                        }
                    }
                }
                ref token if is_structural(token) => {
                    tracing::debug!(offset = start, "unterminated dictionary");
                    self.lexer.set_position(start);
                    return Ok(dict);
                }
                // Un objeto en el lugar de una clave: se lee entero (para no
                // confundir sus `>>` con los del diccionario) y se descarta.
                Token::ArrayStart | Token::DictStart => {
                    tracing::debug!(offset = start, "dictionary key is not a name, skipped");
                    let _ = self.object_from(start, token, depth + 1)?;
                }
                _ => {
                    tracing::debug!(offset = start, "dictionary key is not a name, skipped");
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
        // El `R` suelto se salta.
        assert_eq!(
            parse(b"[-1 0 R]"),
            Object::Array(vec![Object::Integer(-1), Object::Integer(0)])
        );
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

        let truncated = parse_error(b"<< /A 1 /B");
        assert_eq!(truncated.kind(), &SyntaxErrorKind::UnexpectedEof);
        assert_eq!(truncated.offset(), 10);

        assert_eq!(
            parse_error(b"]").kind(),
            &SyntaxErrorKind::UnexpectedToken { expected: "object" }
        );
        assert_eq!(parse_error(b"").kind(), &SyntaxErrorKind::UnexpectedEof);
    }

    fn dict(entries: &[(&str, Object)]) -> Object {
        let mut dict = Dictionary::new();
        for (key, value) in entries {
            dict.insert(Name::from(*key), value.clone());
        }
        Object::Dictionary(dict)
    }

    fn reference(number: u32) -> Object {
        Object::Reference(ObjectId::new(number, 0))
    }

    #[test]
    fn name_with_a_space_leaves_a_stray_keyword() {
        // issue11549 (pdf.js): `/Arial,Unicode MS`.
        assert_eq!(
            parse(b"<< /FontName /AASGAA+Arial,Unicode MS /ItalicAngle 0 >>"),
            dict(&[
                ("FontName", name("AASGAA+Arial,Unicode")),
                ("ItalicAngle", Object::Integer(0)),
            ])
        );
    }

    #[test]
    fn stray_closing_delimiters_are_skipped() {
        // issue22011 (pdf.js): `/Contents 82 0 R ) >>`.
        assert_eq!(
            parse(b"<< /Contents 82 0 R ) >>"),
            dict(&[("Contents", reference(82))])
        );
        assert_eq!(
            parse(b"[1 > 2 ) ]"),
            Object::Array(vec![Object::Integer(1), Object::Integer(2)])
        );
        // Fuera de un contenedor siguen siendo un error.
        assert_eq!(
            parse_error(b")").kind(),
            &SyntaxErrorKind::UnexpectedByte(b')')
        );
    }

    #[test]
    fn reference_without_generation() {
        // poppler-742 (fuzzed): `/OpenAction [26  R /FitH null]`.
        assert_eq!(
            parse(b"[26  R /FitH null]"),
            Object::Array(vec![Object::Integer(26), name("FitH"), Object::Null])
        );
    }

    #[test]
    fn garbage_from_a_fuzzer() {
        // poppler-937 (fuzzed): `]` sin abrir y números pegados a símbolos.
        assert_eq!(
            parse(b"<</Type /Pages\n/Kids \x003 0 R]\n/Count 1>>"),
            dict(&[
                ("Type", name("Pages")),
                ("Kids", reference(3)),
                ("Count", Object::Integer(1)),
            ])
        );
        assert_eq!(
            parse(b"[0.0000 85.0\xdf94 \xac.0000 1.2.3 7]"),
            Object::Array(vec![
                Object::Real(0.0),
                Object::Real(85.0),
                Object::Integer(7),
            ])
        );
    }

    #[test]
    fn invalid_keys_and_values_are_dropped() {
        assert_eq!(
            parse(b"<< 1 2 (s) [/X] << /Y 3 >> /A 1 >>"),
            dict(&[("A", Object::Integer(1))])
        );
        assert_eq!(
            parse(b"<< /A foo /B ] /C 2 /D >>"),
            dict(&[("C", Object::Integer(2))])
        );
    }

    #[test]
    fn missing_closing_delimiters() {
        // `]` ausente: el `>>` cierra el array y el diccionario.
        assert_eq!(
            parse(b"<< /MediaBox [0 0 612 792 >>"),
            dict(&[(
                "MediaBox",
                Object::Array(vec![
                    Object::Integer(0),
                    Object::Integer(0),
                    Object::Integer(612),
                    Object::Integer(792),
                ])
            )])
        );
        // `>>` ausente antes de `endobj` o del siguiente objeto (bug1020226).
        let mut parser = Parser::new(b"<< /Pages 2 0 R 2 0 obj << /Resources >> endobj");
        assert_eq!(
            parser.parse_object().unwrap(),
            dict(&[("Pages", reference(2))])
        );
        assert_eq!(
            parser.lexer.next_token().unwrap(),
            Some((20, Token::Keyword(b"obj")))
        );
        // `>>` ausente antes de `stream`: sigue siendo un stream.
        let object = parse(b"<< /Length 2 stream\nAB\nendstream");
        assert_eq!(
            object.as_stream().unwrap().dict.get(b"Length"),
            Some(&Object::Integer(2))
        );
    }

    #[test]
    fn empty_indirect_object_is_null() {
        // bug1782186 (pdf.js): `1 0 obj % comentario\r\nendobj`.
        let mut parser = Parser::new(b"1 0 obj % ---- Dummy ----\r\nendobj\r\n2 0 obj 5 endobj");
        assert_eq!(
            parser.parse_indirect_object().unwrap(),
            (ObjectId::new(1, 0), Object::Null)
        );
        assert_eq!(
            parser.parse_indirect_object().unwrap(),
            (ObjectId::new(2, 0), Object::Integer(5))
        );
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
