//! Geometría del renderizado: tamaño en píxeles de una página a una escala,
//! regiones (tiles) dentro de ella y validación de las peticiones.
//!
//! Toda implementación de [`PageRenderer`](crate::PageRenderer) dimensiona
//! con estas funciones, y la vista también: así el tamaño de una página y la
//! posición de sus tiles coinciden siempre, sea cual sea el motor.

use pdfu_document::Document;

use crate::{MAX_DIMENSION, PageIndex, RenderError, RenderRequest};

/// Lado máximo, en píxeles, de una página completa cuando se dibuja por
/// regiones (zoom alto). Cada región sigue limitada a [`MAX_DIMENSION`].
pub const MAX_PAGE_SIDE: u32 = 1 << 20;

/// Rectángulo en píxeles dentro de la página completa dibujada a una escala,
/// con el origen en la esquina superior izquierda.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PixelRect {
    /// Columna del borde izquierdo.
    pub x: u32,
    /// Fila del borde superior.
    pub y: u32,
    /// Ancho.
    pub width: u32,
    /// Alto.
    pub height: u32,
}

impl PixelRect {
    /// Rectángulo que empieza en el origen y mide `width × height`.
    #[must_use]
    pub const fn sized(width: u32, height: u32) -> Self {
        Self {
            x: 0,
            y: 0,
            width,
            height,
        }
    }

    /// Divide un área de `width × height` píxeles en tiles de `tile × tile`
    /// (los de los bordes derecho e inferior, más pequeños), fila a fila. Un
    /// `tile` de 0 se trata como 1.
    ///
    /// ```
    /// use pdfu_render::PixelRect;
    ///
    /// let tiles: Vec<PixelRect> = PixelRect::tiles(300, 200, 256).collect();
    /// assert_eq!(tiles.len(), 2);
    /// assert_eq!(tiles[1], PixelRect { x: 256, y: 0, width: 44, height: 200 });
    /// ```
    pub fn tiles(width: u32, height: u32, tile: u32) -> impl Iterator<Item = Self> {
        let tile = tile.max(1);
        let rows = (0..height).step_by(tile as usize);
        rows.flat_map(move |y| {
            (0..width).step_by(tile as usize).map(move |x| Self {
                x,
                y,
                width: tile.min(width - x),
                height: tile.min(height - y),
            })
        })
    }

    /// Si cabe entera en un área de `width × height` que empieza en el origen.
    #[must_use]
    pub fn fits_in(&self, width: u32, height: u32) -> bool {
        self.x
            .checked_add(self.width)
            .is_some_and(|right| right <= width)
            && self
                .y
                .checked_add(self.height)
                .is_some_and(|bottom| bottom <= height)
    }
}

/// Tamaño en píxeles de la página completa a la escala `scale`: el de
/// [`Page::size`](pdfu_document::Page::size) por la escala, redondeado, de al
/// menos 1 píxel y como mucho [`MAX_PAGE_SIDE`] por lado.
///
/// Para dibujarla entera, además, cada lado debe caber en [`MAX_DIMENSION`];
/// si no, hay que pedirla por regiones.
///
/// # Errors
///
/// [`RenderError::InvalidScale`], [`RenderError::PageOutOfRange`] o
/// [`RenderError::InvalidSize`].
pub fn page_pixel_size(
    document: &Document,
    page: PageIndex,
    scale: f32,
) -> Result<(u32, u32), RenderError> {
    if !scale.is_finite() || scale <= 0.0 {
        return Err(RenderError::InvalidScale(scale));
    }
    let index = usize::try_from(page.0).unwrap_or(usize::MAX);
    let Some(model) = document.page(index) else {
        return Err(RenderError::PageOutOfRange(page));
    };
    let (width, height) = model.size();
    match (
        side_pixels(width, scale, MAX_PAGE_SIDE),
        side_pixels(height, scale, MAX_PAGE_SIDE),
    ) {
        (Some(width), Some(height)) => Ok((width, height)),
        _ => Err(RenderError::InvalidSize {
            width: size_hint(width, scale),
            height: size_hint(height, scale),
        }),
    }
}

/// Lo que hay que dibujar para una petición ya validada.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Plan {
    /// Tamaño de la página completa a la escala pedida.
    pub page_width: u32,
    pub page_height: u32,
    /// Parte de la página que va al pixmap (la página entera si no se pidió
    /// una región).
    pub area: PixelRect,
}

/// Valida la petición y calcula qué parte de la página dibujar.
pub(crate) fn plan(document: &Document, request: &RenderRequest) -> Result<Plan, RenderError> {
    let (page_width, page_height) = page_pixel_size(document, request.page, request.scale)?;
    let area = match request.region {
        None => {
            if page_width > MAX_DIMENSION || page_height > MAX_DIMENSION {
                return Err(RenderError::InvalidSize {
                    width: page_width,
                    height: page_height,
                });
            }
            PixelRect::sized(page_width, page_height)
        }
        Some(region) => {
            let sized = (1..=MAX_DIMENSION).contains(&region.width)
                && (1..=MAX_DIMENSION).contains(&region.height);
            if !sized || !region.fits_in(page_width, page_height) {
                return Err(RenderError::InvalidRegion {
                    region,
                    page_width,
                    page_height,
                });
            }
            region
        }
    };
    Ok(Plan {
        page_width,
        page_height,
        area,
    })
}

/// Píxeles de un lado de `points` puntos a escala `scale`, redondeados: al
/// menos 1 y como mucho `max`.
fn side_pixels(points: f64, scale: f32, max: u32) -> Option<u32> {
    let pixels = (points * f64::from(scale)).round();
    if !pixels.is_finite() || pixels > f64::from(max) {
        return None;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "pixels está en 0..=max, que cabe en u32"
    )]
    Some((pixels as u32).max(1))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sides_are_rounded_and_bounded() {
        assert_eq!(side_pixels(612.0, 1.0, MAX_DIMENSION), Some(612));
        assert_eq!(side_pixels(612.0, 0.5, MAX_DIMENSION), Some(306));
        assert_eq!(side_pixels(100.4, 1.0, MAX_DIMENSION), Some(100));
        assert_eq!(
            side_pixels(0.1, 1.0, MAX_DIMENSION),
            Some(1),
            "at least one pixel"
        );
        assert_eq!(side_pixels(16_384.0, 1.0, MAX_DIMENSION), Some(16_384));
        assert_eq!(side_pixels(16_385.0, 1.0, MAX_DIMENSION), None);
        assert_eq!(side_pixels(16_385.0, 1.0, MAX_PAGE_SIDE), Some(16_385));
        assert_eq!(side_pixels(f64::MAX, 2.0, MAX_PAGE_SIDE), None);
        assert_eq!(side_pixels(f64::NAN, 1.0, MAX_PAGE_SIDE), None);
    }

    #[test]
    fn tiles_cover_the_area_exactly_once() {
        for (width, height, tile) in [(300, 200, 256), (512, 512, 256), (1, 1, 256), (700, 5, 7)] {
            let mut covered = vec![0_u8; (width * height) as usize];
            for rect in PixelRect::tiles(width, height, tile) {
                assert!(rect.fits_in(width, height), "{rect:?}");
                assert!(rect.width <= tile && rect.height <= tile);
                for y in rect.y..rect.y + rect.height {
                    for x in rect.x..rect.x + rect.width {
                        covered[(y * width + x) as usize] += 1;
                    }
                }
            }
            assert!(
                covered.iter().all(|&count| count == 1),
                "{width}x{height}/{tile}"
            );
        }
        assert_eq!(PixelRect::tiles(0, 10, 4).count(), 0);
        assert_eq!(PixelRect::tiles(3, 2, 0).count(), 6, "tile 0 counts as 1");
    }

    #[test]
    fn regions_must_fit_without_overflowing() {
        let rect = PixelRect {
            x: 10,
            y: 20,
            width: 30,
            height: 40,
        };
        assert!(rect.fits_in(40, 60));
        assert!(!rect.fits_in(39, 60));
        assert!(!rect.fits_in(40, 59));
        let huge = PixelRect {
            x: u32::MAX,
            y: 0,
            width: 2,
            height: 1,
        };
        assert!(!huge.fits_in(u32::MAX, 1));
    }
}
