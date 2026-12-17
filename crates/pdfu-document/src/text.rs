//! Cadenas de texto PDF (§7.9.2.2): de bytes a texto Unicode.

/// Decodifica una cadena de texto PDF.
///
/// - `FE FF` al principio: UTF-16BE; `FF FE`: UTF-16LE (no es de la norma,
///   pero hay productores que lo escriben).
/// - `EF BB BF` al principio: UTF-8 (PDF 2.0).
/// - Si no: `PDFDocEncoding` (anexo D).
///
/// Las secuencias de escape de idioma de UTF-16 (`U+001B … U+001B`) se
/// eliminan, los caracteres inválidos se sustituyen por `U+FFFD` y se quitan
/// los `NUL` finales que dejan algunos productores.
///
/// ```
/// use pdfu_document::decode_text_string;
///
/// assert_eq!(decode_text_string(b"\xFE\xFF\x00T\x00\xED\x00t\x00u\x00l\x00o"), "Título");
/// assert_eq!(decode_text_string(b"Precio: \xA0100"), "Precio: €100");
/// ```
pub fn decode_text_string(bytes: &[u8]) -> String {
    let mut text = if let Some(rest) = bytes.strip_prefix(b"\xFE\xFF") {
        utf16(rest, u16::from_be_bytes)
    } else if let Some(rest) = bytes.strip_prefix(b"\xFF\xFE") {
        utf16(rest, u16::from_le_bytes)
    } else if let Some(rest) = bytes.strip_prefix(b"\xEF\xBB\xBF") {
        String::from_utf8_lossy(rest).into_owned()
    } else {
        bytes.iter().map(|&byte| pdf_doc_char(byte)).collect()
    };
    let trimmed = text.trim_end_matches('\0').len();
    text.truncate(trimmed);
    text
}

fn utf16(bytes: &[u8], unit: fn([u8; 2]) -> u16) -> String {
    let (pairs, rest) = bytes.as_chunks::<2>();
    let mut text = char::decode_utf16(pairs.iter().map(|&pair| unit(pair)))
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect::<String>();
    if !rest.is_empty() {
        text.push(char::REPLACEMENT_CHARACTER);
    }
    remove_language_escapes(&text)
}

/// Quita las marcas de idioma `ESC código ESC` (§7.9.2.2.1).
fn remove_language_escapes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_escape = false;
    for c in text.chars() {
        if c == '\u{1B}' {
            in_escape = !in_escape;
        } else if !in_escape {
            out.push(c);
        }
    }
    out
}

/// Carácter de `PDFDocEncoding` (anexo D, tabla D.2). Coincide con Latin-1
/// salvo en `0x18..=0x1F`, `0x7F..=0xA0` y `0xAD`; los códigos sin definir
/// dan `U+FFFD`.
fn pdf_doc_char(byte: u8) -> char {
    const LOW: [char; 8] = [
        '\u{02D8}', '\u{02C7}', '\u{02C6}', '\u{02D9}', '\u{02DD}', '\u{02DB}', '\u{02DA}',
        '\u{02DC}',
    ];
    const HIGH: [char; 34] = [
        '\u{FFFD}', // 0x7F
        '\u{2022}', '\u{2020}', '\u{2021}', '\u{2026}', '\u{2014}', '\u{2013}', '\u{0192}',
        '\u{2044}', '\u{2039}', '\u{203A}', '\u{2212}', '\u{2030}', '\u{201E}', '\u{201C}',
        '\u{201D}', '\u{2018}', '\u{2019}', '\u{201A}', '\u{2122}', '\u{FB01}', '\u{FB02}',
        '\u{0141}', '\u{0152}', '\u{0160}', '\u{0178}', '\u{017D}', '\u{0131}', '\u{0142}',
        '\u{0153}', '\u{0161}', '\u{017E}', '\u{FFFD}', // 0x80..=0x9F
        '\u{20AC}', // 0xA0
    ];
    match byte {
        0x18..=0x1F => LOW[usize::from(byte - 0x18)],
        0x7F..=0xA0 => HIGH[usize::from(byte - 0x7F)],
        0xAD => '\u{FFFD}',
        _ => char::from(byte),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn pdf_doc_encoding_differs_from_latin1_where_the_table_says() {
        assert_eq!(decode_text_string(b"abc \xE9\xF1"), "abc éñ");
        assert_eq!(
            decode_text_string(b"\x80\x84\x92\x9F\xA0\xAD"),
            "•—™\u{FFFD}€\u{FFFD}"
        );
        assert_eq!(decode_text_string(b"\x18\x1F"), "˘˜");
        assert_eq!(decode_text_string(b"\x95\x9E"), "Łž");
    }

    #[test]
    fn utf16_both_byte_orders() {
        assert_eq!(
            decode_text_string(b"\xFE\xFF\x00h\x00\xF1\xD8\x3D\xDE\x00"),
            "hñ😀"
        );
        assert_eq!(decode_text_string(b"\xFF\xFEh\x00\xF1\x00"), "hñ");
        // Unidad incompleta y sustituto suelto.
        assert_eq!(decode_text_string(b"\xFE\xFF\x00a\x00"), "a\u{FFFD}");
        assert_eq!(decode_text_string(b"\xFE\xFF\xD8\x00\x00a"), "\u{FFFD}a");
    }

    #[test]
    fn utf8_with_bom() {
        assert_eq!(decode_text_string("\u{FEFF}año".as_bytes()), "año");
    }

    #[test]
    fn language_escapes_and_trailing_nuls_are_removed() {
        // ESC "es" ESC "hola" (§7.9.2.2.1).
        let bytes = b"\xFE\xFF\x00\x1B\x00e\x00s\x00\x1B\x00h\x00o\x00l\x00a";
        assert_eq!(decode_text_string(bytes), "hola");
        assert_eq!(decode_text_string(b"titulo\0\0"), "titulo");
        assert_eq!(decode_text_string(b""), "");
    }

    proptest! {
        #[test]
        fn any_bytes_decode(bytes in proptest::collection::vec(any::<u8>(), 0..64)) {
            let _ = decode_text_string(&bytes);
        }

        #[test]
        fn ascii_round_trips(text in "[ -~]{0,40}") {
            prop_assert_eq!(decode_text_string(text.as_bytes()), text);
        }
    }
}
