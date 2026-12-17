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

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use pdfu_document::{Document, DocumentError, Encryption};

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
        /// Se intenta con una contraseña dada por el usuario.
        with_password: bool,
    },
    /// El documento está cifrado: hay que pedir la contraseña.
    PasswordRequired {
        /// Archivo cifrado.
        path: PathBuf,
        /// Ya se probó una contraseña y era incorrecta.
        attempted: bool,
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

/// Contraseña de un documento. Su `Debug` no la muestra, para que no acabe
/// en los logs.
#[derive(Clone, PartialEq, Eq)]
pub struct Password(String);

impl Password {
    /// Envuelve una contraseña.
    pub fn new(password: impl Into<String>) -> Self {
        Self(password.into())
    }

    /// Texto de la contraseña.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Password {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Password(***)")
    }
}

/// Eventos que modifican el estado.
#[derive(Debug, Clone)]
pub enum Action {
    /// El usuario eligió un archivo para abrir.
    OpenRequested(PathBuf),
    /// El usuario escribió la contraseña del documento cifrado.
    PasswordSubmitted(Password),
    /// El usuario renunció a abrir el documento cifrado.
    PasswordCancelled,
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
    /// Leer y analizar este archivo, con la contraseña si la hay; responder
    /// con [`Action::DocumentLoaded`].
    LoadDocument {
        /// Archivo que hay que abrir.
        path: PathBuf,
        /// Contraseña dada por el usuario (sin ella se prueba la vacía).
        password: Option<Password>,
    },
}

impl AppState {
    /// Aplica una acción y devuelve el efecto que hay que ejecutar.
    pub fn update(&mut self, action: Action) -> Effect {
        match action {
            Action::OpenRequested(path) => self.load(path, None),
            Action::PasswordSubmitted(password) => match &self.document {
                DocumentState::PasswordRequired { path, .. } => {
                    self.load(path.clone(), Some(password))
                }
                _ => Effect::None,
            },
            Action::PasswordCancelled => {
                if matches!(self.document, DocumentState::PasswordRequired { .. }) {
                    self.document = DocumentState::Empty;
                }
                Effect::None
            }
            Action::DocumentLoaded { path, result } => {
                // Si mientras tanto se pidió otro archivo, este resultado ya no importa.
                let DocumentState::Loading {
                    path: current,
                    with_password,
                } = &self.document
                else {
                    return Effect::None;
                };
                if *current != path {
                    return Effect::None;
                }
                self.document = match result {
                    Ok(loaded) => DocumentState::Loaded(loaded),
                    Err(error) if matches!(*error, DocumentError::PasswordRequired) => {
                        DocumentState::PasswordRequired {
                            path,
                            attempted: *with_password,
                        }
                    }
                    Err(error) => DocumentState::Failed { path, error },
                };
                Effect::None
            }
        }
    }

    fn load(&mut self, path: PathBuf, password: Option<Password>) -> Effect {
        self.document = DocumentState::Loading {
            path: path.clone(),
            with_password: password.is_some(),
        };
        Effect::LoadDocument { path, password }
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
            DocumentState::Loading { path, .. } => format!("Abriendo {}…", file_name(path)),
            DocumentState::PasswordRequired {
                path,
                attempted: false,
            } => format!("{} está protegido con contraseña.", file_name(path)),
            DocumentState::PasswordRequired {
                path,
                attempted: true,
            } => format!("Contraseña incorrecta para {}.", file_name(path)),
            DocumentState::Loaded(loaded) => {
                let pages = loaded.document.page_count();
                let encryption = loaded
                    .document
                    .encryption()
                    .and_then(Encryption::cipher)
                    .map_or_else(String::new, |cipher| format!(" · cifrado {cipher}"));
                let title = loaded
                    .document
                    .metadata()
                    .title()
                    .map(display_title)
                    .filter(|title| !title.is_empty())
                    .map_or_else(String::new, |title| format!(" · «{title}»"));
                format!(
                    "{}{title} · PDF {} · {pages} {} · {} bytes{encryption}",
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
pub fn load_document(path: PathBuf, password: Option<&Password>) -> Action {
    let password = password.map_or("", Password::as_str);
    let result = Document::open_with_password(&path, password)
        .map(|document| {
            // Los metadatos se leen aquí, fuera del hilo de la interfaz, y no
            // al dibujar la línea de estado por primera vez.
            let _ = document.metadata();
            LoadedDocument {
                path: path.clone(),
                document,
            }
        })
        .map_err(Arc::new);
    Action::DocumentLoaded { path, result }
}

/// Título de los metadatos para una sola línea: sin caracteres de control
/// ni espacios repetidos, y con a lo sumo [`MAX_TITLE_CHARS`] caracteres.
fn display_title(title: &str) -> String {
    let words: Vec<&str> = title
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|word| !word.is_empty())
        .collect();
    let line = words.join(" ");
    match line.char_indices().nth(MAX_TITLE_CHARS) {
        Some((end, _)) => format!("{}…", line[..end].trim_end()),
        None => line,
    }
}

/// Longitud máxima del título en la línea de estado.
const MAX_TITLE_CHARS: usize = 60;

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

    #[test]
    fn status_line_shows_the_document_title() {
        let bytes = include_bytes!("../../../tests/fixtures/metadata.pdf");
        let mut state = AppState::default();
        let _ = state.update(Action::OpenRequested("m.pdf".into()));
        let _ = state.update(Action::DocumentLoaded {
            path: "m.pdf".into(),
            result: Ok(LoadedDocument {
                path: "m.pdf".into(),
                document: Document::from_bytes(bytes.as_slice()).unwrap(),
            }),
        });

        assert_eq!(
            state.status_line(),
            format!(
                "m.pdf · «Título — ñandú» · PDF 1.7 · 1 página · {} bytes",
                bytes.len()
            )
        );
    }

    #[test]
    fn titles_fit_in_one_line() {
        assert_eq!(display_title("  Informe\n\tanual\u{1b}  "), "Informe anual");
        assert_eq!(display_title("\u{0}\n"), "");
        let long = "ñ".repeat(MAX_TITLE_CHARS + 5);
        let shown = display_title(&long);
        assert_eq!(shown.chars().count(), MAX_TITLE_CHARS + 1);
        assert!(shown.ends_with('…'));
        assert_eq!(
            display_title(&"a".repeat(MAX_TITLE_CHARS)).len(),
            MAX_TITLE_CHARS
        );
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

        assert_eq!(
            effect,
            Effect::LoadDocument {
                path: "a.pdf".into(),
                password: None
            }
        );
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
            DocumentState::Loading { path, .. } if path.as_path() == std::path::Path::new("new.pdf")
        ));
    }

    fn password_required() -> LoadResult {
        Err(Arc::new(DocumentError::PasswordRequired))
    }

    #[test]
    fn encrypted_document_asks_for_password_then_retries_with_it() {
        let mut state = AppState::default();
        let _ = state.update(Action::OpenRequested("c.pdf".into()));
        let _ = state.update(Action::DocumentLoaded {
            path: "c.pdf".into(),
            result: password_required(),
        });
        assert!(matches!(
            state.document(),
            DocumentState::PasswordRequired {
                attempted: false,
                ..
            }
        ));
        assert_eq!(state.status_line(), "c.pdf está protegido con contraseña.");

        let effect = state.update(Action::PasswordSubmitted(Password::new("secreto")));
        assert_eq!(
            effect,
            Effect::LoadDocument {
                path: "c.pdf".into(),
                password: Some(Password::new("secreto"))
            }
        );
        assert!(matches!(
            state.document(),
            DocumentState::Loading {
                with_password: true,
                ..
            }
        ));

        // Contraseña incorrecta: se vuelve a pedir, avisando.
        let _ = state.update(Action::DocumentLoaded {
            path: "c.pdf".into(),
            result: password_required(),
        });
        assert!(matches!(
            state.document(),
            DocumentState::PasswordRequired {
                attempted: true,
                ..
            }
        ));
        assert_eq!(state.status_line(), "Contraseña incorrecta para c.pdf.");
    }

    #[test]
    fn cancelling_the_password_closes_the_request() {
        let mut state = AppState::default();
        let _ = state.update(Action::OpenRequested("c.pdf".into()));
        let _ = state.update(Action::DocumentLoaded {
            path: "c.pdf".into(),
            result: password_required(),
        });

        assert_eq!(state.update(Action::PasswordCancelled), Effect::None);
        assert!(matches!(state.document(), DocumentState::Empty));
    }

    #[test]
    fn passwords_outside_a_request_are_ignored() {
        let mut state = AppState::default();
        assert_eq!(
            state.update(Action::PasswordSubmitted(Password::new("x"))),
            Effect::None
        );
        assert_eq!(state.update(Action::PasswordCancelled), Effect::None);
        assert!(matches!(state.document(), DocumentState::Empty));
    }

    #[test]
    fn passwords_are_not_logged() {
        let password = Password::new("secreto");
        assert_eq!(password.as_str(), "secreto");
        let effect = Effect::LoadDocument {
            path: "c.pdf".into(),
            password: Some(password),
        };
        assert!(!format!("{effect:?}").contains("secreto"));
    }
}
