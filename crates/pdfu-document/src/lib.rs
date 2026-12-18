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
//! Los documentos cifrados se descifran de forma transparente: con la
//! contraseña de usuario vacía, la habitual, o con la que se indique
//! ([`Document::open_with_password`]).
//!
//! Estado: hito M2. Catálogo, árbol de páginas con herencia de atributos,
//! descifrado, metadatos (Info y XMP), marcadores, destinos y etiquetas de
//! página.

mod date;
mod destination;
mod geometry;
mod metadata;
mod outline;
mod page;
mod page_label;
mod page_tree;
mod text;
mod tree;

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use pdfu_syntax::{Dictionary, EncryptionStatus, File, ObjectId, SyntaxError, Version};

pub use date::PdfDate;
pub use destination::{Destination, NamedDestinations, RemoteDestination, Target, View};
pub use geometry::{Rect, Rotation};
pub use metadata::{DocumentInfo, Metadata, Xmp, XmpError};
pub use outline::{MAX_DEPTH as MAX_OUTLINE_DEPTH, OutlineItem};
pub use page::Page;
pub use page_label::{LabelRange, MAX_LETTERS, MAX_ROMAN, NumberingStyle, PageLabels};
pub use pdfu_syntax::{Cipher, Encryption, Permissions};
pub use text::decode_text_string;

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
    /// Se calcula la primera vez que se pide: abrir un documento no paga el
    /// XMP ni los marcadores.
    lazy: Arc<Lazy>,
}

/// Partes del documento que se leen bajo demanda, una sola vez.
#[derive(Default)]
struct Lazy {
    metadata: OnceLock<Metadata>,
    page_index: OnceLock<HashMap<ObjectId, usize>>,
    named_destinations: OnceLock<NamedDestinations>,
    outline: OnceLock<Vec<OutlineItem>>,
    page_labels: OnceLock<PageLabels>,
}

impl Document {
    /// Analiza un documento a partir de sus bytes. Si está cifrado, prueba
    /// la contraseña de usuario vacía.
    ///
    /// # Errors
    ///
    /// [`DocumentError::Syntax`] si los bytes no son un PDF legible,
    /// [`DocumentError::InvalidCatalog`] si no tiene catálogo y
    /// [`DocumentError::PasswordRequired`] o
    /// [`DocumentError::UnsupportedEncryption`] si está cifrado y no se puede
    /// descifrar.
    pub fn from_bytes(data: impl Into<Arc<[u8]>>) -> Result<Self, DocumentError> {
        Self::from_file(File::parse(data)?)
    }

    /// Como [`Document::from_bytes`], con `password` como contraseña de
    /// usuario o de propietario.
    ///
    /// # Errors
    ///
    /// Los de [`Document::from_bytes`]; una contraseña incorrecta da
    /// [`DocumentError::PasswordRequired`].
    pub fn from_bytes_with_password(
        data: impl Into<Arc<[u8]>>,
        password: &str,
    ) -> Result<Self, DocumentError> {
        Self::from_file(File::parse_with_password(data, password)?)
    }

    /// Lee y analiza un archivo del disco.
    ///
    /// # Errors
    ///
    /// [`DocumentError::Io`] si no se puede leer el archivo; si no, los de
    /// [`Document::from_bytes`].
    pub fn open(path: impl AsRef<Path>) -> Result<Self, DocumentError> {
        Self::from_bytes(read(path.as_ref())?)
    }

    /// Como [`Document::open`], con `password` como contraseña de usuario o
    /// de propietario.
    ///
    /// # Errors
    ///
    /// Los de [`Document::open`]; una contraseña incorrecta da
    /// [`DocumentError::PasswordRequired`].
    ///
    /// # Examples
    ///
    /// ```
    /// use pdfu_document::{Document, DocumentError};
    ///
    /// # let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/encrypted-aes-256-password.pdf");
    /// assert!(matches!(Document::open(path), Err(DocumentError::PasswordRequired)));
    /// let document = Document::open_with_password(path, "contraseña")?;
    /// assert_eq!(document.page_count(), 1);
    /// # Ok::<(), DocumentError>(())
    /// ```
    pub fn open_with_password(
        path: impl AsRef<Path>,
        password: &str,
    ) -> Result<Self, DocumentError> {
        Self::from_bytes_with_password(read(path.as_ref())?, password)
    }

    /// Documento sobre un archivo ya analizado. Lee el catálogo y el árbol de
    /// páginas; un árbol dañado no impide abrir el documento (ver
    /// [`Document::pages_recovered`]).
    ///
    /// # Errors
    ///
    /// [`DocumentError::PasswordRequired`] o
    /// [`DocumentError::UnsupportedEncryption`] si el archivo está cifrado y
    /// no se puede descifrar, [`DocumentError::InvalidCatalog`] si el trailer
    /// no lleva a un diccionario de catálogo, y [`DocumentError::Syntax`] si
    /// el catálogo no se puede leer.
    pub fn from_file(file: File) -> Result<Self, DocumentError> {
        if let Some(encryption) = file.encryption()
            && !encryption.is_document_readable()
        {
            return Err(match encryption.status() {
                EncryptionStatus::Unsupported(reason) => {
                    DocumentError::UnsupportedEncryption(reason.clone())
                }
                _ => DocumentError::PasswordRequired,
            });
        }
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
            lazy: Arc::default(),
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

    /// Bytes originales compartidos, sin copiarlos: para un motor de
    /// renderizado que lee el archivo por su cuenta.
    pub fn shared_bytes(&self) -> Arc<[u8]> {
        self.file.shared_bytes()
    }

    /// Contraseña con la que se descifró el documento, si está cifrado:
    /// ver [`File::password`].
    pub fn password(&self) -> Option<&str> {
        self.file.password()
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

    /// Metadatos: título, autor, fechas… del diccionario de información y
    /// del XMP. Se leen la primera vez que se piden.
    ///
    /// ```
    /// # let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/metadata.pdf");
    /// let document = pdfu_document::Document::open(path)?;
    /// let metadata = document.metadata();
    /// assert_eq!(metadata.title(), Some("Título — ñandú"));
    /// assert_eq!(
    ///     metadata.creation_date().map(|date| date.to_string()).as_deref(),
    ///     Some("2026-12-17T10:30:00-05:00")
    /// );
    /// # Ok::<(), pdfu_document::DocumentError>(())
    /// ```
    pub fn metadata(&self) -> &Metadata {
        self.lazy
            .metadata
            .get_or_init(|| metadata::read(&self.file, &self.catalog))
    }

    /// Índice de la página cuyo objeto es `id`, si es una página del
    /// documento.
    pub fn page_index(&self, id: ObjectId) -> Option<usize> {
        self.page_indices().get(&id).copied()
    }

    fn page_indices(&self) -> &HashMap<ObjectId, usize> {
        self.lazy.page_index.get_or_init(|| {
            let mut indices = HashMap::with_capacity(self.pages.len());
            for (index, page) in self.pages.iter().enumerate() {
                if let Some(id) = page.id() {
                    // Una página repetida en el árbol: vale la primera.
                    indices.entry(id).or_insert(index);
                }
            }
            indices
        })
    }

    /// Destinos con nombre (`/Names /Dests` y `/Dests`). Se leen la primera
    /// vez que se piden.
    pub fn named_destinations(&self) -> &NamedDestinations {
        self.lazy.named_destinations.get_or_init(|| {
            destination::read_named(
                &self.file,
                &self.catalog,
                self.page_indices(),
                self.pages.len(),
            )
        })
    }

    /// Marcadores de primer nivel, con sus hijos. Vacío si no tiene. Se leen
    /// la primera vez que se piden; los destinos con nombre ya vienen
    /// resueltos.
    ///
    /// ```
    /// use pdfu_document::{Destination, Target, View};
    ///
    /// # let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/outline.pdf");
    /// let document = pdfu_document::Document::open(path)?;
    /// let first = &document.outline()[0];
    /// assert_eq!(first.title, "Capítulo 1");
    /// assert_eq!(
    ///     first.target,
    ///     Some(Target::Destination(Destination { page: 0, view: View::Fit }))
    /// );
    /// # Ok::<(), pdfu_document::DocumentError>(())
    /// ```
    pub fn outline(&self) -> &[OutlineItem] {
        self.lazy.outline.get_or_init(|| {
            let resolver = destination::Resolver {
                file: &self.file,
                page_index: self.page_indices(),
                page_count: self.pages.len(),
                named: Some(self.named_destinations()),
            };
            outline::read(&resolver, &self.catalog)
        })
    }

    /// Etiquetas de página (`/PageLabels`): «i», «ii», «1»… Vacías si el
    /// documento no tiene. Se leen la primera vez que se piden.
    pub fn page_labels(&self) -> &PageLabels {
        self.lazy
            .page_labels
            .get_or_init(|| page_label::read(&self.file, &self.catalog, self.pages.len()))
    }

    /// Etiqueta de la página `index` (desde 0), si tiene: ver
    /// [`PageLabels::label`].
    pub fn page_label(&self, index: usize) -> Option<String> {
        self.page_labels().label(index)
    }

    /// El archivo está cifrado. Un documento abierto siempre se puede leer:
    /// ver [`Document::encryption`].
    pub fn is_encrypted(&self) -> bool {
        self.file.encryption().is_some()
    }

    /// Cifrado del archivo: algoritmo, permisos y contraseña con que se abrió.
    pub fn encryption(&self) -> Option<&Encryption> {
        self.file.encryption()
    }
}

fn read(path: &Path) -> Result<Vec<u8>, DocumentError> {
    std::fs::read(path).map_err(|source| DocumentError::Io {
        path: path.to_path_buf(),
        source,
    })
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
    /// El documento está cifrado y la contraseña falta o es incorrecta.
    #[error("the document is encrypted and needs a password")]
    PasswordRequired,
    /// El documento está cifrado de una forma que pdfu no sabe descifrar.
    #[error("unsupported encryption: {0}")]
    UnsupportedEncryption(String),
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
