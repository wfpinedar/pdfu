//! Modelo de documento PDF.
//!
//! Ofrece la vista de alto nivel (documento, páginas, metadatos) sobre la capa
//! sintáctica de [`pdfu_syntax`]. Es el tipo que comparten la CLI, la GUI y los
//! renderizadores.
//!
//! Estado: hito M0. Solo se valida la cabecera; el árbol de páginas llega en M2.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use pdfu_syntax::{Header, SyntaxError, Version};

/// Documento PDF abierto y en memoria.
///
/// Es barato de clonar: los bytes se comparten con [`Arc`], lo que permite
/// pasarlo a hilos de renderizado sin copiarlo.
#[derive(Clone)]
pub struct Document {
    data: Arc<[u8]>,
    header: Header,
}

impl Document {
    /// Analiza un documento a partir de sus bytes.
    ///
    /// # Errors
    ///
    /// [`DocumentError::Syntax`] si los bytes no son un PDF reconocible.
    pub fn from_bytes(data: impl Into<Arc<[u8]>>) -> Result<Self, DocumentError> {
        let data = data.into();
        let header = pdfu_syntax::parse_header(&data)?;
        if header.offset != 0 {
            tracing::warn!(offset = header.offset, "PDF header is not at byte 0");
        }
        Ok(Self { data, header })
    }

    /// Lee y analiza un archivo del disco.
    ///
    /// # Errors
    ///
    /// [`DocumentError::Io`] si no se puede leer el archivo y
    /// [`DocumentError::Syntax`] si su contenido no es un PDF reconocible.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, DocumentError> {
        let path = path.as_ref();
        let data = std::fs::read(path).map_err(|source| DocumentError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        Self::from_bytes(data)
    }

    /// Versión de PDF declarada en la cabecera.
    pub fn version(&self) -> Version {
        self.header.version
    }

    /// Tamaño del archivo en bytes.
    pub fn byte_len(&self) -> usize {
        self.data.len()
    }

    /// Bytes originales del archivo.
    pub fn bytes(&self) -> &[u8] {
        &self.data
    }
}

// Manual para no volcar los bytes del archivo en los logs.
impl fmt::Debug for Document {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Document")
            .field("version", &self.header.version)
            .field("byte_len", &self.data.len())
            .finish_non_exhaustive()
    }
}

/// Errores al abrir un documento.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum DocumentError {
    /// Fallo de entrada/salida al leer el archivo.
    #[error("cannot read {}", path.display())]
    Io {
        /// Archivo que se intentó leer.
        path: PathBuf,
        /// Error del sistema operativo.
        #[source]
        source: std::io::Error,
    },
    /// El contenido no es un PDF válido.
    #[error("invalid PDF")]
    Syntax(#[from] SyntaxError),
}
