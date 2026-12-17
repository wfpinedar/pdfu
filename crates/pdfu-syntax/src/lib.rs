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
//! - **Recupera** archivos con la xref rota escaneando los objetos
//!   ([`File::is_recovered`]).
//! - **Sin `unsafe`** y sin dependencias en C.
//! - **Perezoso:** [`File::parse`] solo lee la xref; cada objeto se analiza al pedirlo.
//! - **Tolerante pero explícito:** acepta los desvíos habituales de PDFs
//!   reales (`/Length` incorrecto, `endobj` ausente, basura antes de la
//!   cabecera) y los registra con `tracing`.
//!
//! - **Acotado:** la decodificación de streams tiene un límite de salida
//!   ([`DecodeLimits`]) contra bombas de descompresión.
//! - **Descifra** de forma transparente los archivos protegidos con
//!   contraseña (Standard Security Handler: RC4, AES-128 y AES-256; ver
//!   [`File::parse_with_password`] y [`File::encryption`]).
//!
//! Estado: xref clásica y xref streams (también híbridos), object streams,
//! filtros, recuperación y descifrado. Ver `ROADMAP.md`.

mod crypt;
mod error;
mod file;
mod filter;
mod header;
mod lexer;
mod object;
mod objstm;
mod parser;
mod recovery;
mod serialize;
mod xref;

pub use crypt::{Cipher, Encryption, EncryptionStatus, Permissions};
pub use error::{SyntaxError, SyntaxErrorKind};
pub use file::{File, Resolved};
pub use filter::{
    DEFAULT_MAX_DECODED_LEN, DecodeLimits, Decoded, Filter, FilterError, FilterStep,
    MAX_FILTER_CHAIN, decode,
};
pub use header::{HEADER_SEARCH_WINDOW, Header, Version, parse_header};
pub use lexer::{Lexer, Token};
pub use object::{Dictionary, Name, Object, ObjectId, PdfString, Stream};
pub use parser::{LengthResolver, MAX_NESTING, Parser};
pub use xref::{Xref, XrefEntry};
