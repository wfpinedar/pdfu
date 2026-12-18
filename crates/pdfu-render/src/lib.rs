//! Renderizado de páginas PDF.
//!
//! Este crate define el **puerto** [`PageRenderer`]: el contrato que la
//! aplicación usa para obtener píxeles de una página. Las implementaciones
//! (adaptadores) se enchufan detrás, así se puede cambiar de motor sin tocar la
//! GUI. Ver `docs/adr/0004-capas-y-puertos.md`.
//!
//! El motor actual es [`HayroRenderer`], sobre el crate `hayro` (Rust puro;
//! ver `docs/adr/0010-renderizado-con-hayro.md`).
//!
//! ```
//! use pdfu_render::{HayroRenderer, PageIndex, PageRenderer, RenderRequest};
//!
//! # let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/minimal.pdf");
//! let document = pdfu_document::Document::open(path)?;
//! let renderer = HayroRenderer::new();
//! let request = RenderRequest { page: PageIndex(0), scale: 0.5 };
//! let pixmap = renderer.render(&document, &request)?;
//! assert_eq!((pixmap.width(), pixmap.height()), (306, 396)); // Carta US a 36 ppp
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

mod hayro_renderer;
mod pixmap;

pub use hayro_renderer::HayroRenderer;
pub use pixmap::{MAX_DIMENSION, Pixmap};

use pdfu_document::Document;

/// Índice de página, empezando en 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PageIndex(pub u32);

/// Qué renderizar y a qué escala.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RenderRequest {
    /// Página a renderizar.
    pub page: PageIndex,
    /// Píxeles por punto PDF (1 pt = 1/72 in). `1.0` = 72 dpi.
    pub scale: f32,
}

/// Motor capaz de convertir una página en píxeles.
///
/// Debe ser `Send + Sync` para poder usarse desde hilos de trabajo.
pub trait PageRenderer: Send + Sync {
    /// Renderiza una página completa.
    ///
    /// # Errors
    ///
    /// Ver [`RenderError`].
    fn render(&self, document: &Document, request: &RenderRequest) -> Result<Pixmap, RenderError>;
}

/// Errores de renderizado.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum RenderError {
    /// La página no existe en el documento.
    #[error("page {} out of range", .0.0)]
    PageOutOfRange(PageIndex),
    /// La escala no es un número finito y positivo.
    #[error("invalid scale {0}")]
    InvalidScale(f32),
    /// Dimensiones nulas o mayores que [`MAX_DIMENSION`].
    #[error("invalid pixmap size {width}x{height}")]
    InvalidSize {
        /// Ancho pedido.
        width: u32,
        /// Alto pedido.
        height: u32,
    },
    /// El motor de renderizado no pudo leer el archivo o dibujar la página.
    #[error("rendering engine: {0}")]
    Engine(String),
    /// El búfer no mide `ancho × alto × 4` bytes.
    #[error("pixel buffer has {actual} bytes, expected {expected}")]
    BufferSizeMismatch {
        /// Bytes esperados.
        expected: usize,
        /// Bytes recibidos.
        actual: usize,
    },
}
