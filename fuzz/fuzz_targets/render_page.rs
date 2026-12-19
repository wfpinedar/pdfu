//! `cargo +nightly fuzz run render_page`
//!
//! Abre la entrada como documento y dibuja con `HayroRenderer` las primeras
//! páginas a escala pequeña (lado mayor de 64 px) y una región de cada una.
//!
//! Invariantes: sin pánicos en pdfu, sin bucles infinitos ni memoria
//! descontrolada, y pixmaps del tamaño que dan `page_pixel_size` o la región.
//!
//! Los pánicos de hayro (y de sus dependencias) no son fallos de este target:
//! el adaptador los captura y los convierte en `RenderError::Engine` (ADR
//! 0010), como en producción. libfuzzer-sys aborta ante cualquier pánico, así
//! que su hook se sustituye por uno que solo aborta si el pánico ocurre en
//! código que no viene del registro de crates. Cada ubicación nueva de un
//! pánico de terceros se anota una vez, para poder informar de ella.
#![no_main]

use std::collections::HashSet;
use std::panic::PanicHookInfo;
use std::sync::{Mutex, Once};

use libfuzzer_sys::fuzz_target;
use pdfu_document::Document;
use pdfu_render::{
    HayroRenderer, PageIndex, PageRenderer, PixelRect, RenderError, RenderRequest,
    page_pixel_size,
};

/// Páginas que se dibujan como mucho.
const MAX_PAGES: usize = 3;
/// Lado mayor, en píxeles, de cada página dibujada.
const SIDE: f64 = 64.0;

static HOOK: Once = Once::new();
static SEEN: Mutex<Option<HashSet<String>>> = Mutex::new(None);

fn third_party(info: &PanicHookInfo<'_>) -> bool {
    info.location()
        .is_some_and(|location| location.file().contains(".cargo/registry/"))
}

fn install_hook() {
    // El hook actual es el de libfuzzer-sys: imprime el pánico y aborta.
    let abort = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if !third_party(info) {
            abort(info);
            return;
        }
        let location = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_default();
        let mut seen = SEEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if seen.get_or_insert_with(HashSet::new).insert(location.clone()) {
            eprintln!("render_page: caught third-party panic at {location}");
        }
    }));
}

fuzz_target!(|data: &[u8]| {
    HOOK.call_once(install_hook);
    let Ok(document) = Document::from_bytes(data.to_vec()) else {
        return;
    };
    let renderer = HayroRenderer::new();
    for (index, page) in document.pages().iter().take(MAX_PAGES).enumerate() {
        let (width, height) = page.size();
        let longest = width.max(height);
        let scale = if longest > SIDE { (SIDE / longest) as f32 } else { 1.0 };
        let page_index = PageIndex(u32::try_from(index).unwrap());
        let Ok((page_width, page_height)) = page_pixel_size(&document, page_index, scale) else {
            continue;
        };
        let request = RenderRequest::new(page_index, scale);
        match renderer.render(&document, &request) {
            Ok(pixmap) => {
                assert_eq!((pixmap.width(), pixmap.height()), (page_width, page_height));
            }
            Err(RenderError::Engine(_)) => continue,
            Err(error) => panic!("page {index}: {error}"),
        }
        // La mitad inferior derecha, como un tile.
        let region = PixelRect {
            x: page_width / 2,
            y: page_height / 2,
            width: page_width - page_width / 2,
            height: page_height - page_height / 2,
        };
        match renderer.render(&document, &request.with_region(region)) {
            Ok(tile) => assert_eq!((tile.width(), tile.height()), (region.width, region.height)),
            Err(RenderError::Engine(_)) => {}
            Err(error) => panic!("page {index}, region {region:?}: {error}"),
        }
    }
});
