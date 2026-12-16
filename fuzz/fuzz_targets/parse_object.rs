//! `cargo +nightly fuzz run parse_object`
//!
//! Invariantes: el lexer y el parser no entran en pánico, el lexer siempre
//! avanza y todo objeto sin streams sobrevive a escribir y releer.
#![no_main]

use libfuzzer_sys::fuzz_target;
use pdfu_syntax::{Lexer, Object, Parser};

fn has_stream(object: &Object) -> bool {
    match object {
        Object::Stream(_) => true,
        Object::Array(items) => items.iter().any(has_stream),
        Object::Dictionary(dict) => dict.iter().any(|(_, value)| has_stream(value)),
        _ => false,
    }
}

fuzz_target!(|data: &[u8]| {
    let mut lexer = Lexer::new(data);
    let mut last = None;
    while let Ok(Some((start, _))) = lexer.next_token() {
        assert!(last.is_none_or(|l| start > l), "lexer did not advance");
        last = Some(start);
    }

    match Parser::new(data).parse_object() {
        Ok(object) if !has_stream(&object) => {
            let text = object.to_string();
            let reparsed = Parser::new(text.as_bytes()).parse_object().expect("reparse");
            assert_eq!(reparsed, object, "text: {text}");
        }
        Ok(_) => {}
        Err(error) => assert!(error.offset() <= data.len()),
    }

    let _ = Parser::new(data).parse_indirect_object();
});
