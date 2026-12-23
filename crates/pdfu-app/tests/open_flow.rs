//! Flujo completo de apertura: acción → efecto → E/S real → acción → estado.
//! Hace de "shell" mínimo, igual que la GUI pero sin ventana.
#![allow(
    clippy::float_cmp,
    reason = "posiciones en la rejilla de píxeles y factores copiados tal cual: exactos en f32 (allow y no expect: clippy 1.92 avisa y versiones posteriores no)"
)]

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;

use pdfu_app::{Action, AppState, DocumentState, Effect, Password, load_document};
use pdfu_render::{HayroRenderer, PageRenderer};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

/// Ejecuta acciones y sus efectos hasta que no quede trabajo pendiente. Los
/// tiles se dibujan en el acto, en este hilo; el desplazamiento se aplica y
/// se notifica como lo haría la vista.
fn run(state: &mut AppState, action: Action) {
    let renderer = HayroRenderer::new();
    let mut queue = VecDeque::from([action]);
    while let Some(action) = queue.pop_front() {
        for effect in state.update(action).into_vec() {
            match effect {
                Effect::None | Effect::Batch(_) => unreachable!("into_vec flattens"),
                Effect::LoadDocument { path, password } => {
                    queue.push_back(load_document(path, password.as_ref()));
                }
                Effect::Render(tiles) => {
                    for job in tiles.jobs() {
                        let result = renderer.render(&job.document, &job.request).map(Arc::new);
                        queue.push_back(Action::TileRendered {
                            key: job.key,
                            result,
                        });
                    }
                }
                Effect::CancelRendering => {}
                Effect::ScrollTo { x, y } => queue.push_back(Action::Scrolled { x, y }),
            }
        }
    }
}

#[test]
fn opening_a_real_pdf_ends_loaded() {
    let mut state = AppState::default();

    run(&mut state, Action::OpenRequested(fixture("minimal.pdf")));

    assert!(matches!(state.document(), DocumentState::Loaded(_)));
    assert!(
        state
            .status_line()
            .starts_with("minimal.pdf · PDF 1.7 · 1 página · ")
    );
}

#[test]
fn status_line_counts_pages() {
    let mut state = AppState::default();

    run(&mut state, Action::OpenRequested(fixture("page-tree.pdf")));

    assert!(
        state
            .status_line()
            .starts_with("page-tree.pdf · PDF 1.7 · 4 páginas · ")
    );
}

#[test]
fn opening_a_missing_file_ends_failed() {
    let mut state = AppState::default();

    run(&mut state, Action::OpenRequested(fixture("missing.pdf")));

    assert!(matches!(state.document(), DocumentState::Failed { .. }));
    assert!(
        state
            .status_line()
            .starts_with("No se pudo abrir missing.pdf: cannot read")
    );
}

#[test]
fn opened_documents_are_drawn_in_the_viewer() {
    let mut state = AppState::default();
    run(
        &mut state,
        Action::Resized {
            width: 800.0,
            height: 600.0,
        },
    );

    run(&mut state, Action::OpenRequested(fixture("render.pdf")));

    let viewer = state.viewer().unwrap();
    assert_eq!(viewer.page_indicator(), "1 de 5");
    assert!(
        viewer.planned().is_empty(),
        "everything requested was drawn"
    );
    let placed = viewer.placed_tiles();
    assert!(placed.iter().any(|tile| tile.key.page == 0));
    let visible = viewer.layout().visible(0.0, 600.0);
    assert!(visible.end < 5, "the last page is off screen: {visible:?}");
    assert!(
        placed
            .iter()
            .all(|tile| visible.contains(&(tile.key.page as usize))),
        "only visible pages are drawn"
    );
    // La página 5 recorta a una caja vacía: el motor la rechaza (ADR 0010).
    run(
        &mut state,
        Action::Navigate(pdfu_app::viewer::Navigation::Last),
    );
    let viewer = state.viewer().unwrap();
    assert_eq!(viewer.current_page(), Some(4));
    assert!(viewer.page_error(4).unwrap().contains("empty box"));

    // Al abrir otro, el visor se sustituye.
    run(&mut state, Action::OpenRequested(fixture("minimal.pdf")));
    let viewer = state.viewer().unwrap();
    assert_eq!(viewer.viewport().y, 0.0);
    assert_eq!(viewer.page_indicator(), "1 de 1");
    assert!(
        viewer
            .placed_tiles()
            .iter()
            .all(|tile| tile.key.document == viewer.id())
    );
}

#[test]
fn encrypted_pdf_opens_after_asking_for_the_password() {
    let mut state = AppState::default();

    run(
        &mut state,
        Action::OpenRequested(fixture("encrypted-aes-256-password.pdf")),
    );
    assert!(matches!(
        state.document(),
        DocumentState::PasswordRequired {
            attempted: false,
            ..
        }
    ));

    run(&mut state, Action::PasswordSubmitted(Password::new("mala")));
    assert!(matches!(
        state.document(),
        DocumentState::PasswordRequired {
            attempted: true,
            ..
        }
    ));

    run(
        &mut state,
        Action::PasswordSubmitted(Password::new("contraseña")),
    );
    assert!(matches!(state.document(), DocumentState::Loaded(_)));
    assert!(
        state.status_line().ends_with(" · cifrado AES-256"),
        "{}",
        state.status_line()
    );
}

#[test]
fn empty_password_documents_open_directly() {
    let mut state = AppState::default();

    run(
        &mut state,
        Action::OpenRequested(fixture("encrypted-rc4-40.pdf")),
    );

    assert!(matches!(state.document(), DocumentState::Loaded(_)));
    assert!(state.status_line().ends_with(" · cifrado RC4 40-bit"));
}
