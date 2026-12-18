//! `cargo +nightly fuzz run open_document`
//!
//! Abre la entrada como documento (catálogo y árbol de páginas), consulta la
//! geometría de cada página y lee los metadatos (Info y XMP), los marcadores
//! los destinos con nombre y las etiquetas de página.
//! Invariantes: sin pánicos, sin bucles infinitos (ciclos en `/Kids` o
//! `/Parent`, en `/Next` o `/First`), tamaños de página finitos y no
//! negativos, destinos que llevan a páginas que existen, marcadores con
//! profundidad acotada y etiquetas de longitud acotada, solo para páginas que
//! existen.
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
    // Todo destino resuelto lleva a una página que existe.
    let pages = document.page_count();
    for (_, destination) in document.named_destinations().iter() {
        assert!(destination.page < pages);
    }
    check_outline(document.outline(), 0, pages);

    let labels = document.page_labels();
    for (index, range) in labels.ranges().iter().enumerate() {
        assert!(range.start < pages && range.first_number >= 1);
        if let Some(next) = labels.ranges().get(index + 1) {
            assert!(range.start < next.start, "ranges sorted, without repeats");
        }
    }
    for index in 0..pages {
        if let Some(label) = labels.label(index) {
            let prefix = labels.range_of(index).map_or(0, |range| range.prefix.len());
            // El número más largo: 100 letras (MAX_LETTERS) o u64::MAX en decimal.
            assert!(label.len() <= prefix + 100, "{label}");
        }
    }
    assert_eq!(labels.label(pages), None);
});

/// `items` está en el nivel `depth` (0 el primero).
fn check_outline(items: &[pdfu_document::OutlineItem], depth: usize, pages: usize) {
    assert!(items.is_empty() || depth < pdfu_document::MAX_OUTLINE_DEPTH);
    for item in items {
        if let Some(pdfu_document::Target::Destination(destination)) = &item.target {
            assert!(destination.page < pages);
        }
        check_outline(&item.children, depth + 1, pages);
    }
}
