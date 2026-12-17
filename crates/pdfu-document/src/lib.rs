//! Modelo de documento PDF.
//!
//! Ofrece la vista de alto nivel (documento, páginas, metadatos) sobre la capa
//! sintáctica de [`pdfu_syntax`]. Es el tipo que comparten la CLI, la GUI y los
//! renderizadores.
//!
//! ```
//! # fn main() -> Result<(), pdfu_document::DocumentError> {
//! # let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/minimal.pdf");
//! let document = pdfu_document::Document::open(path)?;
//! assert_eq!(document.page_count(), 1);
//! let page = document.page(0).unwrap();
//! assert_eq!(page.size(), (612.0, 792.0)); // Carta US, en puntos
//! # Ok(())
//! # }
//! ```
//!
//! Estado: hito M2. Catálogo y árbol de páginas con herencia de atributos;
//! metadatos, marcadores y descifrado llegan en las siguientes entregas.

mod geometry;
mod page;
mod page_tree;

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use pdfu_syntax::{Dictionary, File, SyntaxError, Version};

pub use geometry::{Rect, Rotation};
pub use page::Page;

/// Documento PDF abierto y en memoria.
///
/// Es barato de clonar (todo se comparte con [`Arc`]) y `Send + Sync`: se
/// puede pasar a hilos de renderizado sin copiarlo.
#[derive(Clone)]
pub struct Document {
    file: Arc<File>,
    catalog: Arc<Dictionary>,
    pages: Arc<[Page]>,
    pages_recovered: bool,
}

impl Document {
    /// Analiza un documento a partir de sus bytes.
    ///
    /// # Errors
    ///
    /// [`DocumentError::Syntax`] si los bytes no son un PDF legible y
    /// [`DocumentError::InvalidCatalog`] si no tiene catálogo.
    pub fn from_bytes(data: impl Into<Arc<[u8]>>) -> Result<Self, DocumentError> {
        Self::from_file(File::parse(data)?)
    }

    /// Lee y analiza un archivo del disco.
    ///
    /// # Errors
    ///
    /// [`DocumentError::Io`] si no se puede leer el archivo; si no, los de
    /// [`Document::from_bytes`].
    pub fn open(path: impl AsRef<Path>) -> Result<Self, DocumentError> {
        let path = path.as_ref();
        let data = std::fs::read(path).map_err(|source| DocumentError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        Self::from_bytes(data)
    }

    /// Documento sobre un archivo ya analizado. Lee el catálogo y el árbol de
    /// páginas; un árbol dañado no impide abrir el documento (ver
    /// [`Document::pages_recovered`]).
    ///
    /// # Errors
    ///
    /// [`DocumentError::InvalidCatalog`] si el trailer no lleva a un
    /// diccionario de catálogo, y [`DocumentError::Syntax`] si el catálogo no
    /// se puede leer.
    pub fn from_file(file: File) -> Result<Self, DocumentError> {
        let root = file
            .trailer()
            .get(b"Root")
            .ok_or(DocumentError::InvalidCatalog)?;
        let catalog = file
            .resolve(root)?
            .as_dict()
            .cloned()
            .ok_or(DocumentError::InvalidCatalog)?;
        let tree = page_tree::read(&file, &catalog);
        Ok(Self {
            file: Arc::new(file),
            catalog: Arc::new(catalog),
            pages: tree.pages.into(),
            pages_recovered: tree.recovered,
        })
    }

    /// Versión de PDF declarada en la cabecera.
    pub fn version(&self) -> Version {
        self.file.version()
    }

    /// Tamaño del archivo en bytes.
    pub fn byte_len(&self) -> usize {
        self.file.bytes().len()
    }

    /// Bytes originales del archivo.
    pub fn bytes(&self) -> &[u8] {
        self.file.bytes()
    }

    /// Capa sintáctica: objetos, xref y trailer.
    pub fn file(&self) -> &File {
        &self.file
    }

    /// Catálogo del documento (`/Root`, §7.7.2).
    pub fn catalog(&self) -> &Dictionary {
        &self.catalog
    }

    /// Número de páginas: las hojas encontradas en el árbol, que pueden no
    /// coincidir con el `/Count` declarado si el árbol está dañado.
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// Página `index` (desde 0).
    pub fn page(&self, index: usize) -> Option<&Page> {
        self.pages.get(index)
    }

    /// Páginas en orden.
    pub fn pages(&self) -> &[Page] {
        &self.pages
    }

    /// El árbol de páginas no servía y las páginas se encontraron buscando
    /// objetos `/Type /Page` (en orden de número de objeto).
    pub fn pages_recovered(&self) -> bool {
        self.pages_recovered
    }

    /// El archivo está cifrado (`/Encrypt` en el trailer). Hasta que llegue el
    /// descifrado, sus strings y streams no se pueden leer.
    pub fn is_encrypted(&self) -> bool {
        self.file.trailer().contains_key(b"Encrypt")
    }
}

// Manual para no volcar los bytes del archivo en los logs.
impl fmt::Debug for Document {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Document")
            .field("version", &self.version())
            .field("byte_len", &self.byte_len())
            .field("page_count", &self.page_count())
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
    /// El contenido no es un PDF legible.
    #[error("invalid PDF")]
    Syntax(#[from] SyntaxError),
    /// El trailer no tiene `/Root` o no apunta a un diccionario.
    #[error("missing or invalid document catalog (/Root)")]
    InvalidCatalog,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn document_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<Document>();
    }
}
