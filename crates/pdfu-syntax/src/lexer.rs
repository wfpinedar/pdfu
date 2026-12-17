//! Análisis léxico (ISO 32000-2, §7.2 y §7.3).

use crate::error::{SyntaxError, SyntaxErrorKind};

/// Unidad léxica de PDF.
///
/// Strings y nombres se entregan ya decodificados (escapes y `#xx` resueltos).
/// El resto de palabras (`true`, `obj`, `R`, `endstream`…) se entregan como
/// [`Token::Keyword`] sin copiar.
#[derive(Debug, Clone, PartialEq)]
pub enum Token<'a> {
    /// Entero.
    Integer(i64),
    /// Real.
    Real(f64),
    /// String literal `(…)`, decodificada.
    String(Vec<u8>),
    /// String hexadecimal `<…>`, decodificada.
    HexString(Vec<u8>),
    /// Nombre `/…`, decodificado y sin la barra.
    Name(Vec<u8>),
    /// `[`
    ArrayStart,
    /// `]`
    ArrayEnd,
    /// `<<`
    DictStart,
    /// `>>`
    DictEnd,
    /// Cualquier otra secuencia de caracteres regulares, o `{` / `}`.
    Keyword(&'a [u8]),
}

/// Espacio en blanco PDF (§7.2.3, tabla 1).
pub(crate) fn is_whitespace(byte: u8) -> bool {
    matches!(byte, 0x00 | 0x09 | 0x0A | 0x0C | 0x0D | 0x20)
}

/// Delimitador PDF (§7.2.3, tabla 2).
pub(crate) fn is_delimiter(byte: u8) -> bool {
    matches!(
        byte,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

fn is_regular(byte: u8) -> bool {
    !is_whitespace(byte) && !is_delimiter(byte)
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Lexer sobre un búfer completo. Es barato de clonar, lo que permite mirar
/// por adelantado (necesario para distinguir `1 0 R` de dos enteros).
#[derive(Debug, Clone)]
pub struct Lexer<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Lexer<'a> {
    /// Lexer al principio del búfer.
    pub fn new(data: &'a [u8]) -> Self {
        Self::at(data, 0)
    }

    /// Lexer en una posición concreta. Los offsets que informa siguen siendo
    /// absolutos dentro de `data`.
    pub fn at(data: &'a [u8], pos: usize) -> Self {
        Self {
            data,
            pos: pos.min(data.len()),
        }
    }

    /// Posición actual.
    pub fn position(&self) -> usize {
        self.pos
    }

    pub(crate) fn data(&self) -> &'a [u8] {
        self.data
    }

    pub(crate) fn set_position(&mut self, pos: usize) {
        self.pos = pos.min(self.data.len());
    }

    /// Salta espacios en blanco y comentarios (`%` hasta fin de línea).
    pub fn skip_whitespace(&mut self) {
        loop {
            while self.data.get(self.pos).is_some_and(|&b| is_whitespace(b)) {
                self.pos += 1;
            }
            if self.data.get(self.pos) != Some(&b'%') {
                return;
            }
            while self
                .data
                .get(self.pos)
                .is_some_and(|&b| b != b'\r' && b != b'\n')
            {
                self.pos += 1;
            }
        }
    }

    /// Siguiente token con su offset de inicio, o `None` al final de la entrada.
    ///
    /// # Errors
    ///
    /// Strings sin cerrar, hexadecimales inválidos, números mal formados o
    /// bytes que no pueden iniciar un token. Tras un error la posición queda
    /// indefinida: el llamador debe recolocar el lexer si quiere seguir.
    pub fn next_token(&mut self) -> Result<Option<(usize, Token<'a>)>, SyntaxError> {
        self.skip_whitespace();
        let start = self.pos;
        let Some(&byte) = self.data.get(start) else {
            return Ok(None);
        };
        let next = self.data.get(start + 1).copied();

        let token = match byte {
            b'[' => self.single(Token::ArrayStart),
            b']' => self.single(Token::ArrayEnd),
            b'<' if next == Some(b'<') => {
                self.pos += 2;
                Token::DictStart
            }
            b'>' if next == Some(b'>') => {
                self.pos += 2;
                Token::DictEnd
            }
            b'<' => self.hex_string()?,
            b'(' => self.literal_string()?,
            b'/' => self.name(),
            b'{' | b'}' => {
                self.pos += 1;
                Token::Keyword(&self.data[start..=start])
            }
            b')' | b'>' => {
                return Err(SyntaxError::new(
                    SyntaxErrorKind::UnexpectedByte(byte),
                    start,
                ));
            }
            b'+' | b'-' | b'.' | b'0'..=b'9' => self.number()?,
            _ => Token::Keyword(self.regular_run()),
        };
        Ok(Some((start, token)))
    }

    /// Mira el siguiente token sin consumirlo.
    ///
    /// # Errors
    ///
    /// Los mismos que [`Lexer::next_token`].
    pub fn peek_token(&self) -> Result<Option<(usize, Token<'a>)>, SyntaxError> {
        self.clone().next_token()
    }

    fn single(&mut self, token: Token<'a>) -> Token<'a> {
        self.pos += 1;
        token
    }

    /// Salta la secuencia de caracteres regulares que empieza en `pos` (al
    /// menos un byte): recoloca el lexer tras un número mal formado.
    pub(crate) fn skip_run_at(&mut self, pos: usize) {
        self.set_position(pos);
        self.regular_run();
        if self.pos == pos {
            self.set_position(pos + 1);
        }
    }

    fn regular_run(&mut self) -> &'a [u8] {
        let start = self.pos;
        while self.data.get(self.pos).is_some_and(|&b| is_regular(b)) {
            self.pos += 1;
        }
        &self.data[start..self.pos]
    }

    /// Enteros `[+-]?\d+` y reales `[+-]?\d*\.\d*` (§7.3.3). Un entero que
    /// no cabe en `i64` se lee como real.
    ///
    /// Tolerancia: un número pegado a otros caracteres (`58endobj`, `0cm`,
    /// `297.6;`) termina donde acaban los dígitos; el resto queda para el
    /// siguiente token, como en pdf.js.
    fn number(&mut self) -> Result<Token<'a>, SyntaxError> {
        let start = self.pos;
        let mut run = self.regular_run();
        let numeric = run
            .iter()
            .enumerate()
            .position(|(i, &b)| {
                !(b.is_ascii_digit() || b == b'.' || (i == 0 && b"+-".contains(&b)))
            })
            .unwrap_or(run.len());
        if numeric > 0 && numeric < run.len() {
            run = &run[..numeric];
            self.pos = start + numeric;
        }
        let invalid = || SyntaxError::new(SyntaxErrorKind::InvalidNumber, start);

        let unsigned = run
            .strip_prefix(b"+")
            .or_else(|| run.strip_prefix(b"-"))
            .unwrap_or(run);
        let dot = unsigned.iter().position(|&b| b == b'.');
        let well_formed = unsigned.iter().all(|&b| b.is_ascii_digit() || b == b'.')
            && unsigned.iter().any(u8::is_ascii_digit)
            && dot.is_none_or(|d| !unsigned[d + 1..].contains(&b'.'));
        if !well_formed {
            return Err(invalid());
        }

        // Solo dígitos, signo y punto: siempre es UTF-8 válido.
        let text = std::str::from_utf8(run).map_err(|_| invalid())?;
        if dot.is_none()
            && let Ok(value) = text.parse::<i64>()
        {
            return Ok(Token::Integer(value));
        }
        // Más de ~308 dígitos desborda a infinito, que PDF no admite.
        text.parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())
            .map(Token::Real)
            .ok_or_else(invalid)
    }

    /// `/Nombre` con secuencias `#xx` (§7.3.5). Un `#` sin dos dígitos
    /// hexadecimales detrás se conserva tal cual (tolerancia).
    fn name(&mut self) -> Token<'a> {
        self.pos += 1; // '/'
        let raw = self.regular_run();
        let mut decoded = Vec::with_capacity(raw.len());
        let mut i = 0;
        while i < raw.len() {
            if raw[i] == b'#'
                && let (Some(high), Some(low)) = (
                    raw.get(i + 1).copied().and_then(hex_value),
                    raw.get(i + 2).copied().and_then(hex_value),
                )
            {
                decoded.push(high << 4 | low);
                i += 3;
                continue;
            }
            decoded.push(raw[i]);
            i += 1;
        }
        Token::Name(decoded)
    }

    /// `(…)` con paréntesis equilibrados, escapes y normalización de fin de
    /// línea (§7.3.4.2).
    fn literal_string(&mut self) -> Result<Token<'a>, SyntaxError> {
        let start = self.pos;
        let unterminated = || SyntaxError::new(SyntaxErrorKind::UnterminatedString, start);
        self.pos += 1; // '('
        let mut depth = 1usize;
        let mut out = Vec::new();

        loop {
            let byte = *self.data.get(self.pos).ok_or_else(unterminated)?;
            self.pos += 1;
            match byte {
                b'\\' => {
                    let escaped = *self.data.get(self.pos).ok_or_else(unterminated)?;
                    self.pos += 1;
                    match escaped {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'b' => out.push(0x08),
                        b'f' => out.push(0x0C),
                        b'0'..=b'7' => out.push(self.octal_escape(escaped)),
                        // Continuación de línea: barra + EOL no aporta nada.
                        b'\r' => {
                            if self.data.get(self.pos) == Some(&b'\n') {
                                self.pos += 1;
                            }
                        }
                        b'\n' => {}
                        // `\(`, `\)`, `\\` y cualquier otro: el carácter sin la barra.
                        other => out.push(other),
                    }
                }
                b'(' => {
                    depth += 1;
                    out.push(byte);
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(Token::String(out));
                    }
                    out.push(byte);
                }
                b'\r' => {
                    // CR y CRLF sin escapar equivalen a LF.
                    if self.data.get(self.pos) == Some(&b'\n') {
                        self.pos += 1;
                    }
                    out.push(b'\n');
                }
                _ => out.push(byte),
            }
        }
    }

    /// `\ddd`: hasta tres dígitos octales; el desbordamiento se ignora (§7.3.4.2).
    fn octal_escape(&mut self, first: u8) -> u8 {
        let mut value = u32::from(first - b'0');
        for _ in 0..2 {
            match self.data.get(self.pos) {
                Some(&digit @ b'0'..=b'7') => {
                    value = value * 8 + u32::from(digit - b'0');
                    self.pos += 1;
                }
                _ => break,
            }
        }
        value.to_le_bytes()[0]
    }

    /// `<…>`: dígitos hexadecimales con espacios intercalados; un número impar
    /// de dígitos se completa con `0` (§7.3.4.3). Los caracteres que no son
    /// dígitos se ignoran, como en pdf.js.
    fn hex_string(&mut self) -> Result<Token<'a>, SyntaxError> {
        let start = self.pos;
        self.pos += 1; // '<'
        let mut out = Vec::new();
        let mut pending: Option<u8> = None;

        loop {
            let Some(&byte) = self.data.get(self.pos) else {
                return Err(SyntaxError::new(SyntaxErrorKind::UnterminatedString, start));
            };
            self.pos += 1;
            if byte == b'>' {
                if let Some(high) = pending {
                    out.push(high << 4);
                }
                return Ok(Token::HexString(out));
            }
            let Some(value) = hex_value(byte) else {
                if !is_whitespace(byte) {
                    tracing::debug!(
                        offset = self.pos - 1,
                        "invalid character in hex string skipped"
                    );
                }
                continue;
            };
            match pending.take() {
                Some(high) => out.push(high << 4 | value),
                None => pending = Some(value),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(input: &[u8]) -> Vec<Token<'_>> {
        let mut lexer = Lexer::new(input);
        let mut out = Vec::new();
        while let Some((_, token)) = lexer.next_token().unwrap() {
            out.push(token);
        }
        out
    }

    fn single(input: &[u8]) -> Token<'_> {
        let mut all = tokens(input);
        assert_eq!(all.len(), 1, "input {input:?} gave {all:?}");
        all.remove(0)
    }

    fn error(input: &[u8]) -> SyntaxError {
        let mut lexer = Lexer::new(input);
        loop {
            match lexer.next_token() {
                Ok(Some(_)) => {}
                Ok(None) => panic!("expected an error for {input:?}"),
                Err(error) => return error,
            }
        }
    }

    #[test]
    fn integers_from_the_spec() {
        for (input, expected) in [
            (&b"123"[..], 123),
            (b"43445", 43445),
            (b"+17", 17),
            (b"-98", -98),
            (b"0", 0),
            (b"007", 7),
        ] {
            assert_eq!(single(input), Token::Integer(expected), "{input:?}");
        }
    }

    #[test]
    fn reals_from_the_spec() {
        for (input, expected) in [
            (&b"34.5"[..], 34.5),
            (b"-3.62", -3.62),
            (b"+123.6", 123.6),
            (b"4.", 4.0),
            (b"-.002", -0.002),
            (b"0.0", 0.0),
        ] {
            assert_eq!(single(input), Token::Real(expected), "{input:?}");
        }
    }

    #[test]
    fn integer_overflow_becomes_real() {
        assert_eq!(single(b"99999999999999999999"), Token::Real(1e20));
    }

    #[test]
    fn malformed_numbers_are_errors() {
        let too_big = "9".repeat(400);
        for input in [
            &b"-"[..],
            b"1.2.3",
            b"+-1",
            b"1.2.3abc",
            b"-abc",
            b".",
            too_big.as_bytes(),
        ] {
            assert_eq!(
                error(input).kind(),
                &SyntaxErrorKind::InvalidNumber,
                "{input:?}"
            );
        }
    }

    #[test]
    fn number_glued_to_symbols_ends_where_digits_end() {
        assert_eq!(
            tokens(b"297.6378; 85.0\xdf94"),
            [
                Token::Real(297.6378),
                Token::Keyword(b";"),
                Token::Real(85.0),
                Token::Keyword(b"\xdf94"),
            ]
        );
    }

    #[test]
    fn number_glued_to_letters_ends_where_letters_start() {
        let mut lexer = Lexer::new(b"58endobj 0.5cm");
        let mut tokens = Vec::new();
        while let Some((offset, token)) = lexer.next_token().unwrap() {
            tokens.push((offset, token));
        }
        assert_eq!(
            tokens,
            [
                (0, Token::Integer(58)),
                (2, Token::Keyword(b"endobj")),
                (9, Token::Real(0.5)),
                (12, Token::Keyword(b"cm")),
            ]
        );
    }

    #[test]
    fn names_from_the_spec() {
        for (input, expected) in [
            (&b"/Name1"[..], &b"Name1"[..]),
            (
                b"/A;Name_With-Various***Characters?",
                b"A;Name_With-Various***Characters?",
            ),
            (b"/1.2", b"1.2"),
            (b"/$$", b"$$"),
            (b"/@pattern", b"@pattern"),
            (b"/.notdef", b".notdef"),
            (b"/Lime#20Green", b"Lime Green"),
            (b"/paired#28#29parentheses", b"paired()parentheses"),
            (b"/The_Key_of_F#23_Minor", b"The_Key_of_F#_Minor"),
            (b"/A#42", b"AB"),
            (b"/", b""),
            (b"/bad#zz", b"bad#zz"),
        ] {
            assert_eq!(single(input), Token::Name(expected.to_vec()), "{input:?}");
        }
    }

    #[test]
    fn names_end_at_delimiters() {
        assert_eq!(
            tokens(b"/A/B[/C]"),
            [
                Token::Name(b"A".to_vec()),
                Token::Name(b"B".to_vec()),
                Token::ArrayStart,
                Token::Name(b"C".to_vec()),
                Token::ArrayEnd,
            ]
        );
    }

    #[test]
    fn literal_strings_from_the_spec() {
        for (input, expected) in [
            (&b"(This is a string)"[..], &b"This is a string"[..]),
            (
                b"(Strings may contain balanced parentheses ( ) and\nspecial characters (*!&}^% and so on).)",
                b"Strings may contain balanced parentheses ( ) and\nspecial characters (*!&}^% and so on).",
            ),
            (b"()", b""),
            (b"(These \\\ntwo strings \\\r\nare the same.)", b"These two strings are the same."),
            (b"(line\r\nbreak\rhere)", b"line\nbreak\nhere"),
            (b"(\\n\\r\\t\\b\\f\\(\\)\\\\)", b"\n\r\t\x08\x0C()\\"),
            (b"(\\0053)", b"\x053"),
            (b"(\\053)", b"+"),
            (b"(\\53)", b"+"),
            (b"(\\777)", b"\xFF"),
            (b"(\\q)", b"q"),
        ] {
            assert_eq!(single(input), Token::String(expected.to_vec()), "{input:?}");
        }
    }

    #[test]
    fn hex_strings_from_the_spec() {
        assert_eq!(
            single(b"<4E6F762073686D6F7A206B6120706F702E>"),
            Token::HexString(b"Nov shmoz ka pop.".to_vec())
        );
        assert_eq!(
            single(b"<901FA3>"),
            Token::HexString(vec![0x90, 0x1F, 0xA3])
        );
        assert_eq!(single(b"<901FA>"), Token::HexString(vec![0x90, 0x1F, 0xA0]));
        assert_eq!(single(b"< 4e 6F\n>"), Token::HexString(b"No".to_vec()));
        assert_eq!(single(b"<>"), Token::HexString(vec![]));
    }

    #[test]
    fn unterminated_strings_point_to_their_start() {
        let literal = error(b"  (abc");
        assert_eq!(literal.kind(), &SyntaxErrorKind::UnterminatedString);
        assert_eq!(literal.offset(), 2);

        assert_eq!(error(b"<4E6F").kind(), &SyntaxErrorKind::UnterminatedString);
        assert_eq!(error(b"(a\\").kind(), &SyntaxErrorKind::UnterminatedString);
    }

    #[test]
    fn invalid_hex_digits_are_ignored() {
        assert_eq!(single(b"<4E6G>"), Token::HexString(vec![0x4E, 0x60]));
        assert_eq!(single(b"<4?E>"), Token::HexString(vec![0x4E]));
    }

    #[test]
    fn stray_closing_delimiters_are_errors() {
        assert_eq!(error(b")").kind(), &SyntaxErrorKind::UnexpectedByte(b')'));
        assert_eq!(error(b"> ").kind(), &SyntaxErrorKind::UnexpectedByte(b'>'));
    }

    #[test]
    fn structure_tokens_and_keywords() {
        assert_eq!(
            tokens(b"<< /Type /Catalog /Pages 2 0 R >>"),
            [
                Token::DictStart,
                Token::Name(b"Type".to_vec()),
                Token::Name(b"Catalog".to_vec()),
                Token::Name(b"Pages".to_vec()),
                Token::Integer(2),
                Token::Integer(0),
                Token::Keyword(b"R"),
                Token::DictEnd,
            ]
        );
        assert_eq!(
            tokens(b"true false null obj endobj {}"),
            [
                Token::Keyword(b"true"),
                Token::Keyword(b"false"),
                Token::Keyword(b"null"),
                Token::Keyword(b"obj"),
                Token::Keyword(b"endobj"),
                Token::Keyword(b"{"),
                Token::Keyword(b"}"),
            ]
        );
    }

    #[test]
    fn comments_and_all_whitespace_kinds_are_skipped() {
        assert_eq!(
            tokens(b"% comment\r1\x00\t\x0C2 % trailing\n%\n3"),
            [Token::Integer(1), Token::Integer(2), Token::Integer(3)]
        );
        assert_eq!(tokens(b"   % only a comment"), []);
    }

    #[test]
    fn reports_token_offsets_and_supports_peeking() {
        let mut lexer = Lexer::new(b"  12 /A");

        assert_eq!(lexer.peek_token().unwrap(), Some((2, Token::Integer(12))));
        assert_eq!(lexer.next_token().unwrap(), Some((2, Token::Integer(12))));
        assert_eq!(
            lexer.next_token().unwrap(),
            Some((5, Token::Name(b"A".to_vec())))
        );
        assert_eq!(lexer.next_token().unwrap(), None);
    }
}
