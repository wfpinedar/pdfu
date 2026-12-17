//! Propiedades del lexer, el parser y `File` sobre entradas generadas al azar.

use pdfu_syntax::{
    DecodeLimits, Dictionary, File, Lexer, Name, Object, ObjectId, Parser, PdfString,
};
use proptest::collection::{btree_map, vec};
use proptest::prelude::*;

/// Objetos arbitrarios sin streams (sus datos viven fuera del objeto).
fn any_object() -> impl Strategy<Value = Object> {
    let leaf = prop_oneof![
        Just(Object::Null),
        any::<bool>().prop_map(Object::Boolean),
        any::<i64>().prop_map(Object::Integer),
        any::<f64>()
            .prop_filter("PDF solo admite reales finitos", |r| r.is_finite())
            .prop_map(Object::Real),
        vec(any::<u8>(), 0..32).prop_map(|b| Object::String(PdfString::literal(b))),
        vec(any::<u8>(), 0..32).prop_map(|b| Object::String(PdfString::hex(b))),
        vec(any::<u8>(), 0..16).prop_map(|b| Object::Name(Name::new(b))),
        (any::<u32>(), any::<u16>()).prop_map(|(n, g)| Object::Reference(ObjectId::new(n, g))),
    ];
    leaf.prop_recursive(4, 64, 8, |inner| {
        prop_oneof![
            vec(inner.clone(), 0..8).prop_map(Object::Array),
            btree_map(vec(any::<u8>(), 0..8), inner, 0..8).prop_map(|entries| {
                Object::Dictionary(
                    entries
                        .into_iter()
                        .map(|(key, value)| (Name::new(key), value))
                        .collect::<Dictionary>(),
                )
            }),
        ]
    })
}

proptest! {
    /// Escribir y volver a leer un objeto da el mismo objeto.
    #[test]
    fn display_then_parse_round_trips(object in any_object()) {
        let text = object.to_string();
        prop_assert!(text.is_ascii(), "Display must be ASCII: {text}");

        let mut parser = Parser::new(text.as_bytes());
        let parsed = parser.parse_object().map_err(|e| TestCaseError::fail(format!("{e}: {text}")))?;

        prop_assert_eq!(&parsed, &object, "text: {}", text);
        prop_assert_eq!(parser.position(), text.len(), "must consume all input");
    }

    /// El lexer nunca entra en pánico y siempre avanza.
    #[test]
    fn lexer_never_panics(input in vec(any::<u8>(), 0..512)) {
        let mut lexer = Lexer::new(&input);
        let mut last = None;
        while let Ok(Some((start, _))) = lexer.next_token() {
            prop_assert!(last.is_none_or(|l| start > l), "lexer did not advance");
            last = Some(start);
        }
    }

    /// El parser nunca entra en pánico y sus errores apuntan dentro de la entrada.
    #[test]
    fn parser_never_panics(input in vec(any::<u8>(), 0..512)) {
        if let Err(error) = Parser::new(&input).parse_object() {
            prop_assert!(error.offset() <= input.len());
        }
        let _ = Parser::new(&input).parse_indirect_object();
    }

    /// Bytes con "pinta" de PDF (tokens reales mezclados, también los que el
    /// parser tolera saltándolos) no provocan pánicos ni bucles, y el parser
    /// nunca queda más allá del final.
    #[test]
    fn parser_survives_pdf_like_noise(
        parts in vec(prop_oneof![
            Just("<<"), Just(">>"), Just("["), Just("]"), Just("("), Just(")"),
            Just("/Length"), Just("stream\n"), Just("endstream"), Just("obj"), Just("endobj"),
            Just(" 0 "), Just(" 1 "), Just("R"), Just("-"), Just("."), Just("%"), Just("\n"),
            Just("MS"), Just("trailer"), Just("xref"), Just("<4G>"), Just("12;"), Just("true"),
        ], 0..64)
    ) {
        let input = parts.concat();
        let mut parser = Parser::new(input.as_bytes());
        if parser.parse_object().is_ok() {
            prop_assert!(parser.position() <= input.len());
        }
        let mut parser = Parser::new(input.as_bytes());
        if parser.parse_indirect_object().is_ok() {
            prop_assert!(parser.position() <= input.len());
        }
    }

    /// Abrir archivos arbitrarios con estructura mínima de PDF no provoca pánicos.
    #[test]
    fn file_never_panics(body in vec(any::<u8>(), 0..512), startxref in 0usize..600) {
        let mut pdf = b"%PDF-1.7\n".to_vec();
        pdf.extend_from_slice(&body);
        pdf.extend_from_slice(format!("\nstartxref\n{startxref}\n%%EOF").as_bytes());
        if let Ok(file) = File::parse(pdf) {
            let numbers: Vec<_> = file.xref().iter().map(|(n, _)| n).collect();
            for number in numbers {
                if let Ok(object) = file.get(ObjectId::new(number, 0))
                    && let Some(stream) = object.as_stream()
                {
                    let _ = file.decode_stream_with(stream, DecodeLimits::new(1 << 16));
                }
            }
        }
    }
}
