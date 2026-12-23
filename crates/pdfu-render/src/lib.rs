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
//! let request = RenderRequest::new(PageIndex(0), 0.5);
//! let pixmap = renderer.render(&document, &request)?;
//! assert_eq!((pixmap.width(), pixmap.height()), (306, 396)); // Carta US a 36 ppp
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! Con zoom alto la página entera no cabe en un pixmap ([`MAX_DIMENSION`]):
//! se pide por regiones ([`PixelRect::tiles`]), cada una un pixmap aparte.
//!
//! ```
//! use pdfu_render::{HayroRenderer, PageIndex, PageRenderer, PixelRect, RenderRequest};
//!
//! # let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/minimal.pdf");
//! let document = pdfu_document::Document::open(path)?;
//! let renderer = HayroRenderer::new();
//! let (page, scale) = (PageIndex(0), 32.0); // 2304 ppp: 19 584 × 25 344 px
//! let (width, height) = pdfu_render::page_pixel_size(&document, page, scale)?;
//! let corner = PixelRect::tiles(width, height, 512).next().unwrap();
//! let tile = renderer.render(&document, &RenderRequest::new(page, scale).with_region(corner))?;
//! assert_eq!((tile.width(), tile.height()), (512, 512));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

mod geometry;
mod hayro_renderer;
mod pixmap;
pub mod pool;

pub use geometry::{MAX_PAGE_SIDE, PixelRect, page_pixel_size};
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
    /// Parte de la página que se quiere, en píxeles de la página completa a
    /// esta escala ([`page_pixel_size`]); `None` es la página entera.
    pub region: Option<PixelRect>,
}

impl RenderRequest {
    /// La página entera a la escala `scale`.
    #[must_use]
    pub const fn new(page: PageIndex, scale: f32) -> Self {
        Self {
            page,
            scale,
            region: None,
        }
    }

    /// Solo la región `region` de la página.
    #[must_use]
    pub const fn with_region(self, region: PixelRect) -> Self {
        Self {
            region: Some(region),
            ..self
        }
    }
}

/// Motor capaz de convertir una página en píxeles.
///
/// Debe ser `Send + Sync` para poder usarse desde hilos de trabajo.
pub trait PageRenderer: Send + Sync {
    /// Renderiza una página, o la región que se pida de ella. El pixmap mide
    /// lo que la región (o [`page_pixel_size`] si es la página entera).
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
    /// Dimensiones nulas o mayores que [`MAX_DIMENSION`] (o, con una región,
    /// una página mayor que [`MAX_PAGE_SIDE`]).
    #[error("invalid pixmap size {width}x{height}")]
    InvalidSize {
        /// Ancho pedido.
        width: u32,
        /// Alto pedido.
        height: u32,
    },
    /// La región no cabe en la página, o mide 0 o más de [`MAX_DIMENSION`].
    #[error(
        "region {}x{} at ({}, {}) does not fit in a {page_width}x{page_height} page",
        region.width,
        region.height,
        region.x,
        region.y
    )]
    InvalidRegion {
        /// Región pedida.
        region: PixelRect,
        /// Ancho de la página completa a la escala pedida.
        page_width: u32,
        /// Alto de la página completa a la escala pedida.
        page_height: u32,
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
