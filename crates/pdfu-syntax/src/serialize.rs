//! Escritura de objetos en sintaxis PDF.
//!
//! `Display` produce sintaxis PDF válida y **solo ASCII**: los bytes no
//! imprimibles se escapan (`\ddd` en strings, `#xx` en nombres). Así se cumple
//! `parse(objeto.to_string()) == objeto` para todo objeto sin streams; lo
//! verifica una prueba de propiedades.
//!
//! Los streams se muestran como resumen (`<< … >> stream[N bytes]`): sus datos
//! viven en el archivo y escribirlos es trabajo del escritor de M7.

use std::fmt::{self, Write as _};

use crate::lexer::is_delimiter;
use crate::object::{Dictionary, Name, Object, PdfString};

impl fmt::Display for Object {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Null => f.write_str("null"),
            Self::Boolean(value) => write!(f, "{value}"),
            Self::Integer(value) => write!(f, "{value}"),
            Self::Real(value) => write_real(f, *value),
            Self::String(string) => write!(f, "{string}"),
            Self::Name(name) => write!(f, "{name}"),
            Self::Array(items) => {
                f.write_char('[')?;
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        f.write_char(' ')?;
                    }
                    write!(f, "{item}")?;
                }
                f.write_char(']')
            }
            Self::Dictionary(dict) => write!(f, "{dict}"),
            Self::Stream(stream) => write!(f, "{} stream[{} bytes]", stream.dict, stream.raw_len()),
            Self::Reference(id) => write!(f, "{id} R"),
        }
    }
}

impl fmt::Display for Dictionary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<<")?;
        for (key, value) in self.iter() {
            write!(f, " {key} {value}")?;
        }
        f.write_str(" >>")
    }
}

impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_char('/')?;
        for &byte in self.as_bytes() {
            if byte == b'#' || !(0x21..=0x7E).contains(&byte) || is_delimiter(byte) {
                write!(f, "#{byte:02X}")?;
            } else {
                f.write_char(char::from(byte))?;
            }
        }
        Ok(())
    }
}

impl fmt::Display for PdfString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_hex() {
            f.write_char('<')?;
            for byte in self.as_bytes() {
                write!(f, "{byte:02X}")?;
            }
            return f.write_char('>');
        }
        f.write_char('(')?;
        for &byte in self.as_bytes() {
            match byte {
                b'(' | b')' | b'\\' => write!(f, "\\{}", char::from(byte))?,
                b'\n' => f.write_str("\\n")?,
                b'\r' => f.write_str("\\r")?,
                b'\t' => f.write_str("\\t")?,
                0x08 => f.write_str("\\b")?,
                0x0C => f.write_str("\\f")?,
                0x20..=0x7E => f.write_char(char::from(byte))?,
                _ => write!(f, "\\{byte:03o}")?,
            }
        }
        f.write_char(')')
    }
}

/// PDF no admite notación exponencial ni valores no finitos. `Display` de
/// `f64` nunca usa exponente; se fuerza el punto para que no se relea como entero.
fn write_real(f: &mut fmt::Formatter<'_>, value: f64) -> fmt::Result {
    if !value.is_finite() {
        return f.write_str("0.0");
    }
    let text = value.to_string();
    f.write_str(&text)?;
    if !text.contains('.') {
        f.write_str(".0")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::object::{Object, ObjectId, PdfString};

    #[test]
    fn writes_compact_pdf_syntax() {
        let object =
            crate::Parser::new(b"<< /Type /Page /Kids [3 0 R 4 0 R] /Rotate 90 /Ok true >>")
                .parse_object()
                .unwrap();
        assert_eq!(
            object.to_string(),
            "<< /Type /Page /Kids [3 0 R 4 0 R] /Rotate 90 /Ok true >>"
        );
    }

    #[test]
    fn escapes_names_and_strings() {
        assert_eq!(
            Object::Name("Lime Green".into()).to_string(),
            "/Lime#20Green"
        );
        assert_eq!(Object::Name("a#b(c)".into()).to_string(), "/a#23b#28c#29");
        assert_eq!(
            Object::String(PdfString::literal(b"a(b)\\\n\x01\xFF".to_vec())).to_string(),
            "(a\\(b\\)\\\\\\n\\001\\377)"
        );
        assert_eq!(
            Object::String(PdfString::hex(vec![0xAB, 0x01])).to_string(),
            "<AB01>"
        );
    }

    #[test]
    fn reals_always_have_a_decimal_point() {
        assert_eq!(Object::Real(5.0).to_string(), "5.0");
        assert_eq!(Object::Real(-0.25).to_string(), "-0.25");
        assert_eq!(Object::Real(f64::NAN).to_string(), "0.0");
        assert_eq!(Object::Reference(ObjectId::new(3, 1)).to_string(), "3 1 R");
    }
}
