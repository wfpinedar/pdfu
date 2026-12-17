//! `cargo +nightly fuzz run open_document`
//!
//! Abre la entrada como documento (catálogo y árbol de páginas), consulta la
//! geometría de cada página y lee los metadatos (Info y XMP).
//! Invariantes: sin pánicos, sin bucles infinitos (ciclos en `/Kids` o
//! `/Parent`) y tamaños de página finitos y no negativos.
#![no_main]

use libfuzzer_sys::fuzz_target;
use pdfu_document::Document;

fuzz_target!(|data: &[u8]| {
    let Ok(document) = Document::from_bytes(data.to_vec()) else {
        return;
    };
    for page in document.pages() {
        let (width, height) = page.size();
        assert!(width.is_finite() && width >= 0.0, "{width}");
        assert!(height.is_finite() && height >= 0.0, "{height}");
        let _ = page.resources();
    }
    let metadata = document.metadata();
    for date in [metadata.creation_date(), metadata.modification_date()]
        .into_iter()
        .flatten()
    {
        // Toda fecha leída se puede escribir y volver a leer igual.
        let text = date.to_string();
        assert_eq!(pdfu_document::PdfDate::parse_iso8601(&text), Some(date), "{text}");
    }
});
