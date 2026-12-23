//! Dibujo del visor: el «papel» de cada página y sus tiles encima, dentro de
//! un `scrollable` del tamaño de toda la maquetación.
//!
//! Solo se crean widgets para lo que está cerca de la vista: con miles de
//! páginas, el árbol de widgets sigue siendo pequeño.

use std::collections::HashMap;
use std::sync::Arc;

use iced::widget::scrollable::{Direction, Scrollbar, Viewport};
use iced::widget::{Stack, container, image, pin, scrollable, sensor, space, text};
use iced::{Background, Border, Color, ContentFit, Element, Length, Shadow, Size, Vector};
use pdfu_app::viewer::{TileKey, Viewer};
use pdfu_render::Pixmap;

/// Identificador del `scrollable` del visor (para desplazarlo).
pub(crate) const VIEWER: &str = "viewer";

/// Fondo alrededor de las páginas.
const DESK: Color = Color::from_rgb(0.32, 0.33, 0.35);

/// Imágenes de los tiles para iced. Un `image::Handle` lleva un id con el
/// que iced reutiliza la textura ya subida a la GPU: hay que crearlo una vez
/// por tile y conservarlo, no rehacerlo en cada `view`.
#[derive(Debug, Default)]
pub(crate) struct TileImages {
    handles: HashMap<TileKey, image::Handle>,
}

impl TileImages {
    /// Crea las imágenes de los tiles nuevos y suelta las de los que el
    /// visor ya desalojó de su caché (o de otro documento).
    pub(crate) fn sync(&mut self, viewer: Option<&Viewer>) {
        let Some(viewer) = viewer else {
            self.handles.clear();
            return;
        };
        let cache = viewer.cache();
        self.handles.retain(|key, _| cache.contains(key));
        for (key, pixmap) in cache.iter() {
            self.handles
                .entry(*key)
                .or_insert_with(|| tile_image(pixmap));
        }
    }

    fn get(&self, key: &TileKey) -> Option<&image::Handle> {
        self.handles.get(key)
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.handles.len()
    }
}

/// Envoltorio para entregar los píxeles a iced sin copiarlos.
struct TilePixels(Arc<Pixmap>);

impl AsRef<[u8]> for TilePixels {
    fn as_ref(&self) -> &[u8] {
        self.0.data()
    }
}

fn tile_image(pixmap: &Arc<Pixmap>) -> image::Handle {
    image::Handle::from_rgba(
        pixmap.width(),
        pixmap.height(),
        bytes::Bytes::from_owner(TilePixels(Arc::clone(pixmap))),
    )
}

/// Vista del documento: páginas cercanas a la vista y tiles visibles.
pub(crate) fn document<'a, Message: Clone + 'a>(
    viewer: &'a Viewer,
    images: &'a TileImages,
    on_scroll: impl Fn(Viewport) -> Message + 'a,
    on_resize: impl Fn(Size) -> Message + 'a,
) -> Element<'a, Message> {
    let layout = viewer.layout();
    let viewport = viewer.viewport();
    let mut layers: Vec<Element<'a, Message>> =
        vec![space().width(layout.width()).height(layout.height()).into()];

    // El papel de las páginas, con media pantalla de margen para que al
    // desplazarse no asome el fondo antes de que llegue el siguiente `view`.
    let near = layout.visible(
        viewport.y - viewport.height / 2.0,
        viewport.y + viewport.height * 1.5,
    );
    for index in near {
        let page = layout.pages()[index];
        let label: Element<'a, Message> = match viewer.page_error(index) {
            Some(error) => text(format!(
                "No se pudo dibujar la página {}: {error}",
                index + 1
            ))
            .size(13)
            .color(Color::from_rgb(0.55, 0.1, 0.1))
            .into(),
            None => space().into(),
        };
        let paper = container(label)
            .padding(12)
            .width(page.width)
            .height(page.height)
            .style(|_| container::Style {
                background: Some(Background::Color(Color::WHITE)),
                border: Border {
                    color: Color::from_rgba(0.0, 0.0, 0.0, 0.35),
                    width: 1.0,
                    radius: 0.0.into(),
                },
                shadow: Shadow {
                    color: Color::from_rgba(0.0, 0.0, 0.0, 0.4),
                    offset: Vector::new(0.0, 2.0),
                    blur_radius: 6.0,
                },
                ..container::Style::default()
            });
        layers.push(pin(paper).x(page.x).y(page.y).into());
    }

    for tile in viewer.placed_tiles() {
        if let Some(handle) = images.get(&tile.key) {
            let picture = image(handle.clone())
                .width(tile.width)
                .height(tile.height)
                .content_fit(ContentFit::Fill);
            layers.push(pin(picture).x(tile.x).y(tile.y).into());
        }
    }

    let content = Stack::with_children(layers)
        .width(layout.width())
        .height(layout.height());
    let scrollbar = Scrollbar::new();
    let scroller = scrollable(content)
        .id(VIEWER)
        .direction(Direction::Both {
            vertical: scrollbar,
            horizontal: scrollbar,
        })
        .width(Length::Fill)
        .height(Length::Fill)
        .on_scroll(on_scroll);
    let desk = container(scroller)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(|_| container::Style {
            background: Some(Background::Color(DESK)),
            ..container::Style::default()
        });
    sensor(desk).on_resize(on_resize).into()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use pdfu_app::{Action, AppState, Effect, load_document};
    use pdfu_render::{HayroRenderer, PageRenderer};

    use super::*;

    #[test]
    fn images_follow_the_viewer_cache() {
        let mut state = AppState::default();
        let _ = state.update(Action::Resized {
            width: 400.0,
            height: 400.0,
        });
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/render.pdf");
        let _ = state.update(Action::OpenRequested(fixture.clone()));
        let effects = state.update(load_document(fixture, None)).into_vec();
        let Some(Effect::Render(tiles)) = effects.into_iter().last() else {
            panic!("expected tiles to render");
        };

        let renderer = HayroRenderer::new();
        let mut images = TileImages::default();
        for job in tiles.jobs().into_iter().take(2) {
            let result = renderer.render(&job.document, &job.request).map(Arc::new);
            let _ = state.update(Action::TileRendered {
                key: job.key,
                result,
            });
        }
        images.sync(state.viewer());
        assert_eq!(images.len(), 2);
        let first = images.get(&tiles.tiles[0]).cloned();
        images.sync(state.viewer());
        assert_eq!(
            images.get(&tiles.tiles[0]).cloned(),
            first,
            "handles are kept"
        );

        images.sync(None);
        assert_eq!(images.len(), 0);
    }
}
