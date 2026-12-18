//! Adaptador del motor [`hayro`] (Rust puro) al puerto [`PageRenderer`].
//! Ver `docs/adr/0010-renderizado-con-hayro.md`.
//!
//! hayro lee el PDF con su propio parser: el adaptador le pasa los bytes del
//! [`Document`] (sin copiarlos) y la contraseña con que se abrió. Las páginas
//! se piden por índice, que coincide con el de `pdfu-document` salvo en
//! árboles de páginas dañados que cada lector recupera a su manera.
//!
//! El tamaño del pixmap lo decide `pdfu-document` ([`Page::size`] por la
//! escala), y el dibujo de hayro se escala para llenarlo. Así la vista y el
//! modelo nunca discrepan, se respeta `/UserUnit` (que hayro ignora) y en
//! los recuadros degenerados manda el criterio de `pdfu-document`.
//!
//! [`Page::size`]: pdfu_document::Page::size

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, PoisonError};

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_interpret::util::TransformExt as _;
use hayro::hayro_syntax::{LoadPdfError, Pdf, PdfData};
use hayro::kurbo::Affine;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::peniko::ImageAlphaType;
use hayro::vello_cpu::{RasterizerSettings, RenderContext, Resources, TargetInit};
use hayro::{RenderCache, RenderSettings, render_into};
use pdfu_document::Document;

use crate::{MAX_DIMENSION, PageRenderer, Pixmap, RenderError, RenderRequest};

/// Lado mínimo, en puntos, del recorte de hayro para considerarlo no vacío
/// (hayro trata como nulos los lados casi cero).
const MIN_CLIP_SIDE: f64 = 1.0 / 4096.0;

/// Renderizador basado en hayro. Es `Send + Sync`: se puede compartir entre
/// hilos de render. Guarda el último documento analizado por hayro, para no
/// volver a leerlo en cada página.
#[derive(Default)]
pub struct HayroRenderer {
    last: Mutex<Option<Parsed>>,
}

// Manual: `Pdf` no implementa `Debug`.
impl std::fmt::Debug for HayroRenderer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let cached = self.last.lock().is_ok_and(|last| last.is_some());
        f.debug_struct("HayroRenderer")
            .field("cached_document", &cached)
            .finish()
    }
}

/// Un documento ya leído por hayro.
struct Parsed {
    /// Bytes del documento: identifican de qué [`Document`] es. Mientras el
    /// `Pdf` los comparte, la dirección no puede reutilizarse.
    data: Arc<[u8]>,
    pdf: Arc<Pdf>,
}

/// Bytes compartidos con el [`Document`], en la forma que pide hayro.
struct SharedBytes(Arc<[u8]>);

impl AsRef<[u8]> for SharedBytes {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

impl HayroRenderer {
    /// Renderizador sin ningún documento en caché.
    pub fn new() -> Self {
        Self::default()
    }

    /// El `Pdf` de hayro para `document`, de la caché o recién leído.
    fn pdf(&self, document: &Document) -> Result<Arc<Pdf>, RenderError> {
        let data = document.shared_bytes();
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(parsed) = last.as_ref()
            && Arc::ptr_eq(&parsed.data, &data)
        {
            return Ok(Arc::clone(&parsed.pdf));
        }
        let pdf = Arc::new(open(&data, document.password())?);
        *last = Some(Parsed {
            data,
            pdf: Arc::clone(&pdf),
        });
        Ok(pdf)
    }
}

/// Lee el PDF con hayro. Si la contraseña con que se abrió el documento no
/// le sirve, prueba la vacía (pdfu-document la prueba sola).
fn open(data: &Arc<[u8]>, password: Option<&str>) -> Result<Pdf, RenderError> {
    let bytes = || PdfData::from(Arc::new(SharedBytes(Arc::clone(data))));
    let opened = catch_unwind(AssertUnwindSafe(|| {
        match Pdf::new_with_password(bytes(), password.unwrap_or("")) {
            Err(LoadPdfError::Decryption(_)) if password.is_some_and(|p| !p.is_empty()) => {
                Pdf::new(bytes())
            }
            other => other,
        }
    }));
    match opened {
        Ok(Ok(pdf)) => Ok(pdf),
        Ok(Err(error)) => Err(RenderError::Engine(format!(
            "hayro cannot read the file: {error}"
        ))),
        Err(panic) => Err(RenderError::Engine(format!(
            "hayro panicked reading the file: {}",
            panic_message(panic.as_ref())
        ))),
    }
}

impl PageRenderer for HayroRenderer {
    fn render(&self, document: &Document, request: &RenderRequest) -> Result<Pixmap, RenderError> {
        let scale = request.scale;
        if !scale.is_finite() || scale <= 0.0 {
            return Err(RenderError::InvalidScale(scale));
        }
        let index = usize::try_from(request.page.0).unwrap_or(usize::MAX);
        let Some(model_page) = document.page(index) else {
            return Err(RenderError::PageOutOfRange(request.page));
        };

        let pdf = self.pdf(document)?;
        let Some(page) = pdf.pages().get(index) else {
            return Err(RenderError::Engine(format!(
                "hayro finds {} pages, not page {}",
                pdf.pages().len(),
                index + 1
            )));
        };
        let (model_width, model_height) = model_page.size();
        let width = pixels(model_width, scale);
        let height = pixels(model_height, scale);
        let (Some(width), Some(height)) = (width, height) else {
            return Err(RenderError::InvalidSize {
                width: size_hint(model_width, scale),
                height: size_hint(model_height, scale),
            });
        };
        // hayro recorta el dibujo a CropBox ∩ MediaBox tal como vienen en el
        // archivo. Si esa intersección es vacía (cajas nulas o disjuntas, que
        // el modelo sí sabe sustituir), la página saldría en blanco: mejor un
        // error que una página vacía que esconde su contenido.
        let clip = page.intersected_crop_box();
        if !(clip.width() >= MIN_CLIP_SIDE && clip.height() >= MIN_CLIP_SIDE) {
            return Err(RenderError::Engine(format!(
                "hayro clips page {} to an empty box (invalid /MediaBox or /CropBox)",
                index + 1
            )));
        }
        // Tamaño de la página según hayro (sin /UserUnit): con un recorte no
        // vacío mide al menos 1 × 1.
        let (page_width, page_height) = page.render_dimensions();

        let rendered = catch_unwind(AssertUnwindSafe(|| {
            // La página de hayro se escala al tamaño del modelo, redondeado a
            // píxeles enteros.
            let transform = Affine::scale_non_uniform(
                f64::from(width) / f64::from(page_width),
                f64::from(height) / f64::from(page_height),
            ) * page.initial_transform(true).to_kurbo();
            let mut context = RenderContext::new(width, height);
            render_into(
                page,
                &RenderCache::new(),
                &InterpreterSettings::default(),
                &RenderSettings::default(),
                &mut context,
                transform,
            );
            context.flush();
            let mut pixmap = hayro::vello_cpu::Pixmap::new(width, height);
            context.render_with(
                &mut pixmap,
                &mut Resources::default(),
                RasterizerSettings {
                    target_init: TargetInit::Clear(WHITE),
                    ..RasterizerSettings::default()
                },
            );
            pixmap.take_rgba8(ImageAlphaType::Alpha)
        }));
        match rendered {
            Ok(rgba) => Pixmap::from_rgba(width.into(), height.into(), rgba),
            Err(panic) => Err(RenderError::Engine(format!(
                "hayro panicked rendering page {}: {}",
                index + 1,
                panic_message(panic.as_ref())
            ))),
        }
    }
}

/// Píxeles de un lado de `points` puntos a escala `scale`, redondeados: al
/// menos 1 y como mucho [`MAX_DIMENSION`].
fn pixels(points: f64, scale: f32) -> Option<u16> {
    let pixels = (points * f64::from(scale)).round();
    if !pixels.is_finite() || pixels > f64::from(MAX_DIMENSION) {
        return None;
    }
    // Ya acotado a 0..=MAX_DIMENSION, que cabe en u16.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "pixels está en 0..=MAX_DIMENSION"
    )]
    Some((pixels as u16).max(1))
}

/// Tamaño pedido, para el mensaje de error (saturado a `u32`).
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "solo informativo: `as` satura"
)]
fn size_hint(points: f64, scale: f32) -> u32 {
    (points * f64::from(scale)).round() as u32
}

fn panic_message(panic: &(dyn std::any::Any + Send)) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|message| (*message).to_owned())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renderer_can_be_shared_across_threads() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<HayroRenderer>();
    }

    #[test]
    fn sizes_are_rounded_and_bounded() {
        assert_eq!(pixels(612.0, 1.0), Some(612));
        assert_eq!(pixels(612.0, 0.5), Some(306));
        assert_eq!(pixels(100.4, 1.0), Some(100));
        assert_eq!(pixels(0.1, 1.0), Some(1), "at least one pixel");
        assert_eq!(pixels(16_384.0, 1.0), Some(16_384));
        assert_eq!(pixels(16_385.0, 1.0), None);
        assert_eq!(pixels(f64::MAX, 2.0), None);
        assert_eq!(pixels(f64::NAN, 1.0), None);
    }
}
