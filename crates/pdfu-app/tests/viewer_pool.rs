//! El visor con el renderizado real en hilos: núcleo + `RenderPool` +
//! `HayroRenderer`, como lo monta la GUI.

use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use pdfu_app::viewer::{TileKey, Zoom};
use pdfu_app::{Action, AppState, Effect, load_document};
use pdfu_render::pool::RenderPool;
use pdfu_render::{HayroRenderer, PageIndex, PageRenderer, Pixmap, RenderError, RenderRequest};

type Delivery = (TileKey, Result<Pixmap, RenderError>);

struct Shell {
    state: AppState,
    pool: RenderPool<TileKey>,
    results: mpsc::Receiver<Delivery>,
}

impl Shell {
    fn new() -> Self {
        let (sender, results) = mpsc::channel();
        let sender = std::sync::Mutex::new(sender);
        let pool = RenderPool::new(3, Arc::new(HayroRenderer::new()), move |key, result| {
            let _ = sender
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .send((key, result));
        });
        Self {
            state: AppState::default(),
            pool,
            results,
        }
    }

    /// Aplica una acción y ejecuta sus efectos (sin esperar a los tiles).
    fn dispatch(&mut self, action: Action) {
        let mut actions = vec![action];
        while let Some(action) = actions.pop() {
            for effect in self.state.update(action).into_vec() {
                match effect {
                    Effect::LoadDocument { path, password } => {
                        actions.push(load_document(path, password.as_ref()));
                    }
                    Effect::Render(tiles) => self.pool.submit(tiles.jobs()),
                    Effect::CancelRendering => self.pool.submit(Vec::new()),
                    Effect::ScrollTo { x, y } => actions.push(Action::Scrolled { x, y }),
                    Effect::None | Effect::Batch(_) => unreachable!("into_vec flattens"),
                }
            }
        }
    }

    /// Entrega los tiles que lleguen hasta que el visor no espere ninguno.
    fn settle(&mut self) {
        while self
            .state
            .viewer()
            .is_some_and(|viewer| !viewer.planned().is_empty())
        {
            let (key, result) = self
                .results
                .recv_timeout(Duration::from_secs(60))
                .unwrap_or_else(|error| panic!("no tile arrived: {error}"));
            self.dispatch(Action::TileRendered {
                key,
                result: result.map(Arc::new),
            });
        }
    }
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

#[test]
fn tiles_rendered_in_threads_match_a_direct_render() {
    let mut shell = Shell::new();
    shell.dispatch(Action::ScaleFactorChanged(1.5));
    shell.dispatch(Action::Resized {
        width: 640.0,
        height: 480.0,
    });
    shell.dispatch(Action::OpenRequested(fixture("render.pdf")));
    shell.settle();

    // Al 300 % la primera página (200 pt) mide 1200 px físicos: 3 × 3 tiles.
    // Queda centrada respecto a la más ancha (612 pt): hay que ir hasta ella.
    shell.dispatch(Action::SetZoom(Zoom::Factor(3.0)));
    let x = shell
        .state
        .viewer()
        .map_or(0.0, |viewer| viewer.layout().pages()[0].x);
    shell.dispatch(Action::Scrolled { x, y: 0.0 });
    shell.settle();

    let viewer = shell.state.viewer().unwrap_or_else(|| panic!("no viewer"));
    let scale = viewer.layout().render_scale();
    let page = viewer.layout().pages()[0];
    assert_eq!(page.pixels, (1200, 1200));
    let whole = HayroRenderer::new()
        .render(viewer.document(), &RenderRequest::new(PageIndex(0), scale))
        .unwrap_or_else(|error| panic!("{error}"));

    let placed: Vec<_> = viewer
        .placed_tiles()
        .into_iter()
        .filter(|tile| tile.key.page == 0 && tile.key.scale == scale.to_bits())
        .collect();
    assert_eq!(placed.len(), 4, "a 640 × 480 view shows 2 × 2 tiles");
    for tile in &placed {
        let rect = tile.key.rect;
        assert_eq!(
            (tile.pixmap.width(), tile.pixmap.height()),
            (rect.width, rect.height)
        );
        for (y, x) in [
            (0, 0),
            (rect.height / 2, rect.width / 2),
            (rect.height - 1, rect.width - 1),
        ] {
            let expected = whole.pixel(rect.x + x, rect.y + y);
            let actual = tile.pixmap.pixel(x, y);
            let close = expected.zip(actual).is_some_and(|(expected, actual)| {
                expected
                    .iter()
                    .zip(actual)
                    .all(|(expected, actual)| expected.abs_diff(actual) <= 1)
            });
            assert!(close, "{rect:?} at ({x}, {y}): {expected:?} vs {actual:?}");
        }
    }
}

#[test]
fn opening_another_document_discards_old_results() {
    let mut shell = Shell::new();
    shell.dispatch(Action::Resized {
        width: 800.0,
        height: 600.0,
    });
    shell.dispatch(Action::OpenRequested(fixture("page-labels.pdf")));
    // Sin esperar a sus tiles, se abre otro.
    shell.dispatch(Action::OpenRequested(fixture("minimal.pdf")));
    shell.settle();

    let viewer_id = shell.state.viewer().map(pdfu_app::viewer::Viewer::id);
    assert_eq!(viewer_id, Some(2));
    // Lo que llegue tarde del primero se ignora.
    while let Ok((key, result)) = shell.results.recv_timeout(Duration::from_millis(500)) {
        shell.dispatch(Action::TileRendered {
            key,
            result: result.map(Arc::new),
        });
    }
    let viewer = shell.state.viewer().unwrap_or_else(|| panic!("no viewer"));
    assert_eq!(Some(viewer.id()), viewer_id);
    assert!(
        viewer
            .cache()
            .iter()
            .all(|(key, _)| key.document == viewer.id())
    );
    assert!(!viewer.cache().is_empty());
    assert_eq!(viewer.page_indicator(), "1 de 1");
}
