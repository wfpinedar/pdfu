//! Capa sintáctica de PDF (ISO 32000-2, sección 7).
//!
//! Este crate convierte bytes en estructuras PDF de bajo nivel: cabecera,
//! tokens, objetos, tablas de referencias cruzadas (xref) y filtros de
//! streams. No sabe nada de páginas ni de renderizado: eso vive en
//! `pdfu-document` y `pdfu-render`.
//!
//! Principios:
//! - **Nunca entra en pánico** con entrada arbitraria: todo error es un
//!   [`SyntaxError`] con el offset donde ocurrió (verificado con proptest y fuzzing).
//! - **Sin `unsafe`** y sin dependencias en C.
//! - **Tolerante pero explícito**: acepta los desvíos habituales de PDFs
//!   reales e informa de ellos en lugar de ocultarlos.
//!
//! Estado: hito M0, solo la cabecera. Ver `ROADMAP.md`.

mod error;
mod header;

pub use error::{SyntaxError, SyntaxErrorKind};
pub use header::{HEADER_SEARCH_WINDOW, Header, Version, parse_header};
