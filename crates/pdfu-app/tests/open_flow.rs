//! Flujo completo de apertura: acción → efecto → E/S real → acción → estado.
//! Hace de "shell" mínimo, igual que la GUI pero sin ventana.

use std::path::PathBuf;

use pdfu_app::{Action, AppState, DocumentState, Effect, Password, load_document};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

/// Ejecuta acciones y sus efectos hasta que no quede trabajo pendiente.
fn run(state: &mut AppState, action: Action) {
    let mut next = Some(action);
    while let Some(action) = next.take() {
        next = match state.update(action) {
            Effect::None => None,
            Effect::LoadDocument { path, password } => Some(load_document(path, password.as_ref())),
        };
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
