//! Archivo PDF abierto a nivel de objetos, con carga perezosa.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;
use std::ops::Deref;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use crate::crypt::{Encryption, Security};
use crate::error::{SyntaxError, SyntaxErrorKind};
use crate::filter::{DecodeLimits, Decoded, FilterStep, decode_cow};
use crate::header::{Header, MARKER, Version, parse_header};
use crate::object::{Dictionary, Name, Object, ObjectId, Stream};
use crate::objstm::ObjectStream;
use crate::parser::{Parser, endstream_positions};
use crate::recovery::{Scan, scan};
use crate::xref::{CHAIN_KEYS, STREAM_KEYS, Xref, XrefEntry, find_startxref, read_xref_chain};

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
    /// Object streams ya decodificados, por número: evita descomprimir el
    /// mismo stream una vez por cada objeto que contiene.
    object_streams: Mutex<HashMap<u32, Arc<ObjectStream>>>,
    /// Escaneo de objetos del archivo, hecho solo si hace falta.
    scan: OnceLock<Scan>,
    /// Posiciones de todos los `endstream`, calculadas la primera vez que un
    /// stream tiene `/Length` incorrecto.
    endstreams: OnceLock<Vec<usize>>,
    /// La xref se reconstruyó escaneando el archivo.
    recovered: bool,
    /// Descifrado, si el trailer tiene `/Encrypt`.
    security: Option<Security>,
}

impl File {
    /// Abre un PDF a partir de sus bytes.
    ///
    /// Si `startxref` o la xref no se pueden leer, o `/Root` no lleva a un
    /// catálogo con su árbol de páginas (`/Pages`), la xref se reconstruye
    /// escaneando el archivo (ver [`File::is_recovered`]). Si al reconstruir
    /// no aparece un catálogo, se conserva la xref leída.
    ///
    /// Un archivo sin cabecera `%PDF-x.y` válida se abre igualmente si tiene
    /// una xref legible o un catálogo localizable, como hacen los lectores
    /// habituales; su versión se toma como 1.7.
    ///
    /// Un archivo cifrado se abre con la contraseña de usuario vacía, la
    /// habitual. Si no es la suya, se abre igualmente, pero sin descifrar:
    /// ver [`File::encryption`] y [`File::parse_with_password`].
    ///
    /// # Errors
    ///
    /// Xref ilegible y sin catálogo localizable al escanear: se devuelve el
    /// error de la cabecera si era inválida y, si no, el de la xref.
    pub fn parse(data: impl Into<Arc<[u8]>>) -> Result<Self, SyntaxError> {
        Self::parse_with_password(data, "")
    }

    /// Como [`File::parse`], probando `password` como contraseña de usuario
    /// y, si no lo es, como contraseña de propietario. En archivos sin
    /// cifrar se ignora.
    ///
    /// Una contraseña incorrecta no es un error: el archivo queda en estado
    /// [`EncryptionStatus::PasswordRequired`](crate::EncryptionStatus::PasswordRequired).
    ///
    /// # Errors
    ///
    /// Los de [`File::parse`].
    ///
    /// # Examples
    ///
    /// ```
    /// # fn main() -> Result<(), pdfu_syntax::SyntaxError> {
    /// use pdfu_syntax::{EncryptionStatus, File};
    ///
    /// # let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/encrypted-rc4-128.pdf")).unwrap();
    /// let locked = File::parse(bytes.clone())?;
    /// assert_eq!(locked.encryption().unwrap().status(), &EncryptionStatus::PasswordRequired);
    ///
    /// let file = File::parse_with_password(bytes, "usuario")?;
    /// assert_eq!(file.encryption().unwrap().status(), &EncryptionStatus::UserPassword);
    /// # Ok(())
    /// # }
    /// ```
    pub fn parse_with_password(
        data: impl Into<Arc<[u8]>>,
        password: &str,
    ) -> Result<Self, SyntaxError> {
        let data = data.into();
        let error = match parse_header(&data) {
            Ok(header) => return Self::open(data, header, password),
            Err(error) => error,
        };
        // Sin cabecera, o con una ilegible: se asume 1.7 en el sitio del
        // marcador, si lo hay.
        let offset = match error.kind() {
            SyntaxErrorKind::MissingHeader => 0,
            _ => error.offset().saturating_sub(MARKER.len()),
        };
        let header = Header {
            version: Version::PDF_1_7,
            offset,
        };
        match Self::open(data, header, password) {
            Ok(file) => {
                tracing::warn!(%error, "invalid header, assuming PDF 1.7");
                Ok(file)
            }
            Err(_) => Err(error),
        }
    }

    fn open(data: Arc<[u8]>, header: Header, password: &str) -> Result<Self, SyntaxError> {
        let read = find_startxref(&data)
            .and_then(|startxref| read_xref_chain(&data, startxref, header.offset));

        match read {
            Ok((xref, trailer)) => {
                let mut file = Self::new(data, header, xref, trailer);
                file.install_security(password);
                // Sin la contraseña no se puede comprobar el catálogo si está
                // en un object stream: se confía en la xref.
                if file.is_locked() || file.has_page_tree() {
                    return Ok(file);
                }
                // Una xref que se lee pero no lleva al catálogo o a sus
                // páginas suele tener entradas corruptas o incompletas (p. ej.
                // tras una conversión de texto o una actualización mal hecha).
                tracing::warn!(
                    "/Root does not lead to a catalog with pages, rebuilding the cross-reference table"
                );
                Ok(Self::reconstruct(Arc::clone(&file.data), header, password).unwrap_or(file))
            }
            Err(error) => {
                tracing::warn!(%error, "unreadable cross-reference table, rebuilding it");
                Self::reconstruct(data, header, password).ok_or(error)
            }
        }
    }

    fn new(data: Arc<[u8]>, header: Header, xref: Xref, trailer: Dictionary) -> Self {
        Self {
            data,
            header,
            xref,
            trailer,
            cache: Mutex::default(),
            object_streams: Mutex::default(),
            scan: OnceLock::new(),
            endstreams: OnceLock::new(),
            recovered: false,
            security: None,
        }
    }

    /// Si el trailer tiene `/Encrypt`, lee el diccionario de cifrado (aún sin
    /// descifrar nada) y autentica `password`. Vacía las cachés: lo leído
    /// hasta aquí no estaba descifrado.
    fn install_security(&mut self, password: &str) {
        let Some(entry) = self.trailer.get(b"Encrypt").cloned() else {
            return;
        };
        let encrypt_id = entry.as_reference();
        let stack = &mut Vec::new();
        let security = match self.resolve_nested(&entry, 3, stack) {
            // `/Encrypt null` o una referencia a un objeto inexistente.
            Ok(Object::Null) => return,
            Ok(Object::Dictionary(dict)) => {
                let first_id = self
                    .trailer
                    .get(b"ID")
                    .and_then(|id| self.resolve_nested(id, 1, stack).ok())
                    .and_then(|id| {
                        id.as_array()
                            .and_then(|ids| ids.first())
                            .and_then(Object::as_string)
                            .map(|first| first.as_bytes().to_vec())
                    })
                    .unwrap_or_default();
                Security::new(&dict, encrypt_id, &first_id, password)
            }
            Ok(_) | Err(_) => Security::unreadable(encrypt_id),
        };
        tracing::debug!(status = %security.info().status(), "encrypted file");
        self.security = Some(security);
        lock(&self.cache).clear();
        lock(&self.object_streams).clear();
    }

    /// Cifrado, si el archivo lo está, con el resultado de autenticar la
    /// contraseña.
    pub fn encryption(&self) -> Option<&Encryption> {
        self.security.as_ref().map(Security::info)
    }

    /// Cifrado y sin clave: la contraseña no se aceptó o el cifrado no está
    /// soportado.
    fn is_locked(&self) -> bool {
        self.security.as_ref().is_some_and(Security::is_locked)
    }

    /// Reconstruye la xref y el trailer escaneando el archivo. Devuelve
    /// `None` si no encuentra un catálogo (salvo que el archivo esté cifrado
    /// y no se pueda descifrar: entonces el catálogo puede estar en un object
    /// stream ilegible).
    fn reconstruct(data: Arc<[u8]>, header: Header, password: &str) -> Option<Self> {
        let scan = scan(&data);
        let mut xref = Xref::default();
        xref.insert_if_absent(0, XrefEntry::Free);
        for (&number, &(id, offset)) in &scan.objects {
            xref.insert_if_absent(
                number,
                XrefEntry::InUse {
                    offset,
                    generation: id.generation,
                },
            );
        }

        // Candidatos a trailer: los diccionarios `trailer` y los xref streams.
        let mut trailers: Vec<(usize, Dictionary)> = scan
            .trailers
            .iter()
            .filter_map(|&pos| match Parser::at(&data, pos).parse_object() {
                Ok(Object::Dictionary(dict)) => Some((pos, dict)),
                _ => None,
            })
            .collect();
        let objects: Vec<(ObjectId, usize)> = scan.objects.values().copied().collect();

        let mut file = Self::new(data, header, xref, Dictionary::new());
        file.recovered = true;
        file.scan = OnceLock::from(scan);

        // Xref streams (candidatos a trailer) y object streams. Los
        // diccionarios de stream se leen sin descifrar: no hace falta.
        let mut object_streams = Vec::new();
        for (id, offset) in objects {
            let Some(stream) = file.get(id).ok().and_then(|o| o.as_stream().cloned()) else {
                continue;
            };
            match stream
                .dict
                .get(b"Type")
                .and_then(Object::as_name)
                .map(Name::as_bytes)
            {
                Some(b"XRef") => trailers.push((offset, stream.dict)),
                Some(b"ObjStm") if id.generation == 0 => object_streams.push(id.number),
                _ => {}
            }
        }

        // Trailer: del más antiguo al más reciente; lo nuevo manda.
        trailers.sort_by_key(|&(pos, _)| pos);
        for (_, dict) in trailers {
            for (key, value) in dict.iter() {
                let key_bytes = key.as_bytes();
                if !CHAIN_KEYS.contains(&key_bytes) && !STREAM_KEYS.contains(&key_bytes) {
                    file.trailer.insert(key.clone(), value.clone());
                }
            }
        }
        // Con el trailer ya se sabe si hay que descifrar los object streams.
        file.install_security(password);

        // Los objetos comprimidos solo aparecen dentro de sus object streams.
        let mut compressed = Vec::new();
        for number in object_streams {
            if let Ok(objstm) = file.object_stream(number, &mut Vec::new()) {
                compressed.extend(
                    objstm
                        .numbers()
                        .filter(|&(object, _)| object > 0)
                        .map(|(object, index)| (object, number, index)),
                );
            }
        }
        for (number, stream, index) in compressed {
            file.xref
                .insert_if_absent(number, XrefEntry::Compressed { stream, index });
        }

        if !file.is_catalog(file.trailer.get(b"Root")) {
            let ids: Vec<ObjectId> = file.xref.iter().filter_map(entry_id).collect();
            let catalog = ids
                .into_iter()
                .filter(|&id| file.is_catalog(Some(&Object::Reference(id))))
                .last();
            match catalog {
                Some(catalog) => {
                    tracing::warn!(%catalog, "using a catalog found by scanning as /Root");
                    file.trailer
                        .insert(Name::from("Root"), Object::Reference(catalog));
                }
                None if file.is_locked() => {}
                None => return None,
            }
        }
        let size = file
            .xref
            .iter()
            .map(|(number, _)| number)
            .max()
            .unwrap_or(0);
        file.trailer
            .insert(Name::from("Size"), Object::Integer(i64::from(size) + 1));
        Some(file)
    }

    /// `/Root` lleva a un catálogo cuyo `/Pages` es un diccionario.
    fn has_page_tree(&self) -> bool {
        let Some(root) = self.trailer.get(b"Root") else {
            return false;
        };
        if !self.is_catalog(Some(root)) {
            return false;
        }
        self.resolve(root)
            .ok()
            .and_then(|catalog| {
                let pages = catalog.as_dict()?.get(b"Pages")?.clone();
                let pages = self.resolve(&pages).ok()?;
                Some(pages.as_dict().is_some())
            })
            .unwrap_or(false)
    }

    /// `root` es un catálogo (`/Type /Catalog` o `/Pages`): normalmente una
    /// referencia, aunque algunos productores lo escriben directo en el
    /// trailer.
    fn is_catalog(&self, root: Option<&Object>) -> bool {
        let is_catalog = |dict: &Dictionary| {
            dict.get(b"Type")
                .and_then(Object::as_name)
                .is_some_and(|name| name.as_bytes() == b"Catalog")
                || dict.contains_key(b"Pages")
        };
        match root {
            Some(Object::Reference(id)) => self
                .get(*id)
                .is_ok_and(|object| object.as_dict().is_some_and(is_catalog)),
            Some(Object::Dictionary(dict)) => is_catalog(dict),
            _ => false,
        }
    }

    /// La xref se reconstruyó escaneando el archivo, porque la original no
    /// se podía leer o no tenía `/Root`. Los offsets de la xref son entonces
    /// los encontrados al escanear.
    pub fn is_recovered(&self) -> bool {
        self.recovered
    }

    /// Cabecera del archivo.
    pub fn header(&self) -> Header {
        self.header
    }

    /// Versión declarada en la cabecera (1.7 si no había cabecera válida).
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

    /// Bytes originales compartidos, sin copiarlos: para pasárselos a otro
    /// lector del mismo archivo, como un motor de renderizado.
    pub fn shared_bytes(&self) -> Arc<[u8]> {
        Arc::clone(&self.data)
    }

    /// Contraseña con la que se descifró el archivo, si está cifrado y se
    /// pudo descifrar (puede ser la vacía), tal como la usa el manejador de
    /// seguridad: en R5 y R6, normalizada con `SASLprep` si así se aceptó.
    /// Sirve a otros lectores que vuelven a abrir los mismos bytes, como un
    /// motor de renderizado. No aparece en `Debug`.
    ///
    /// ```
    /// # let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/encrypted-rc4-128.pdf")).unwrap();
    /// let file = pdfu_syntax::File::parse_with_password(bytes.clone(), "usuario")?;
    /// assert_eq!(file.password(), Some("usuario"));
    /// assert_eq!(pdfu_syntax::File::parse(bytes)?.password(), None, "locked");
    /// # Ok::<(), pdfu_syntax::SyntaxError>(())
    /// ```
    pub fn password(&self) -> Option<&str> {
        self.security.as_ref().and_then(Security::password)
    }

    /// Datos codificados (sin aplicar filtros) de un stream de este archivo.
    /// En un archivo cifrado siguen cifrados.
    ///
    /// Devuelve `None` si el rango no pertenece a este archivo.
    pub fn raw_stream_data(&self, stream: &Stream) -> Option<&[u8]> {
        self.data.get(stream.raw_range())
    }

    /// Datos de un stream de este archivo tras aplicar `/Filter` y
    /// `/DecodeParms`, con los límites por defecto.
    ///
    /// La cadena se detiene en los códecs de imagen (ver [`Decoded::remaining`]).
    /// En un archivo cifrado, los datos se descifran antes de aplicar los
    /// filtros.
    ///
    /// # Errors
    ///
    /// El stream no pertenece a este archivo, sus entradas de filtro no se
    /// pueden leer, los datos no se pueden decodificar
    /// ([`SyntaxErrorKind::Filter`]) o están cifrados y no se pueden
    /// descifrar ([`SyntaxErrorKind::EncryptedData`]); con el offset del
    /// inicio de los datos.
    ///
    /// # Examples
    ///
    /// ```
    /// # fn main() -> Result<(), pdfu_syntax::SyntaxError> {
    /// # let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/filters.pdf")).unwrap();
    /// let file = pdfu_syntax::File::parse(bytes)?;
    /// let contents = file.get(pdfu_syntax::ObjectId::new(4, 0))?;
    /// let decoded = file.decode_stream(contents.as_stream().unwrap())?;
    /// assert!(decoded.data.starts_with(b"BT"));
    /// # Ok(())
    /// # }
    /// ```
    pub fn decode_stream(&self, stream: &Stream) -> Result<Decoded<'_>, SyntaxError> {
        self.decode_stream_with(stream, DecodeLimits::default())
    }

    /// Como [`File::decode_stream`], con límites propios.
    ///
    /// # Errors
    ///
    /// Los de [`File::decode_stream`].
    pub fn decode_stream_with(
        &self,
        stream: &Stream,
        limits: DecodeLimits,
    ) -> Result<Decoded<'_>, SyntaxError> {
        self.decode_stream_inner(stream, limits, &mut Vec::new())
    }

    /// `stack`: objetos en lectura (ver [`File::load`]). Hace falta porque los
    /// filtros de un object stream pueden referirse a objetos de dentro.
    fn decode_stream_inner(
        &self,
        stream: &Stream,
        limits: DecodeLimits,
        stack: &mut Vec<ObjectId>,
    ) -> Result<Decoded<'_>, SyntaxError> {
        let offset = stream.raw_range().start;
        let raw = self
            .raw_stream_data(stream)
            .ok_or_else(|| SyntaxError::new(SyntaxErrorKind::UnexpectedEof, offset))?;
        let filter = self.resolve_filter_entry(stream.dict.get(b"Filter"), stack)?;
        let params = self.resolve_filter_entry(stream.dict.get(b"DecodeParms"), stack)?;

        let filter_error = |error| SyntaxError::new(SyntaxErrorKind::Filter(error), offset);
        let mut steps =
            FilterStep::chain(filter.as_ref(), params.as_ref()).map_err(filter_error)?;
        let data = match &self.security {
            Some(security) => security
                .stream_data(stream, &mut steps, raw)
                .ok_or_else(|| SyntaxError::new(SyntaxErrorKind::EncryptedData, offset))?,
            None => Cow::Borrowed(raw),
        };
        decode_cow(data, &steps, limits).map_err(filter_error)
    }

    /// Deja sin referencias una entrada `/Filter` o `/DecodeParms`: el valor,
    /// los elementos de un array y los valores de los diccionarios.
    fn resolve_filter_entry(
        &self,
        entry: Option<&Object>,
        stack: &mut Vec<ObjectId>,
    ) -> Result<Option<Object>, SyntaxError> {
        entry
            .map(|entry| self.resolve_nested(entry, 2, stack))
            .transpose()
    }

    fn resolve_nested(
        &self,
        object: &Object,
        depth: u8,
        stack: &mut Vec<ObjectId>,
    ) -> Result<Object, SyntaxError> {
        let resolved = match object {
            Object::Reference(id) => Resolved::Indirect(self.load(*id, stack)?),
            direct => Resolved::Direct(direct),
        };
        let Some(depth) = depth.checked_sub(1) else {
            return Ok(Object::clone(&resolved));
        };
        Ok(match &*resolved {
            Object::Array(items) => Object::Array(
                items
                    .iter()
                    .map(|item| self.resolve_nested(item, depth, stack))
                    .collect::<Result<_, _>>()?,
            ),
            Object::Dictionary(dict) => Object::Dictionary(
                dict.iter()
                    .map(|(key, value)| {
                        Ok((key.clone(), self.resolve_nested(value, depth, stack)?))
                    })
                    .collect::<Result<_, SyntaxError>>()?,
            ),
            other => other.clone(),
        })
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

        let entry = self.xref.get(id.number);
        let readable = match entry {
            Some(XrefEntry::InUse { generation, .. }) => generation == id.generation,
            // Los objetos comprimidos tienen siempre generación 0 (§7.5.8.3).
            Some(XrefEntry::Compressed { .. }) => id.generation == 0,
            _ => false,
        };
        let object = if readable {
            if stack.contains(&id) {
                let offset = match entry {
                    Some(XrefEntry::InUse { offset, .. }) => offset,
                    _ => 0,
                };
                return Err(SyntaxError::new(
                    SyntaxErrorKind::ReferenceCycle(id),
                    offset,
                ));
            }
            stack.push(id);
            let parsed = match entry {
                Some(XrefEntry::InUse { offset, .. }) => self
                    .parse_object_at(id, offset, stack)
                    .or_else(|error| self.parse_rescanned(id, Some(offset), error, stack))
                    .map(|object| self.decrypt(id, object)),
                // Un object stream se descifra entero: sus objetos no.
                Some(XrefEntry::Compressed { stream, index }) => match self
                    .object_stream(stream, stack)
                    .and_then(|objstm| objstm.object(id.number, index))
                {
                    Ok(object) => Ok(object),
                    Err(error) => self
                        .parse_rescanned(id, None, error, stack)
                        .map(|object| self.decrypt(id, object)),
                },
                _ => Ok(Object::Null),
            };
            stack.pop();
            parsed?
        } else {
            Object::Null
        };

        let object = Arc::new(object);
        Ok(Arc::clone(self.cache().entry(id).or_insert(object)))
    }

    /// Descifra los strings de un objeto indirecto leído del archivo.
    fn decrypt(&self, id: ObjectId, mut object: Object) -> Object {
        if let Some(security) = &self.security {
            security.decrypt_object(id, &mut object);
        }
        object
    }

    /// Último recurso para un objeto que no se pudo leer donde dice la xref
    /// (`error`): buscarlo en el escaneo del archivo, que se hace una sola
    /// vez, al primer fallo. `xref_offset` es el offset de una entrada en uso;
    /// `None` para una comprimida cuyo object stream no sirve (hay
    /// productores que declaran comprimidos objetos que escribieron sueltos).
    ///
    /// Si el offset de una entrada en uso apunta a otro objeto o fuera del
    /// archivo y el escaneo confirma que el objeto no está definido en
    /// ninguna parte, es una referencia a un objeto inexistente: se lee como
    /// `null` (§7.3.10), igual que en los lectores habituales. En cualquier
    /// otro caso se devuelve `error`.
    fn parse_rescanned(
        &self,
        id: ObjectId,
        xref_offset: Option<usize>,
        error: SyntaxError,
        stack: &mut Vec<ObjectId>,
    ) -> Result<Object, SyntaxError> {
        let scan = self.scan.get_or_init(|| scan(&self.data));
        match scan.offset_of(id) {
            Some(found) if Some(found) != xref_offset => {
                let object = self
                    .parse_indirect_at(id, found, stack)
                    .map_err(|_| error)?;
                tracing::warn!(%id, ?xref_offset, found, "object found by scanning the file");
                Ok(object)
            }
            None if xref_offset.is_some_and(|offset| {
                matches!(error.kind(), SyntaxErrorKind::ObjectMismatch { .. })
                    || offset >= self.data.len()
            }) =>
            {
                tracing::warn!(%id, ?xref_offset, "object not defined in the file, read as null");
                Ok(Object::Null)
            }
            Some(_) | None => Err(error),
        }
    }

    /// Object stream `number`, decodificado y cacheado.
    fn object_stream(
        &self,
        number: u32,
        stack: &mut Vec<ObjectId>,
    ) -> Result<Arc<ObjectStream>, SyntaxError> {
        if let Some(cached) = lock(&self.object_streams).get(&number) {
            return Ok(Arc::clone(cached));
        }

        let id = ObjectId::new(number, 0);
        // Un object stream no puede estar dentro de otro (§7.5.7): debe ser
        // una entrada en uso normal.
        let Some(XrefEntry::InUse { offset, .. }) = self.xref.get(number) else {
            return Err(SyntaxError::new(
                SyntaxErrorKind::InvalidObjectStream(id),
                0,
            ));
        };
        let invalid = || SyntaxError::new(SyntaxErrorKind::InvalidObjectStream(id), offset);

        let object = self.load(id, stack)?;
        let stream = object.as_stream().ok_or_else(invalid)?;
        let dict = &stream.dict;
        if dict
            .get(b"Type")
            .and_then(Object::as_name)
            .is_some_and(|name| name.as_bytes() != b"ObjStm")
        {
            return Err(invalid());
        }
        let mut integer = |key: &[u8]| -> Result<usize, SyntaxError> {
            let value = dict.get(key).ok_or_else(invalid)?;
            let value = match value {
                Object::Reference(ref_id) => self.load(*ref_id, stack)?.as_integer(),
                direct => direct.as_integer(),
            };
            value
                .and_then(|v| usize::try_from(v).ok())
                .ok_or_else(invalid)
        };
        let count = integer(b"N")?;
        let first = integer(b"First")?;

        let decoded = self.decode_stream_inner(stream, DecodeLimits::default(), stack)?;
        if !decoded.is_complete() {
            return Err(invalid());
        }
        let objstm = Arc::new(ObjectStream::parse(
            id,
            decoded.data.into_owned(),
            count,
            first,
        )?);
        Ok(Arc::clone(
            lock(&self.object_streams).entry(number).or_insert(objstm),
        ))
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
        let find_endstream = |start: usize| {
            let index = self
                .endstreams
                .get_or_init(|| endstream_positions(&self.data));
            index
                .get(index.partition_point(|&pos| pos < start))
                .copied()
        };
        let (found, mut object) = Parser::at(&self.data, offset)
            .with_length_resolver(&mut resolve_length)
            .with_endstream_finder(&find_endstream)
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
        if let Object::Stream(stream) = &mut object {
            stream.set_object_id(id);
        }
        Ok(object)
    }

    fn cache(&self) -> MutexGuard<'_, HashMap<ObjectId, Arc<Object>>> {
        lock(&self.cache)
    }
}

/// Las cachés solo contienen valores completos: siguen siendo válidas aunque
/// otro hilo haya entrado en pánico con el lock tomado.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Identificador de una entrada en uso o comprimida de la xref.
fn entry_id((number, entry): (u32, XrefEntry)) -> Option<ObjectId> {
    match entry {
        XrefEntry::InUse { generation, .. } => Some(ObjectId::new(number, generation)),
        XrefEntry::Compressed { .. } => Some(ObjectId::new(number, 0)),
        XrefEntry::Free => None,
    }
}

impl fmt::Debug for File {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("File")
            .field("version", &self.header.version)
            .field("byte_len", &self.data.len())
            .field("xref_entries", &self.xref.len())
            .field("recovered", &self.recovered)
            .field("encryption", &self.encryption())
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
