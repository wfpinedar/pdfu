#![allow(
    clippy::float_cmp,
    reason = "posiciones en la rejilla de píxeles y factores copiados tal cual: exactos en f32 (allow y no expect: clippy 1.92 avisa y versiones posteriores no)"
)]

use std::collections::HashSet;

use pdfu_render::RenderError;

use super::layout::{MAX_ZOOM, PIXELS_PER_POINT};
use super::*;

fn document(name: &str) -> Document {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name);
    Document::open(path).unwrap()
}

/// Lo que devolvería el renderizador: un tile gris del tamaño pedido.
fn rendered(key: TileKey) -> Result<Arc<Pixmap>, RenderError> {
    Pixmap::filled(key.rect.width, key.rect.height, [128, 128, 128, 255]).map(Arc::new)
}

/// Dibuja todo lo pedido hasta que el visor no pida más; devuelve cuántos
/// tiles dibujó.
fn render_everything(viewer: &mut Viewer, mut tiles: Vec<TileKey>) -> usize {
    let mut count = 0;
    while let Some(key) = tiles.pop() {
        count += 1;
        if let Some(more) = viewer.tile_rendered(key, rendered(key)).render {
            tiles = more;
        }
    }
    count
}

fn viewer(name: &str, size: (f32, f32), scale_factor: f32) -> Viewer {
    Viewer::new(7, document(name), size, scale_factor)
}

#[test]
fn opens_fitting_the_widest_page() {
    let viewer = viewer("render.pdf", (1000.0, 700.0), 1.0);
    let widest = viewer.layout().pages()[4];
    assert_eq!(widest.x, MARGIN);
    assert!((widest.width - (1000.0 - 2.0 * MARGIN)).abs() <= 1.0);
    assert_eq!(viewer.zoom(), Zoom::FitWidth);
    assert_eq!(viewer.current_page(), Some(0));
    assert_eq!(viewer.page_indicator(), "1 de 5");
}

#[test]
fn plans_visible_tiles_first_from_the_center() {
    let mut viewer = viewer("minimal.pdf", (800.0, 600.0), 2.0);
    let _ = viewer.set_zoom(Zoom::Factor(2.0));
    let tiles = viewer.scrolled(0.0, 0.0).render.unwrap();

    // 612 × 792 pt al 200 % en HiDPI ×2: 3264 × 4224 px, 7 × 9 tiles.
    let page = viewer.layout().pages()[0];
    assert_eq!(page.pixels, (3264, 4224));
    let unique: HashSet<_> = tiles.iter().collect();
    assert_eq!(unique.len(), tiles.len(), "no duplicates");
    assert!(tiles.len() <= MAX_JOBS);
    for key in &tiles {
        assert_eq!(key.document, 7);
        assert_eq!(key.scale(), viewer.layout().render_scale());
        assert!(key.rect.fits_in(page.pixels.0, page.pixels.1));
        assert_eq!((key.rect.x % TILE_SIZE, key.rect.y % TILE_SIZE), (0, 0));
    }
    // La vista (800 × 600 lógicos = 1600 × 1200 físicos, desde el margen)
    // cubre las columnas 0-3 y las filas 0-2: 12 tiles, los primeros.
    let visible = 12;
    assert!(
        tiles[..visible]
            .iter()
            .all(|key| key.rect.x < 1600 && key.rect.y < 1200)
    );
    assert!(
        tiles[visible..]
            .iter()
            .all(|key| key.rect.x >= 2048 || key.rect.y >= 1536)
    );
    // El primero es el más cercano al centro de la vista (400, 300).
    assert_eq!((tiles[0].rect.x, tiles[0].rect.y), (512, 512));

    // Sin cambios en la vista, no se vuelve a pedir nada.
    assert_eq!(viewer.scrolled(0.0, 0.0), ViewerEffects::default());
}

#[test]
fn rendered_tiles_are_placed_on_their_page() {
    let mut viewer = viewer("render.pdf", (400.0, 400.0), 1.0);
    let tiles = viewer.scrolled(0.0, 0.0).render.unwrap();
    assert_eq!(tiles.len(), 5, "every page is a single tile at this zoom");
    let first = tiles.iter().copied().find(|key| key.page == 0).unwrap();
    assert!(
        viewer
            .tile_rendered(first, rendered(first))
            .render
            .is_none()
    );

    let placed = viewer.placed_tiles();
    assert_eq!(placed.len(), 1);
    let page = viewer.layout().pages()[0];
    assert_eq!(placed[0].key, first);
    assert_eq!((placed[0].x, placed[0].y), (page.x, page.y));
    assert_eq!(
        (placed[0].width, placed[0].height),
        (page.width, page.height)
    );
    assert_eq!(viewer.planned().len(), 4);
}

#[test]
fn finishing_the_plan_asks_for_the_rest_of_the_prefetch() {
    // 35 tiles visibles y 100 con la precarga: más de MAX_JOBS.
    let mut viewer = viewer("page-labels.pdf", (1600.0, 1200.0), 2.0);
    let _ = viewer.set_zoom(Zoom::Factor(4.0));
    let first = viewer.scrolled(0.0, 0.0).render.unwrap();
    assert_eq!(first.len(), MAX_JOBS);
    let drawn = render_everything(&mut viewer, first);
    assert!(drawn > MAX_JOBS, "{drawn}");
    assert_eq!(viewer.planned(), []);
    // Ya está todo: desplazarse un poco no pide nada.
    assert_eq!(viewer.scrolled(0.0, 10.0).render, None);
}

#[test]
fn failed_pages_stop_being_requested() {
    let mut viewer = viewer("render.pdf", (400.0, 400.0), 1.0);
    let tiles = viewer.scrolled(0.0, 0.0).render.unwrap();
    let broken = tiles.iter().copied().find(|key| key.page == 1).unwrap();

    let effects = viewer.tile_rendered(broken, Err(RenderError::Engine("roto".to_owned())));

    assert_eq!(viewer.page_error(1), Some("rendering engine: roto"));
    // Los demás ya estaban pedidos: no hay lista nueva.
    assert_eq!(effects, ViewerEffects::default());
    assert_eq!(viewer.planned().len(), 4);
    assert!(viewer.planned().iter().all(|key| key.page != 1));
    // Al acercar, la página sigue marcada.
    let zoomed = viewer.zoom_in().render.unwrap();
    assert!(zoomed.iter().all(|key| key.page != 1));
}

#[test]
fn results_of_other_documents_are_ignored() {
    let mut viewer = viewer("render.pdf", (400.0, 400.0), 1.0);
    let mut key = viewer.scrolled(0.0, 0.0).render.unwrap()[0];
    key.document = 6;
    assert_eq!(
        viewer.tile_rendered(key, rendered(key)),
        ViewerEffects::default()
    );
    assert!(viewer.cache().is_empty());
    assert_eq!(viewer.planned().len(), 5);
}

#[test]
fn zooming_keeps_the_point_under_the_center() {
    let mut viewer = viewer("page-labels.pdf", (800.0, 600.0), 1.0);
    let _ = viewer.set_zoom(Zoom::Factor(1.0));
    let _ = viewer.scrolled(0.0, 5000.0);
    let before = viewer.document_point((0.5, 0.5)).unwrap();

    let effects = viewer.set_zoom(Zoom::Factor(3.0));

    let after = viewer.document_point((0.5, 0.5)).unwrap();
    assert_eq!(before.0, after.0);
    assert!((before.1 - after.1).abs() < 0.01 && (before.2 - after.2).abs() < 0.01);
    let (x, y) = effects.scroll_to.unwrap();
    assert_eq!((x, y), (viewer.viewport().x, viewer.viewport().y));
    assert!(x > 0.0, "wider than the window: centered horizontally");
}

#[test]
fn zoom_steps_and_limits() {
    let mut viewer = viewer("minimal.pdf", (800.0, 600.0), 1.0);
    let _ = viewer.set_zoom(Zoom::Factor(1.0));
    let _ = viewer.zoom_in();
    assert_eq!(viewer.layout().factor(), 1.1);
    let _ = viewer.zoom_out();
    let _ = viewer.zoom_out();
    assert_eq!(viewer.layout().factor(), 0.9);
    // Desde un zoom de ajuste intermedio, al siguiente nivel.
    let _ = viewer.set_zoom(Zoom::Factor(1.3));
    let _ = viewer.zoom_in();
    assert_eq!(viewer.layout().factor(), 1.5);
    let _ = viewer.set_zoom(Zoom::Factor(MAX_ZOOM));
    let _ = viewer.zoom_in();
    assert_eq!(viewer.layout().factor(), MAX_ZOOM);
    let _ = viewer.set_zoom(Zoom::Factor(0.1));
    let _ = viewer.zoom_out();
    assert_eq!(viewer.layout().factor(), 0.1);
}

#[test]
fn going_to_a_page_by_label_or_number() {
    let mut viewer = viewer("page-labels.pdf", (800.0, 600.0), 1.0);

    let effects = viewer.go_to_text("Cap. 6");
    let page = viewer.layout().pages()[3];
    assert_eq!(effects.scroll_to, Some((0.0, page.y - MARGIN)));
    assert_eq!(viewer.current_page(), Some(3));
    assert_eq!(viewer.page_indicator(), "Cap. 6 (4 de 36)");
    assert!(effects.render.is_some());

    // Una etiqueta gana a un número: «1» es la etiqueta de la página 35.
    let _ = viewer.go_to_text(" 1 ");
    assert_eq!(viewer.current_page(), Some(34));
    assert_eq!(viewer.page_indicator(), "1 (35 de 36)");
    // Sin etiqueta «2», es la segunda página.
    let _ = viewer.go_to_text("2");
    assert_eq!(viewer.current_page(), Some(1));
    // Mayúsculas indiferentes, si no hay coincidencia exacta.
    let _ = viewer.go_to_text("portada");
    assert_eq!(viewer.current_page(), Some(32));

    assert_eq!(viewer.go_to_text("99"), ViewerEffects::default());
    assert_eq!(viewer.notice(), Some("No existe la página «99»."));
    assert_eq!(viewer.current_page(), Some(32));
    let _ = viewer.navigate(Navigation::Next);
    assert_eq!(viewer.notice(), None);
    assert_eq!(viewer.current_page(), Some(33));
}

#[test]
fn navigation_moves_between_pages() {
    let mut viewer = viewer("page-labels.pdf", (800.0, 600.0), 1.0);
    let _ = viewer.navigate(Navigation::Previous);
    assert_eq!(viewer.current_page(), Some(0));
    let _ = viewer.navigate(Navigation::Next);
    assert_eq!(viewer.current_page(), Some(1));
    let effects = viewer.navigate(Navigation::Last);
    assert_eq!(viewer.current_page(), Some(35));
    let last = viewer.layout().pages()[35];
    assert_eq!(effects.scroll_to, Some((0.0, last.y - MARGIN)));
    let _ = viewer.navigate(Navigation::Next);
    assert_eq!(viewer.current_page(), Some(35));
    let _ = viewer.navigate(Navigation::First);
    assert_eq!(viewer.viewport().y, 0.0);

    // Al desplazarse a mano manda lo que se ve.
    let page = viewer.layout().pages()[10];
    let _ = viewer.scrolled(0.0, page.y);
    assert_eq!(viewer.current_page(), Some(10));

    // En una ventana más alta que la última página, esta no llega arriba:
    // la vista se queda al final y la página sigue siendo la actual.
    let mut tall = self::viewer("page-labels.pdf", (800.0, 3000.0), 1.0);
    let effects = tall.navigate(Navigation::Last);
    assert_eq!(
        effects.scroll_to,
        Some((0.0, tall.layout().height() - 3000.0))
    );
    assert_eq!(tall.current_page(), Some(35));
}

#[test]
fn old_tiles_stand_in_until_the_new_zoom_arrives() {
    let mut viewer = viewer("render.pdf", (600.0, 400.0), 1.0);
    let tiles = viewer.scrolled(0.0, 0.0).render.unwrap();
    let _ = render_everything(&mut viewer, tiles);
    let old_scale = viewer.layout().render_scale();
    assert!(
        viewer
            .placed_tiles()
            .iter()
            .all(|tile| tile.key.scale == old_scale.to_bits())
    );

    let new = viewer.zoom_in().render.unwrap();
    let new_scale = viewer.layout().render_scale();
    assert!(new_scale > old_scale);
    let placed = viewer.placed_tiles();
    assert!(!placed.is_empty());
    assert!(
        placed
            .iter()
            .all(|tile| tile.key.scale == old_scale.to_bits())
    );
    // Escalados a la página nueva.
    let page = viewer.layout().pages()[placed[0].key.page as usize];
    assert!((placed[0].width - page.width).abs() < 0.01);

    // Llega un tile nuevo: va encima de los viejos.
    let fresh = new[0];
    let _ = viewer.tile_rendered(fresh, rendered(fresh));
    let placed = viewer.placed_tiles();
    assert_eq!(placed.last().unwrap().key, fresh);
    // Cuando la página está completa a la escala nueva, los viejos sobran.
    let _ = render_everything(&mut viewer, new);
    assert!(
        viewer
            .placed_tiles()
            .iter()
            .all(|tile| tile.key.scale == new_scale.to_bits())
    );
}

#[test]
fn tiles_cover_the_view_exactly_when_zoomed_in() {
    let mut viewer = viewer("minimal.pdf", (900.0, 700.0), 1.5);
    let _ = viewer.set_zoom(Zoom::Factor(8.0));
    let page = viewer.layout().pages()[0];
    let _ = viewer.scrolled(1234.5, 2345.25);
    let tiles = viewer.plan_all();
    let _ = render_everything(&mut viewer, tiles);

    let placed = viewer.placed_tiles();
    let viewport = viewer.viewport();
    // Cada píxel lógico de la vista que cae en la página está cubierto
    // por algún tile.
    for step_x in 0..30_u8 {
        for step_y in 0..30_u8 {
            let x = viewport.x + f32::from(step_x) * viewport.width / 29.0;
            let y = viewport.y + f32::from(step_y) * viewport.height / 29.0;
            if x < page.x || y < page.y || x >= page.x + page.width || y >= page.bottom() {
                continue;
            }
            assert!(
                placed.iter().any(|tile| x >= tile.x
                    && x <= tile.x + tile.width
                    && y >= tile.y
                    && y <= tile.y + tile.height),
                "({x}, {y}) uncovered"
            );
        }
    }
    assert_eq!(viewer.layout().render_scale(), 8.0 * PIXELS_PER_POINT * 1.5);
}

#[test]
fn hidpi_changes_rerender_at_the_new_scale() {
    let mut viewer = viewer("render.pdf", (600.0, 400.0), 1.0);
    let _ = viewer.scrolled(0.0, 0.0);
    let before = viewer.layout().pages()[0];
    let effects = viewer.rescaled(2.0);
    let after = viewer.layout().pages()[0];
    assert!(after.pixels.0.abs_diff(before.pixels.0 * 2) <= 1);
    assert!(
        (after.width - before.width).abs() <= 0.5,
        "same logical size"
    );
    assert!(
        effects
            .render
            .unwrap()
            .iter()
            .all(|key| key.scale == after_scale(&viewer).to_bits())
    );
    // Una escala absurda no rompe nada.
    let _ = viewer.rescaled(f32::NAN);
    assert_eq!(viewer.layout().scale_factor(), 1.0);
}

fn after_scale(viewer: &Viewer) -> f32 {
    viewer.layout().render_scale()
}

#[test]
fn resizing_refits_and_keeps_the_top_of_the_view() {
    let mut viewer = viewer("page-labels.pdf", (800.0, 600.0), 1.0);
    let page = viewer.layout().pages()[5];
    let _ = viewer.scrolled(0.0, page.y);
    let effects = viewer.resized(400.0, 600.0);
    let page = viewer.layout().pages()[5];
    assert!(
        (page.width - (400.0 - 2.0 * MARGIN)).abs() <= 1.0,
        "fit width"
    );
    assert_eq!(viewer.current_page(), Some(5));
    assert!((effects.scroll_to.unwrap().1 - page.y).abs() < 1.0);
}

#[test]
fn an_empty_window_plans_nothing() {
    let mut viewer = viewer("render.pdf", (0.0, 0.0), 1.0);
    assert_eq!(viewer.scrolled(0.0, 0.0), ViewerEffects::default());
    assert!(viewer.placed_tiles().is_empty());
}

impl Viewer {
    /// Para las pruebas: la lista completa que se pediría ahora.
    fn plan_all(&mut self) -> Vec<TileKey> {
        self.planned.clear();
        self.plan().render.unwrap_or_default()
    }
}
