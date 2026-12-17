//! Núcleo de la aplicación ("functional core, imperative shell").
//!
//! Todo el comportamiento de la aplicación vive aquí como una función pura:
//!
//! ```text
//! AppState::update(Action) -> Effect
//! ```
//!
//! - [`Action`]: algo que pasó (el usuario pidió abrir un archivo, terminó
//!   una carga…).
//! - [`Effect`]: trabajo con efectos secundarios (E/S, renderizar) que el
//!   *shell* (la GUI o las pruebas) debe ejecutar. Su resultado vuelve como
//!   otra [`Action`].
//!
//! Así la lógica se prueba sin ventanas, sin disco y sin hilos, y la GUI queda
//! reducida a dibujar el estado y traducir eventos. Ver `docs/architecture.md`.

use std::path::PathBuf;
use std::sync::Arc;

use pdfu_document::{Document, DocumentError};

/// Estado completo de la aplicación.
#[derive(Debug, Default)]
pub struct AppState {
    document: DocumentState,
}

/// Situación del documento activo.
#[derive(Debug, Default)]
pub enum DocumentState {
    /// No hay documento abierto.
    #[default]
    Empty,
    /// Se está leyendo un archivo.
    Loading {
        /// Archivo en lectura.
        path: PathBuf,
    },
    /// Documento listo.
    Loaded(LoadedDocument),
    /// La última apertura falló.
    Failed {
        /// Archivo que se intentó abrir.
        path: PathBuf,
        /// Causa del fallo.
        error: Arc<DocumentError>,
    },
}

/// Documento abierto junto con su origen.
#[derive(Debug, Clone)]
pub struct LoadedDocument {
    /// Archivo de origen.
    pub path: PathBuf,
    /// Documento analizado (compartido, barato de clonar).
    pub document: Document,
}

/// Resultado de ejecutar [`Effect::LoadDocument`].
pub type LoadResult = Result<LoadedDocument, Arc<DocumentError>>;

/// Eventos que modifican el estado.
#[derive(Debug, Clone)]
pub enum Action {
    /// El usuario eligió un archivo para abrir.
    OpenRequested(PathBuf),
    /// Terminó la carga pedida con [`Effect::LoadDocument`].
    DocumentLoaded {
        /// Archivo que se cargó (para descartar resultados obsoletos).
        path: PathBuf,
        /// Documento o error.
        result: LoadResult,
    },
}

/// Trabajo con efectos secundarios que el shell debe ejecutar.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use = "los efectos deben ejecutarse para que la acción tenga consecuencias"]
pub enum Effect {
    /// Nada que hacer.
    None,
    /// Leer y analizar este archivo; responder con [`Action::DocumentLoaded`].
    LoadDocument(PathBuf),
}

impl AppState {
    /// Aplica una acción y devuelve el efecto que hay que ejecutar.
    pub fn update(&mut self, action: Action) -> Effect {
        match action {
            Action::OpenRequested(path) => {
                self.document = DocumentState::Loading { path: path.clone() };
                Effect::LoadDocument(path)
            }
            Action::DocumentLoaded { path, result } => {
                // Si mientras tanto se pidió otro archivo, este resultado ya no importa.
                let is_current =
                    matches!(&self.document, DocumentState::Loading { path: p } if *p == path);
                if is_current {
                    self.document = match result {
                        Ok(loaded) => DocumentState::Loaded(loaded),
                        Err(error) => DocumentState::Failed { path, error },
                    };
                }
                Effect::None
            }
        }
    }

    /// Situación del documento activo.
    pub fn document(&self) -> &DocumentState {
        &self.document
    }

    /// Título de la ventana.
    pub fn window_title(&self) -> String {
        match &self.document {
            DocumentState::Loaded(loaded) => format!("{} — pdfu", file_name(&loaded.path)),
            _ => "pdfu".to_owned(),
        }
    }

    /// Línea de estado legible por el usuario.
    pub fn status_line(&self) -> String {
        match &self.document {
            DocumentState::Empty => "Abre un PDF para empezar.".to_owned(),
            DocumentState::Loading { path } => format!("Abriendo {}…", file_name(path)),
            DocumentState::Loaded(loaded) => {
                let pages = loaded.document.page_count();
                format!(
                    "{} · PDF {} · {pages} {} · {} bytes",
                    file_name(&loaded.path),
                    loaded.document.version(),
                    if pages == 1 { "página" } else { "páginas" },
                    loaded.document.byte_len()
                )
            }
            DocumentState::Failed { path, error } => {
                format!(
                    "No se pudo abrir {}: {}",
                    file_name(path),
                    error_chain(error.as_ref())
                )
            }
        }
    }
}

/// Ejecuta [`Effect::LoadDocument`]. Hace E/S bloqueante: el shell debe
/// llamarla fuera del hilo de la interfaz.
pub fn load_document(path: PathBuf) -> Action {
    let result = Document::open(&path)
        .map(|document| LoadedDocument {
            path: path.clone(),
            document,
        })
        .map_err(Arc::new);
    Action::DocumentLoaded { path, result }
}

fn file_name(path: &std::path::Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn error_chain(error: &dyn std::error::Error) -> String {
    let mut message = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        message.push_str(": ");
        message.push_str(&cause.to_string());
        source = cause.source();
    }
    message
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINIMAL: &[u8] = include_bytes!("../../../tests/fixtures/minimal.pdf");

    fn pdf(path: &str) -> LoadedDocument {
        LoadedDocument {
            path: PathBuf::from(path),
            document: Document::from_bytes(MINIMAL).unwrap(),
        }
    }

    fn invalid() -> LoadResult {
        Err(Arc::new(
            Document::from_bytes(b"nope".to_vec()).unwrap_err(),
        ))
    }

    #[test]
    fn starts_empty() {
        let state = AppState::default();
        assert!(matches!(state.document(), DocumentState::Empty));
        assert_eq!(state.window_title(), "pdfu");
    }

    #[test]
    fn open_request_starts_loading_and_asks_for_io() {
        let mut state = AppState::default();

        let effect = state.update(Action::OpenRequested("a.pdf".into()));

        assert_eq!(effect, Effect::LoadDocument("a.pdf".into()));
        assert!(matches!(state.document(), DocumentState::Loading { .. }));
        assert_eq!(state.status_line(), "Abriendo a.pdf…");
    }

    #[test]
    fn successful_load_shows_document() {
        let mut state = AppState::default();
        let _ = state.update(Action::OpenRequested("/docs/a.pdf".into()));

        let effect = state.update(Action::DocumentLoaded {
            path: "/docs/a.pdf".into(),
            result: Ok(pdf("/docs/a.pdf")),
        });

        assert_eq!(effect, Effect::None);
        assert!(matches!(state.document(), DocumentState::Loaded(_)));
        assert_eq!(state.window_title(), "a.pdf — pdfu");
        assert_eq!(
            state.status_line(),
            format!("a.pdf · PDF 1.7 · 1 página · {} bytes", MINIMAL.len())
        );
    }

    #[test]
    fn failed_load_explains_cause() {
        let mut state = AppState::default();
        let _ = state.update(Action::OpenRequested("b.pdf".into()));

        let _ = state.update(Action::DocumentLoaded {
            path: "b.pdf".into(),
            result: invalid(),
        });

        assert!(matches!(state.document(), DocumentState::Failed { .. }));
        assert_eq!(
            state.status_line(),
            "No se pudo abrir b.pdf: invalid PDF: missing %PDF- header at byte 0"
        );
    }

    #[test]
    fn stale_results_are_ignored() {
        let mut state = AppState::default();
        let _ = state.update(Action::OpenRequested("old.pdf".into()));
        let _ = state.update(Action::OpenRequested("new.pdf".into()));

        let _ = state.update(Action::DocumentLoaded {
            path: "old.pdf".into(),
            result: Ok(pdf("old.pdf")),
        });

        assert!(matches!(
            state.document(),
            DocumentState::Loading { path } if path.as_path() == std::path::Path::new("new.pdf")
        ));
    }
}
