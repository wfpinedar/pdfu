//! Visor de páginas: maquetación continua, zoom, navegación y qué tiles
//! dibujar, sin hilos ni interfaz.
//!
//! El shell informa de lo que ve el usuario (desplazamiento, tamaño de la
//! ventana, escala de pantalla) y recibe, como [`Effect`](crate::Effect), qué tiles
//! renderizar y adónde desplazarse. Los tiles dibujados vuelven con
//! [`Action::TileRendered`](crate::Action::TileRendered) y se guardan en una
//! [`TileCache`]; [`Viewer::placed_tiles`] dice dónde va cada uno. Ver el
//! ADR 0011.
//!
//! Unidades: la maquetación y el desplazamiento van en píxeles **lógicos**
//! (los de la interfaz); los tiles, en píxeles **físicos** de la página a la
//! escala de render (`zoom × 96/72 × escala de pantalla`), para que se vean nítidos.

pub mod cache;
pub mod layout;

use std::collections::BTreeMap;
use std::sync::Arc;

use pdfu_document::Document;
use pdfu_render::{PageIndex, PixelRect, Pixmap, RenderRequest, page_pixel_size};

pub use cache::{DEFAULT_BUDGET, TileCache};
pub use layout::{Layout, MARGIN, PageBox, PageSizes, ZOOM_STEPS, Zoom};

/// Lado de los tiles, en píxeles físicos. 512² RGBA = 1 MiB.
pub const TILE_SIZE: u32 = 512;
/// Trabajos que se piden de una vez: los visibles y parte de la precarga.
/// Al terminarlos se pide el resto.
pub const MAX_JOBS: usize = 96;

/// Identifica un tile: documento, página, escala y región.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TileKey {
    /// Número de documento abierto (cambia al abrir otro).
    pub document: u64,
    /// Página (desde 0).
    pub page: u32,
    /// Escala de render (`f32::to_bits`, para poder usarla de clave).
    pub scale: u32,
    /// Región en píxeles de la página a esa escala.
    pub rect: PixelRect,
}

impl TileKey {
    /// Escala de render.
    pub fn scale(&self) -> f32 {
        f32::from_bits(self.scale)
    }

    /// Petición para el renderizador.
    pub fn request(&self) -> RenderRequest {
        RenderRequest::new(PageIndex(self.page), self.scale()).with_region(self.rect)
    }
}

/// Parte del contenido que se ve, en píxeles lógicos.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Viewport {
    /// Desplazamiento horizontal.
    pub x: f32,
    /// Desplazamiento vertical.
    pub y: f32,
    /// Ancho de la ventana.
    pub width: f32,
    /// Alto de la ventana.
    pub height: f32,
}

/// Un tile dibujado y su lugar en el contenido, en píxeles lógicos.
#[derive(Debug, Clone)]
pub struct PlacedTile {
    /// Clave del tile.
    pub key: TileKey,
    /// Píxeles.
    pub pixmap: Arc<Pixmap>,
    /// Borde izquierdo.
    pub x: f32,
    /// Borde superior.
    pub y: f32,
    /// Ancho.
    pub width: f32,
    /// Alto.
    pub height: f32,
}

/// Saltos de página.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Navigation {
    /// Primera página.
    First,
    /// Última página.
    Last,
    /// Página siguiente.
    Next,
    /// Página anterior.
    Previous,
}

/// Lo que el visor pide al shell tras un cambio.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ViewerEffects {
    /// Nueva lista de tiles por dibujar, en orden de prioridad, si cambió.
    pub render: Option<Vec<TileKey>>,
    /// Desplazamiento que hay que aplicar a la vista, si cambió.
    pub scroll_to: Option<(f32, f32)>,
}

/// Estado del visor de un documento.
#[derive(Debug)]
pub struct Viewer {
    id: u64,
    document: Document,
    sizes: PageSizes,
    zoom: Zoom,
    scale_factor: f32,
    viewport: Viewport,
    layout: Layout,
    cache: TileCache,
    /// Páginas que el motor no pudo dibujar, con la causa.
    failed: BTreeMap<usize, String>,
    /// Última lista de tiles pedida, menos los que ya llegaron.
    planned: Vec<TileKey>,
    /// Página elegida con un salto y desplazamiento al que llevó: mientras
    /// no se mueva la vista, es la página actual.
    jump: Option<(usize, f32)>,
    notice: Option<String>,
}

impl Viewer {
    /// Visor de `document` (número `id`) en una ventana de `width × height`
    /// píxeles lógicos, ajustado al ancho.
    pub fn new(
        id: u64,
        document: Document,
        (width, height): (f32, f32),
        scale_factor: f32,
    ) -> Self {
        let sizes = PageSizes::of(&document);
        let scale_factor = sane_scale_factor(scale_factor);
        let zoom = Zoom::FitWidth;
        let factor = sizes.factor(zoom, (width, height), scale_factor);
        let layout = Layout::new(&document, &sizes, factor, scale_factor, width);
        Self {
            id,
            document,
            sizes,
            zoom,
            scale_factor,
            viewport: Viewport {
                x: 0.0,
                y: 0.0,
                width,
                height,
            },
            layout,
            cache: TileCache::new(DEFAULT_BUDGET),
            failed: BTreeMap::new(),
            planned: Vec::new(),
            jump: None,
            notice: None,
        }
    }

    /// Número del documento (el de sus [`TileKey`]).
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Documento mostrado.
    pub fn document(&self) -> &Document {
        &self.document
    }

    /// Maquetación actual.
    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    /// Parte visible.
    pub fn viewport(&self) -> Viewport {
        self.viewport
    }

    /// Modo de zoom elegido.
    pub fn zoom(&self) -> Zoom {
        self.zoom
    }

    /// Tiles dibujados.
    pub fn cache(&self) -> &TileCache {
        &self.cache
    }

    /// Causa por la que no se pudo dibujar la página `index`, si falló.
    pub fn page_error(&self, index: usize) -> Option<&str> {
        self.failed.get(&index).map(String::as_str)
    }

    /// Aviso para el usuario (p. ej., una página que no existe).
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// Tiles pedidos que aún no llegaron.
    pub fn planned(&self) -> &[TileKey] {
        &self.planned
    }

    /// Página actual: la que más se ve (la primera, si empatan), o la del
    /// último salto mientras la vista no se mueva. `None` sin páginas.
    pub fn current_page(&self) -> Option<usize> {
        if let Some((page, y)) = self.jump
            && (self.viewport.y - y).abs() < 0.5
        {
            return Some(page);
        }
        let top = self.viewport.y;
        let bottom = top + self.viewport.height;
        let pages = self.layout.pages();
        self.layout
            .visible(top, bottom)
            .map(|index| {
                let page = &pages[index];
                (index, page.bottom().min(bottom) - page.y.max(top))
            })
            .fold(
                None,
                |best: Option<(usize, f32)>, (index, seen)| match best {
                    Some((_, most)) if most >= seen => best,
                    _ => Some((index, seen)),
                },
            )
            .map(|(index, _)| index)
            .or_else(|| self.layout.page_at(top + self.viewport.height / 2.0))
    }

    /// Indicador de página: «4 de 120», o «iv (4 de 120)» si la página
    /// tiene una etiqueta distinta de su número.
    pub fn page_indicator(&self) -> String {
        let count = self.layout.pages().len();
        let Some(index) = self.current_page() else {
            return "0 de 0".to_owned();
        };
        let number = index + 1;
        match self.document.page_label(index) {
            Some(label) if label != number.to_string() && !label.is_empty() => {
                format!("{label} ({number} de {count})")
            }
            _ => format!("{number} de {count}"),
        }
    }

    /// La vista se desplazó a `(x, y)`.
    pub fn scrolled(&mut self, x: f32, y: f32) -> ViewerEffects {
        self.viewport.x = x;
        self.viewport.y = y;
        self.plan()
    }

    /// La ventana cambió de tamaño. Se conserva el punto del documento que
    /// estaba arriba en el centro.
    pub fn resized(&mut self, width: f32, height: f32) -> ViewerEffects {
        self.relayout((0.5, 0.0), |viewer| {
            viewer.viewport.width = width;
            viewer.viewport.height = height;
        })
    }

    /// Cambió la escala de pantalla (píxeles físicos por lógico).
    pub fn rescaled(&mut self, scale_factor: f32) -> ViewerEffects {
        let scale_factor = sane_scale_factor(scale_factor);
        self.relayout((0.5, 0.5), |viewer| viewer.scale_factor = scale_factor)
    }

    /// Cambia el modo de zoom, conservando el punto del centro de la vista.
    pub fn set_zoom(&mut self, zoom: Zoom) -> ViewerEffects {
        self.relayout((0.5, 0.5), |viewer| viewer.zoom = zoom)
    }

    /// Siguiente nivel de [`ZOOM_STEPS`] por encima del actual.
    pub fn zoom_in(&mut self) -> ViewerEffects {
        let factor = self.layout.factor();
        let max = self.sizes.max_zoom(self.scale_factor);
        let next = ZOOM_STEPS
            .iter()
            .copied()
            .find(|step| *step > factor * 1.001)
            .unwrap_or(max)
            .min(max);
        self.set_zoom(Zoom::Factor(next))
    }

    /// Nivel de [`ZOOM_STEPS`] anterior al actual.
    pub fn zoom_out(&mut self) -> ViewerEffects {
        let factor = self.layout.factor();
        let previous = ZOOM_STEPS
            .iter()
            .rev()
            .copied()
            .find(|step| *step < factor * 0.999)
            .unwrap_or(layout::MIN_ZOOM);
        self.set_zoom(Zoom::Factor(previous))
    }

    /// Salta a otra página.
    pub fn navigate(&mut self, navigation: Navigation) -> ViewerEffects {
        let count = self.layout.pages().len();
        let current = self.current_page().unwrap_or(0);
        let target = match navigation {
            Navigation::First => 0,
            Navigation::Last => count.saturating_sub(1),
            Navigation::Next => (current + 1).min(count.saturating_sub(1)),
            Navigation::Previous => current.saturating_sub(1),
        };
        self.go_to(target)
    }

    /// Salta a la página que el usuario escribió: primero se busca por
    /// etiqueta («iv», «A-3»), luego por número (desde 1).
    pub fn go_to_text(&mut self, text: &str) -> ViewerEffects {
        let text = text.trim();
        let count = self.layout.pages().len();
        let by_label = || {
            let labels = || (0..count).map(|index| (index, self.document.page_label(index)));
            labels()
                .find(|(_, label)| label.as_deref() == Some(text))
                .or_else(|| {
                    labels().find(|(_, label)| {
                        label
                            .as_deref()
                            .is_some_and(|label| label.eq_ignore_ascii_case(text))
                    })
                })
                .map(|(index, _)| index)
        };
        let by_number = || {
            text.parse::<usize>()
                .ok()
                .filter(|number| (1..=count).contains(number))
                .map(|number| number - 1)
        };
        if text.is_empty() {
            return ViewerEffects::default();
        }
        if let Some(index) = by_label().or_else(by_number) {
            self.go_to(index)
        } else {
            self.notice = Some(format!("No existe la página «{text}»."));
            ViewerEffects::default()
        }
    }

    /// Lleva el borde superior de la página `index` arriba de la vista.
    pub fn go_to(&mut self, index: usize) -> ViewerEffects {
        self.notice = None;
        let Some(page) = self.layout.page(index) else {
            return ViewerEffects::default();
        };
        let y = (page.y - MARGIN).clamp(0.0, self.max_scroll().1);
        self.jump = Some((index, y));
        let mut effects = self.scroll_effect(self.viewport.x, y);
        effects.render = self.plan().render;
        effects
    }

    /// Llegó un tile pedido.
    pub fn tile_rendered(
        &mut self,
        key: TileKey,
        result: Result<Arc<Pixmap>, pdfu_render::RenderError>,
    ) -> ViewerEffects {
        if key.document != self.id {
            return ViewerEffects::default();
        }
        self.planned.retain(|planned| *planned != key);
        match result {
            Ok(pixmap) => {
                self.cache.insert(key, pixmap);
                if self.planned.is_empty() {
                    // Lo pedido ya está: puede quedar precarga por pedir.
                    self.plan()
                } else {
                    ViewerEffects::default()
                }
            }
            Err(error) => {
                let page = usize::try_from(key.page).unwrap_or(usize::MAX);
                self.failed.entry(page).or_insert_with(|| error.to_string());
                self.cache.retain(|cached| cached.page != key.page);
                // Fuera los tiles pendientes de esa página.
                self.plan()
            }
        }
    }

    /// Recalcula la maquetación tras `change`, conservando el punto del
    /// documento que estaba en la fracción `anchor` de la vista.
    fn relayout(&mut self, anchor: (f32, f32), change: impl FnOnce(&mut Self)) -> ViewerEffects {
        let point = self.document_point(anchor);
        change(self);
        let factor = self.sizes.factor(
            self.zoom,
            (self.viewport.width, self.viewport.height),
            self.scale_factor,
        );
        self.layout = Layout::new(
            &self.document,
            &self.sizes,
            factor,
            self.scale_factor,
            self.viewport.width,
        );
        let (x, y) = match point {
            Some((index, fx, fy)) => {
                let page = &self.layout.pages()[index];
                (
                    page.x + fx * page.width - anchor.0 * self.viewport.width,
                    page.y + fy * page.height - anchor.1 * self.viewport.height,
                )
            }
            None => (self.viewport.x, self.viewport.y),
        };
        let mut effects = self.scroll_effect(x, y);
        effects.render = self.plan().render;
        effects
    }

    /// Página bajo la fracción `anchor` de la vista y posición relativa del
    /// punto dentro de ella.
    fn document_point(&self, (ax, ay): (f32, f32)) -> Option<(usize, f32, f32)> {
        let x = self.viewport.x + ax * self.viewport.width;
        let y = self.viewport.y + ay * self.viewport.height;
        let index = self.layout.page_at(y)?;
        let page = &self.layout.pages()[index];
        let relative = |offset: f32, size: f32| if size > 0.0 { offset / size } else { 0.0 };
        Some((
            index,
            relative(x - page.x, page.width),
            relative(y - page.y, page.height),
        ))
    }

    fn max_scroll(&self) -> (f32, f32) {
        (
            (self.layout.width() - self.viewport.width).max(0.0),
            (self.layout.height() - self.viewport.height).max(0.0),
        )
    }

    /// Mueve la vista (acotada al contenido) y pide al shell que la siga si
    /// cambió.
    fn scroll_effect(&mut self, x: f32, y: f32) -> ViewerEffects {
        let (max_x, max_y) = self.max_scroll();
        let x = if x.is_finite() {
            x.clamp(0.0, max_x)
        } else {
            0.0
        };
        let y = if y.is_finite() {
            y.clamp(0.0, max_y)
        } else {
            0.0
        };
        let moved = (x, y) != (self.viewport.x, self.viewport.y);
        self.viewport.x = x;
        self.viewport.y = y;
        ViewerEffects {
            render: None,
            scroll_to: moved.then_some((x, y)),
        }
    }

    /// Calcula qué tiles hacen falta y, si la lista cambió, la devuelve.
    fn plan(&mut self) -> ViewerEffects {
        let viewport = self.viewport;
        let mut wanted = Vec::new();
        if viewport.width > 0.0 && viewport.height > 0.0 {
            let visible = self.tiles_in(
                viewport.x,
                viewport.x + viewport.width,
                viewport.y,
                viewport.y + viewport.height,
            );
            for key in &visible {
                self.cache.touch(key);
            }
            // Precarga: media pantalla arriba y una abajo, con algo de margen
            // a los lados.
            let prefetch = self.tiles_in(
                viewport.x - viewport.width / 2.0,
                viewport.x + viewport.width * 1.5,
                viewport.y - viewport.height / 2.0,
                viewport.y + viewport.height * 2.0,
            );
            let missing = |key: &TileKey| !self.cache.contains(key);
            wanted.extend(visible.iter().copied().filter(missing));
            let budget = MAX_JOBS.max(wanted.len());
            wanted.extend(
                prefetch
                    .into_iter()
                    .filter(|key| missing(key) && !visible.contains(key))
                    .take(budget - wanted.len()),
            );
        }
        if wanted == self.planned {
            return ViewerEffects::default();
        }
        self.planned.clone_from(&wanted);
        ViewerEffects {
            render: Some(wanted),
            scroll_to: None,
        }
    }

    /// Tiles a la escala actual que tocan el rectángulo dado (en píxeles
    /// lógicos del contenido), de las páginas que no fallaron, ordenados por
    /// cercanía al centro de la vista.
    fn tiles_in(&self, left: f32, right: f32, top: f32, bottom: f32) -> Vec<TileKey> {
        let scale = self.layout.render_scale().to_bits();
        let factor = self.layout.scale_factor();
        let center = (
            self.viewport.x + self.viewport.width / 2.0,
            self.viewport.y + self.viewport.height / 2.0,
        );
        let mut tiles: Vec<(f32, TileKey)> = Vec::new();
        for index in self.layout.visible(top, bottom) {
            if self.failed.contains_key(&index) {
                continue;
            }
            let page = &self.layout.pages()[index];
            let (width, height) = page.pixels;
            let Some((columns, rows)) = tile_span(page, (left, right, top, bottom), factor) else {
                continue;
            };
            let page_number = u32::try_from(index).unwrap_or(u32::MAX);
            for row in rows {
                for column in columns.clone() {
                    let x = column * TILE_SIZE;
                    let y = row * TILE_SIZE;
                    let rect = PixelRect {
                        x,
                        y,
                        width: TILE_SIZE.min(width - x),
                        height: TILE_SIZE.min(height - y),
                    };
                    #[expect(clippy::cast_precision_loss, reason = "píxeles de una página")]
                    let tile_center = (
                        page.x + (x as f32 + rect.width as f32 / 2.0) / factor,
                        page.y + (y as f32 + rect.height as f32 / 2.0) / factor,
                    );
                    let distance =
                        (tile_center.0 - center.0).powi(2) + (tile_center.1 - center.1).powi(2);
                    tiles.push((
                        distance,
                        TileKey {
                            document: self.id,
                            page: page_number,
                            scale,
                            rect,
                        },
                    ));
                }
            }
        }
        tiles.sort_by(|a, b| a.0.total_cmp(&b.0));
        tiles.into_iter().map(|(_, key)| key).collect()
    }

    /// Tiles que hay que dibujar ahora, de abajo arriba. En cada página
    /// visible van primero los de otras escalas (zoom anterior), si a la
    /// actual aún falta alguno, y encima los de la escala actual.
    pub fn placed_tiles(&self) -> Vec<PlacedTile> {
        let viewport = self.viewport;
        let (left, right) = (viewport.x, viewport.x + viewport.width);
        let (top, bottom) = (viewport.y, viewport.y + viewport.height);
        let current: Vec<TileKey> = self.tiles_in(left, right, top, bottom);
        let complete = |index: usize| {
            current
                .iter()
                .filter(|key| key.page as usize == index)
                .all(|key| self.cache.contains(key))
        };
        let mut placed = Vec::new();
        for index in self.layout.visible(top, bottom) {
            if complete(index) {
                continue;
            }
            let page = &self.layout.pages()[index];
            let scale = self.layout.render_scale();
            let mut old: Vec<PlacedTile> = self
                .cache
                .iter()
                .filter(|(key, _)| {
                    key.document == self.id
                        && key.page as usize == index
                        && key.scale != scale.to_bits()
                })
                .filter_map(|(key, pixmap)| self.place(page, *key, pixmap))
                .filter(|tile| {
                    tile.x < right
                        && tile.x + tile.width > left
                        && tile.y < bottom
                        && tile.y + tile.height > top
                })
                .collect();
            // Los más parecidos a la escala actual, encima.
            old.sort_by(|a, b| {
                let distance = |tile: &PlacedTile| (tile.key.scale() - scale).abs();
                distance(b).total_cmp(&distance(a))
            });
            placed.extend(old);
        }
        for key in current {
            if let Some(pixmap) = self.cache.get(&key) {
                let page = &self.layout.pages()[key.page as usize];
                placed.extend(self.place(page, key, pixmap));
            }
        }
        placed
    }

    /// Lugar de un tile de `page` dibujado a cualquier escala.
    fn place(&self, page: &PageBox, key: TileKey, pixmap: &Arc<Pixmap>) -> Option<PlacedTile> {
        let (width, height) = if key.scale == self.layout.render_scale().to_bits() {
            page.pixels
        } else {
            page_pixel_size(&self.document, PageIndex(key.page), key.scale()).ok()?
        };
        #[expect(clippy::cast_precision_loss, reason = "píxeles de una página")]
        let (sx, sy) = (page.width / width as f32, page.height / height as f32);
        #[expect(clippy::cast_precision_loss, reason = "píxeles de una página")]
        Some(PlacedTile {
            key,
            pixmap: Arc::clone(pixmap),
            x: page.x + key.rect.x as f32 * sx,
            y: page.y + key.rect.y as f32 * sy,
            width: key.rect.width as f32 * sx,
            height: key.rect.height as f32 * sy,
        })
    }
}

/// Columnas y filas de tiles de `page` que tocan el rectángulo lógico dado.
fn tile_span(
    page: &PageBox,
    (left, right, top, bottom): (f32, f32, f32, f32),
    factor: f32,
) -> Option<(std::ops::Range<u32>, std::ops::Range<u32>)> {
    let span = |from: f32, to: f32, origin: f32, pixels: u32| {
        #[expect(clippy::cast_precision_loss, reason = "píxeles de una página")]
        let to_pixel = |value: f32| ((value - origin) * factor).clamp(0.0, pixels as f32);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "acotado a la página"
        )]
        let (start, end) = (to_pixel(from).floor() as u32, to_pixel(to).ceil() as u32);
        (start < end).then(|| start / TILE_SIZE..end.div_ceil(TILE_SIZE))
    };
    let columns = span(left, right, page.x, page.pixels.0)?;
    let rows = span(top, bottom, page.y, page.pixels.1)?;
    Some((columns, rows))
}

/// Escala de pantalla utilizable: finita y entre 0,25 y 8.
fn sane_scale_factor(scale_factor: f32) -> f32 {
    if scale_factor.is_finite() {
        scale_factor.clamp(0.25, 8.0)
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests;
