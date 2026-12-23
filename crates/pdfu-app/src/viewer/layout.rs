//! Maquetación continua: dónde va cada página, en píxeles lógicos, a un zoom
//! dado.
//!
//! Las páginas se apilan en vertical, centradas, con un margen alrededor y un
//! hueco entre ellas. Su tamaño sale de [`page_pixel_size`] (el mismo
//! redondeo que usa el renderizador): así los tiles encajan exactamente en
//! la página que se dibuja. Las posiciones se redondean a la rejilla de
//! píxeles físicos para que los tiles no queden entre dos píxeles.

use std::ops::Range;

use pdfu_document::Document;
use pdfu_render::{MAX_PAGE_SIDE, PageIndex, page_pixel_size};

/// Píxeles lógicos por punto PDF al 100 %: 96 ppp, el tamaño real en un
/// monitor corriente.
pub const PIXELS_PER_POINT: f32 = 96.0 / 72.0;
/// Zoom mínimo (10 %).
pub const MIN_ZOOM: f32 = 0.1;
/// Zoom máximo (3200 %), salvo que la página no quepa en [`MAX_PAGE_SIDE`].
pub const MAX_ZOOM: f32 = 32.0;
/// Niveles por los que pasan «acercar» y «alejar».
pub const ZOOM_STEPS: &[f32] = &[
    0.1, 0.25, 0.33, 0.5, 0.67, 0.75, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0,
    8.0, 12.0, 16.0, 24.0, 32.0,
];
/// Hueco entre páginas, en píxeles lógicos.
pub const PAGE_GAP: f32 = 12.0;
/// Margen alrededor de las páginas, en píxeles lógicos.
pub const MARGIN: f32 = 16.0;

/// Cómo se elige el zoom.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Zoom {
    /// La página más ancha ocupa el ancho de la ventana.
    FitWidth,
    /// La página más grande cabe entera en la ventana.
    FitPage,
    /// Un factor fijo: 1.0 es el 100 %.
    Factor(f32),
}

/// Tamaños de las páginas en puntos (girados y con `/UserUnit`), tomados
/// del modelo una sola vez por documento.
#[derive(Debug, Clone)]
pub struct PageSizes {
    sizes: Vec<(f64, f64)>,
    max_width: f64,
    max_height: f64,
}

impl PageSizes {
    /// Tamaños de las páginas de `document`.
    pub fn of(document: &Document) -> Self {
        let sizes: Vec<(f64, f64)> = document
            .pages()
            .iter()
            .map(pdfu_document::Page::size)
            .collect();
        let max_width = sizes.iter().map(|size| size.0).fold(0.0, f64::max);
        let max_height = sizes.iter().map(|size| size.1).fold(0.0, f64::max);
        Self {
            sizes,
            max_width,
            max_height,
        }
    }

    /// Número de páginas.
    pub fn len(&self) -> usize {
        self.sizes.len()
    }

    /// Si no hay páginas.
    pub fn is_empty(&self) -> bool {
        self.sizes.is_empty()
    }

    /// El zoom mayor con el que la página más grande cabe en
    /// [`MAX_PAGE_SIDE`] píxeles físicos, sin pasar de [`MAX_ZOOM`].
    pub fn max_zoom(&self, scale_factor: f32) -> f32 {
        let side = self.max_width.max(self.max_height);
        if side <= 0.0 {
            return MAX_ZOOM;
        }
        // Con un pequeño margen para el redondeo.
        let limit = f64::from(MAX_PAGE_SIDE) * 0.99
            / (side * f64::from(PIXELS_PER_POINT) * f64::from(scale_factor));
        #[expect(clippy::cast_possible_truncation, reason = "se acota a MAX_ZOOM")]
        let limit = limit.min(f64::from(MAX_ZOOM)) as f32;
        limit.max(MIN_ZOOM)
    }

    /// Factor efectivo de `zoom` en una ventana de `width × height` píxeles
    /// lógicos, acotado a lo que se puede dibujar.
    pub fn factor(&self, zoom: Zoom, (width, height): (f32, f32), scale_factor: f32) -> f32 {
        let fit = |available: f32, points: f64| {
            #[expect(clippy::cast_possible_truncation, reason = "tamaños de página")]
            let points = points as f32;
            if points > 0.0 {
                (available - 2.0 * MARGIN).max(1.0) / (points * PIXELS_PER_POINT)
            } else {
                1.0
            }
        };
        let factor = match zoom {
            Zoom::FitWidth => fit(width, self.max_width),
            Zoom::FitPage => fit(width, self.max_width).min(fit(height, self.max_height)),
            Zoom::Factor(factor) => factor,
        };
        let factor = if factor.is_finite() { factor } else { 1.0 };
        factor.clamp(MIN_ZOOM, self.max_zoom(scale_factor))
    }
}

/// Lugar de una página en la maquetación.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageBox {
    /// Tamaño en píxeles físicos a la escala de render.
    pub pixels: (u32, u32),
    /// Borde izquierdo, en píxeles lógicos.
    pub x: f32,
    /// Borde superior, en píxeles lógicos.
    pub y: f32,
    /// Ancho, en píxeles lógicos.
    pub width: f32,
    /// Alto, en píxeles lógicos.
    pub height: f32,
}

impl PageBox {
    /// Borde inferior.
    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }
}

/// Maquetación de todas las páginas a un zoom.
#[derive(Debug, Clone)]
pub struct Layout {
    factor: f32,
    scale_factor: f32,
    render_scale: f32,
    pages: Vec<PageBox>,
    width: f32,
    height: f32,
}

impl Layout {
    /// Maqueta las páginas de `document` al factor `factor` (ya acotado) en
    /// una ventana de `viewport_width` píxeles lógicos de ancho, con
    /// `scale_factor` píxeles físicos por lógico.
    pub fn new(
        document: &Document,
        sizes: &PageSizes,
        factor: f32,
        scale_factor: f32,
        viewport_width: f32,
    ) -> Self {
        let render_scale = factor * PIXELS_PER_POINT * scale_factor;
        let snap = |value: f32| (value * scale_factor).round() / scale_factor;
        #[expect(clippy::cast_precision_loss, reason = "píxeles de una página")]
        let logical = |pixels: u32| pixels as f32 / scale_factor;

        let pixels: Vec<(u32, u32)> = (0..sizes.len())
            .map(|index| {
                let page = PageIndex(u32::try_from(index).unwrap_or(u32::MAX));
                page_pixel_size(document, page, render_scale).unwrap_or((1, 1))
            })
            .collect();
        let widest = pixels
            .iter()
            .map(|size| logical(size.0))
            .fold(0.0, f32::max);
        let width = viewport_width.max(widest + 2.0 * MARGIN);

        let mut y = MARGIN;
        let pages = pixels
            .into_iter()
            .map(|(pixel_width, pixel_height)| {
                let (page_width, page_height) = (logical(pixel_width), logical(pixel_height));
                let page = PageBox {
                    pixels: (pixel_width, pixel_height),
                    x: snap((width - page_width) / 2.0),
                    y: snap(y),
                    width: page_width,
                    height: page_height,
                };
                y = page.bottom() + PAGE_GAP;
                page
            })
            .collect::<Vec<_>>();
        let height = if pages.is_empty() {
            2.0 * MARGIN
        } else {
            y - PAGE_GAP + MARGIN
        };
        Self {
            factor,
            scale_factor,
            render_scale,
            pages,
            width,
            height,
        }
    }

    /// Factor de zoom (1.0 = 100 %).
    pub fn factor(&self) -> f32 {
        self.factor
    }

    /// Píxeles físicos por píxel lógico.
    pub fn scale_factor(&self) -> f32 {
        self.scale_factor
    }

    /// Píxeles físicos por punto PDF: la escala con que se renderiza.
    pub fn render_scale(&self) -> f32 {
        self.render_scale
    }

    /// Ancho de todo el contenido, en píxeles lógicos.
    pub fn width(&self) -> f32 {
        self.width
    }

    /// Alto de todo el contenido, en píxeles lógicos.
    pub fn height(&self) -> f32 {
        self.height
    }

    /// Lugar de cada página.
    pub fn pages(&self) -> &[PageBox] {
        &self.pages
    }

    /// Lugar de la página `index`.
    pub fn page(&self, index: usize) -> Option<&PageBox> {
        self.pages.get(index)
    }

    /// Páginas que tocan la franja vertical `top..bottom`.
    pub fn visible(&self, top: f32, bottom: f32) -> Range<usize> {
        let start = self.pages.partition_point(|page| page.bottom() < top);
        let end = self.pages.partition_point(|page| page.y <= bottom);
        start..end.max(start)
    }

    /// La página que ocupa la altura `y` (o la más cercana, si `y` cae en un
    /// hueco o fuera del contenido). `None` si no hay páginas.
    pub fn page_at(&self, y: f32) -> Option<usize> {
        if self.pages.is_empty() {
            return None;
        }
        let index = self
            .pages
            .partition_point(|page| page.bottom() + PAGE_GAP / 2.0 < y);
        Some(index.min(self.pages.len() - 1))
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::float_cmp,
        reason = "posiciones en la rejilla de píxeles y factores copiados tal cual: exactos en f32 (allow y no expect: clippy 1.92 avisa y versiones posteriores no)"
    )]

    use super::*;

    fn document(name: &str) -> Document {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(name);
        Document::open(path).unwrap()
    }

    #[test]
    fn pages_stack_centered_with_gaps() {
        let document = document("render.pdf");
        let sizes = PageSizes::of(&document);
        // 100 % en pantalla normal: 200 pt = 266,67 px → 267 px.
        let layout = Layout::new(&document, &sizes, 1.0, 1.0, 1000.0);
        let pages = layout.pages();
        assert_eq!(pages.len(), 5);
        assert_eq!(pages[0].pixels, (267, 267));
        assert_eq!((pages[0].x, pages[0].y), (367.0, MARGIN));
        assert_eq!(pages[1].y, pages[0].bottom() + PAGE_GAP);
        // La página 2 está girada: 100 × 200 pt.
        assert_eq!(pages[1].pixels, (133, 267));
        assert_eq!(layout.width(), 1000.0);
        assert_eq!(layout.height(), pages[4].bottom() + MARGIN);
    }

    #[test]
    fn hidpi_pages_are_sized_in_physical_pixels() {
        let document = document("render.pdf");
        let sizes = PageSizes::of(&document);
        let layout = Layout::new(&document, &sizes, 1.0, 2.0, 1000.0);
        let page = layout.page(0).unwrap();
        assert_eq!(page.pixels, (533, 533));
        assert_eq!(page.width, 266.5);
        assert_eq!(layout.render_scale(), 2.0 * PIXELS_PER_POINT);
        // Posiciones en la rejilla física (múltiplos de medio píxel lógico).
        assert_eq!((page.x * 2.0).fract(), 0.0);
    }

    #[test]
    fn content_grows_wider_than_the_window_when_zoomed() {
        let document = document("minimal.pdf");
        let sizes = PageSizes::of(&document);
        let layout = Layout::new(&document, &sizes, 4.0, 1.0, 800.0);
        let page = layout.page(0).unwrap();
        assert_eq!(page.pixels.0, 3264); // 612 pt × 4 × 96/72
        assert_eq!(layout.width(), 3264.0 + 2.0 * MARGIN);
        assert_eq!(page.x, MARGIN);
    }

    #[test]
    fn fit_modes_use_the_largest_page() {
        let document = document("render.pdf");
        let sizes = PageSizes::of(&document);
        // La página más ancha mide 612 pt (la 5, Carta); la más alta, 792.
        let width = sizes.factor(Zoom::FitWidth, (848.0, 600.0), 1.0);
        assert!((width * 612.0 * PIXELS_PER_POINT - (848.0 - 2.0 * MARGIN)).abs() < 0.01);
        let page = sizes.factor(Zoom::FitPage, (848.0, 600.0), 1.0);
        assert!((page * 792.0 * PIXELS_PER_POINT - (600.0 - 2.0 * MARGIN)).abs() < 0.01);
        assert_eq!(sizes.factor(Zoom::Factor(1.5), (1.0, 1.0), 1.0), 1.5);
    }

    #[test]
    fn zoom_is_bounded() {
        let document = document("minimal.pdf");
        let sizes = PageSizes::of(&document);
        assert_eq!(
            sizes.factor(Zoom::Factor(0.0), (800.0, 600.0), 1.0),
            MIN_ZOOM
        );
        assert_eq!(
            sizes.factor(Zoom::Factor(f32::NAN), (800.0, 600.0), 1.0),
            1.0
        );
        assert_eq!(
            sizes.factor(Zoom::Factor(1000.0), (800.0, 600.0), 1.0),
            MAX_ZOOM
        );
        // Una ventana diminuta no da un zoom nulo.
        assert_eq!(sizes.factor(Zoom::FitWidth, (0.0, 0.0), 1.0), MIN_ZOOM);
        // Con una página enorme, el máximo baja para que quepa en MAX_PAGE_SIDE.
        let huge = PageSizes {
            sizes: vec![(14_400.0 * 75.0, 14_400.0)],
            max_width: 14_400.0 * 75.0,
            max_height: 14_400.0,
        };
        let max = huge.max_zoom(1.0);
        assert!(max < 1.0);
        assert!(f64::from(max * PIXELS_PER_POINT) * huge.max_width <= f64::from(MAX_PAGE_SIDE));
    }

    #[test]
    fn visible_pages_and_page_at() {
        let document = document("render.pdf");
        let sizes = PageSizes::of(&document);
        let layout = Layout::new(&document, &sizes, 1.0, 1.0, 1000.0);
        let pages = layout.pages();
        assert_eq!(layout.visible(0.0, 10.0), 0..0, "only the top margin");
        assert_eq!(layout.visible(0.0, MARGIN), 0..1);
        assert_eq!(layout.visible(pages[1].y + 1.0, pages[2].y + 1.0), 1..3);
        assert_eq!(
            layout.visible(layout.height(), layout.height() + 100.0),
            5..5
        );
        assert_eq!(layout.page_at(0.0), Some(0));
        assert_eq!(layout.page_at(pages[2].y + 5.0), Some(2));
        // En el hueco, la mitad de arriba es de la página anterior.
        assert_eq!(layout.page_at(pages[2].bottom() + 1.0), Some(2));
        assert_eq!(layout.page_at(pages[3].y - 1.0), Some(3));
        assert_eq!(layout.page_at(1e9), Some(4));
    }

    #[test]
    fn documents_without_pages_have_an_empty_layout() {
        let document = Document::from_bytes(
            b"%PDF-1.7\n1 0 obj\n<< /Type /Catalog >>\nendobj\ntrailer\n<< /Root 1 0 R >>\n%%EOF"
                .to_vec(),
        );
        let Ok(document) = document else { return };
        let sizes = PageSizes::of(&document);
        let layout = Layout::new(&document, &sizes, 1.0, 1.0, 500.0);
        assert_eq!(layout.pages(), []);
        assert_eq!(layout.page_at(10.0), None);
        assert_eq!(layout.visible(0.0, 1000.0), 0..0);
    }
}
