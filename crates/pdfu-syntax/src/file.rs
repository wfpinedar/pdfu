//! Archivo PDF abierto a nivel de objetos, con carga perezosa.

use std::collections::HashMap;
use std::fmt;
use std::ops::Deref;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::error::{SyntaxError, SyntaxErrorKind};
use crate::header::{Header, Version, parse_header};
use crate::object::{Dictionary, Object, ObjectId, Stream};
use crate::parser::Parser;
use crate::xref::{Xref, XrefEntry, find_startxref, read_xref_chain};

/// Archivo PDF abierto a nivel sintáctico.
///
/// Al abrirlo solo se leen la cabecera, la xref y el trailer. Cada objeto se
/// analiza la primera vez que se pide y queda en caché. Es `Send + Sync`: se
/// puede compartir entre hilos (p. ej. con `Arc<File>`).
///
/// ```
/// # fn main() -> Result<(), pdfu_syntax::SyntaxError> {
/// # let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/minimal.pdf")).unwrap();
/// let file = pdfu_syntax::File::parse(bytes)?;
/// let root = file.trailer().get(b"Root").and_then(|r| r.as_reference()).unwrap();
/// let catalog = file.get(root)?;
/// assert_eq!(catalog.as_dict().unwrap().get(b"Type").unwrap().as_name().unwrap(), b"Catalog".as_slice());
/// # Ok(())
/// # }
/// ```
pub struct File {
    data: Arc<[u8]>,
    header: Header,
    xref: Xref,
    trailer: Dictionary,
    cache: Mutex<HashMap<ObjectId, Arc<Object>>>,
}

impl File {
    /// Abre un PDF a partir de sus bytes.
    ///
    /// # Errors
    ///
    /// Cabecera inválida, `startxref` ausente o xref ilegible.
    pub fn parse(data: impl Into<Arc<[u8]>>) -> Result<Self, SyntaxError> {
        let data = data.into();
        let header = parse_header(&data)?;
        let startxref = find_startxref(&data)?;
        let (xref, trailer) = read_xref_chain(&data, startxref, header.offset)?;
        Ok(Self {
            data,
            header,
            xref,
            trailer,
            cache: Mutex::default(),
        })
    }

    /// Cabecera del archivo.
    pub fn header(&self) -> Header {
        self.header
    }

    /// Versión declarada en la cabecera.
    pub fn version(&self) -> Version {
        self.header.version
    }

    /// Trailer (fusionado a lo largo de la cadena `/Prev`).
    pub fn trailer(&self) -> &Dictionary {
        &self.trailer
    }

    /// Tabla de referencias cruzadas.
    pub fn xref(&self) -> &Xref {
        &self.xref
    }

    /// Bytes originales.
    pub fn bytes(&self) -> &[u8] {
        &self.data
    }

    /// Datos codificados (sin aplicar filtros) de un stream de este archivo.
    ///
    /// Devuelve `None` si el rango no pertenece a este archivo.
    pub fn raw_stream_data(&self, stream: &Stream) -> Option<&[u8]> {
        self.data.get(stream.raw_range())
    }

    /// Objeto indirecto, leído bajo demanda y cacheado.
    ///
    /// Una referencia a un objeto inexistente o libre vale `null` (§7.3.10).
    ///
    /// # Errors
    ///
    /// Si el objeto existe en la xref pero no se puede leer.
    pub fn get(&self, id: ObjectId) -> Result<Arc<Object>, SyntaxError> {
        self.load(id, &mut Vec::new())
    }

    /// Si `object` es una referencia, la resuelve; si no, lo devuelve tal cual.
    ///
    /// # Errors
    ///
    /// Los de [`File::get`].
    pub fn resolve<'o>(&self, object: &'o Object) -> Result<Resolved<'o>, SyntaxError> {
        match object {
            Object::Reference(id) => self.get(*id).map(Resolved::Indirect),
            direct => Ok(Resolved::Direct(direct)),
        }
    }

    /// `stack` contiene los objetos en lectura en esta llamada: detecta ciclos
    /// sin estado compartido entre hilos.
    fn load(&self, id: ObjectId, stack: &mut Vec<ObjectId>) -> Result<Arc<Object>, SyntaxError> {
        if let Some(cached) = self.cache().get(&id) {
            return Ok(Arc::clone(cached));
        }

        let object = match self.xref.get(id.number) {
            Some(XrefEntry::InUse { offset, generation }) if generation == id.generation => {
                if stack.contains(&id) {
                    return Err(SyntaxError::new(
                        SyntaxErrorKind::ReferenceCycle(id),
                        offset,
                    ));
                }
                stack.push(id);
                let parsed = self.parse_object_at(id, offset, stack);
                stack.pop();
                parsed?
            }
            _ => Object::Null,
        };

        let object = Arc::new(object);
        Ok(Arc::clone(self.cache().entry(id).or_insert(object)))
    }

    fn parse_object_at(
        &self,
        id: ObjectId,
        offset: usize,
        stack: &mut Vec<ObjectId>,
    ) -> Result<Object, SyntaxError> {
        let first = self.parse_indirect_at(id, offset, stack);
        if first.is_err() && self.header.offset > 0 {
            // Offsets relativos a la cabecera en archivos con basura delante.
            if let Ok(object) = self.parse_indirect_at(id, offset + self.header.offset, stack) {
                return Ok(object);
            }
        }
        first
    }

    fn parse_indirect_at(
        &self,
        id: ObjectId,
        offset: usize,
        stack: &mut Vec<ObjectId>,
    ) -> Result<Object, SyntaxError> {
        if offset >= self.data.len() {
            return Err(SyntaxError::new(SyntaxErrorKind::UnexpectedEof, offset));
        }
        let mut resolve_length = |length_id: ObjectId| {
            self.load(length_id, stack)
                .ok()
                .and_then(|object| object.as_integer())
                .and_then(|length| usize::try_from(length).ok())
        };
        let (found, object) = Parser::at(&self.data, offset)
            .with_length_resolver(&mut resolve_length)
            .parse_indirect_object()?;
        if found != id {
            return Err(SyntaxError::new(
                SyntaxErrorKind::ObjectMismatch {
                    expected: id,
                    found,
                },
                offset,
            ));
        }
        Ok(object)
    }

    fn cache(&self) -> MutexGuard<'_, HashMap<ObjectId, Arc<Object>>> {
        // La caché solo contiene objetos completos: sigue siendo válida
        // aunque otro hilo haya entrado en pánico con el lock tomado.
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl fmt::Debug for File {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("File")
            .field("version", &self.header.version)
            .field("byte_len", &self.data.len())
            .field("xref_entries", &self.xref.len())
            .finish_non_exhaustive()
    }
}

/// Resultado de [`File::resolve`]: el objeto directo prestado o el indirecto
/// compartido. Se usa como `&Object` gracias a `Deref`.
#[derive(Debug, Clone)]
pub enum Resolved<'o> {
    /// El objeto ya era directo.
    Direct(&'o Object),
    /// Objeto indirecto obtenido de la caché.
    Indirect(Arc<Object>),
}

impl Deref for Resolved<'_> {
    type Target = Object;

    fn deref(&self) -> &Object {
        match self {
            Self::Direct(object) => object,
            Self::Indirect(object) => object,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<File>();
    }
}
