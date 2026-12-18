//! Descifrado de archivos protegidos con el Standard Security Handler (§7.6),
//! solo lectura (ver ADR 0007).
//!
//! [`crate::File`] autentica la contraseña al abrir y, si la acepta, descifra
//! de forma transparente los strings de cada objeto indirecto y los datos de
//! cada stream. El estado se consulta con [`crate::File::encryption`].

mod cipher;
mod standard;

use std::borrow::Cow;
use std::fmt;

use crate::filter::{Filter, FilterStep};
use crate::object::{Dictionary, Name, Object, ObjectId, PdfString, Stream};
use standard::{Auth, Params};

/// Resultado de la autenticación al abrir un archivo cifrado.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum EncryptionStatus {
    /// Abierto con la contraseña de usuario (a menudo vacía): se aplican los
    /// permisos de [`Encryption::permissions`].
    UserPassword,
    /// Abierto con la contraseña de propietario: acceso completo.
    OwnerPassword,
    /// La contraseña dada (o la vacía) no es válida: los strings quedan
    /// cifrados y los streams no se pueden decodificar.
    PasswordRequired,
    /// Cifrado que pdfu no sabe descifrar (otro manejador de seguridad,
    /// revisión desconocida o diccionario `/Encrypt` dañado). El texto dice
    /// por qué.
    Unsupported(String),
}

impl EncryptionStatus {
    /// La contraseña se aceptó y el contenido es legible.
    pub fn is_unlocked(&self) -> bool {
        matches!(self, Self::UserPassword | Self::OwnerPassword)
    }
}

impl fmt::Display for EncryptionStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UserPassword => f.write_str("user password"),
            Self::OwnerPassword => f.write_str("owner password"),
            Self::PasswordRequired => f.write_str("password required"),
            Self::Unsupported(reason) => write!(f, "unsupported: {reason}"),
        }
    }
}

/// Algoritmo con que se cifran los streams (o los strings, si los streams
/// van en claro).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Cipher {
    /// Nada cifrado (filtro `Identity`).
    Identity,
    /// RC4 con una clave de 40 a 128 bits.
    Rc4 {
        /// Bits de la clave del archivo.
        key_bits: u16,
    },
    /// AES-128 en modo CBC (`AESV2`).
    Aes128,
    /// AES-256 en modo CBC (`AESV3`).
    Aes256,
}

impl fmt::Display for Cipher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Identity => f.write_str("none"),
            Self::Rc4 { key_bits } => write!(f, "RC4 {key_bits}-bit"),
            Self::Aes128 => f.write_str("AES-128"),
            Self::Aes256 => f.write_str("AES-256"),
        }
    }
}

/// Permisos de `/P` (§7.6.4.2, tabla 22).
///
/// Solo son informativos: con la contraseña de propietario se tiene acceso
/// completo, y es la interfaz quien decide cómo respetarlos. En la revisión 2
/// no existen los bits 9 a 12.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Permissions(u32);

impl Permissions {
    /// Todos los permisos.
    pub const ALL: Self = Self(u32::MAX);

    /// Permisos a partir del valor de `/P` como entero de 32 bits.
    pub const fn from_bits(bits: u32) -> Self {
        Self(bits)
    }

    /// Valor de `/P` como entero de 32 bits.
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// Bit `n` de la tabla 22, contando desde 1.
    const fn has(self, n: u32) -> bool {
        self.0 & (1 << (n - 1)) != 0
    }

    /// Imprimir (bit 3), quizá solo en baja calidad: ver
    /// [`Permissions::can_print_high_quality`].
    pub const fn can_print(self) -> bool {
        self.has(3)
    }

    /// Modificar el documento por medios distintos de los bits 6, 9 y 11 (bit 4).
    pub const fn can_modify(self) -> bool {
        self.has(4)
    }

    /// Copiar o extraer texto y gráficos (bit 5).
    pub const fn can_copy(self) -> bool {
        self.has(5)
    }

    /// Añadir o modificar anotaciones y rellenar formularios (bit 6).
    pub const fn can_annotate(self) -> bool {
        self.has(6)
    }

    /// Rellenar formularios existentes (bit 9).
    pub const fn can_fill_forms(self) -> bool {
        self.has(9)
    }

    /// Extraer texto y gráficos para accesibilidad (bit 10).
    pub const fn can_extract_for_accessibility(self) -> bool {
        self.has(10)
    }

    /// Ensamblar: insertar, girar o borrar páginas (bit 11).
    pub const fn can_assemble(self) -> bool {
        self.has(11)
    }

    /// Imprimir en alta calidad (bit 12).
    pub const fn can_print_high_quality(self) -> bool {
        self.has(12)
    }
}

impl fmt::Debug for Permissions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Permissions({:#010X})", self.0)
    }
}

/// Cifrado de un archivo: lo que dice su diccionario `/Encrypt` y el
/// resultado de autenticar la contraseña.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Encryption {
    status: EncryptionStatus,
    handler: Name,
    version: Option<i64>,
    revision: Option<i64>,
    cipher: Option<Cipher>,
    permissions: Permissions,
    encrypt_metadata: bool,
    /// Strings o streams del documento cifrados (no solo los adjuntos).
    contents_encrypted: bool,
}

impl Encryption {
    /// Resultado de la autenticación.
    pub fn status(&self) -> &EncryptionStatus {
        &self.status
    }

    /// El documento se puede leer: la contraseña se aceptó o solo están
    /// cifrados los archivos adjuntos (`/StmF` y `/StrF` identidad, con
    /// `/EFF`), que siguen sin poder decodificarse.
    pub fn is_document_readable(&self) -> bool {
        self.status.is_unlocked()
            || (self.status == EncryptionStatus::PasswordRequired && !self.contents_encrypted)
    }

    /// Manejador de seguridad (`/Filter`): `Standard` es el único soportado.
    pub fn handler(&self) -> &Name {
        &self.handler
    }

    /// Algoritmo (`/V`).
    pub fn version(&self) -> Option<i64> {
        self.version
    }

    /// Revisión del manejador (`/R`).
    pub fn revision(&self) -> Option<i64> {
        self.revision
    }

    /// Algoritmo de cifrado; `None` si el cifrado no está soportado.
    pub fn cipher(&self) -> Option<Cipher> {
        self.cipher
    }

    /// Permisos declarados en `/P` (todos si falta).
    pub fn permissions(&self) -> Permissions {
        self.permissions
    }

    /// Los metadatos XMP también van cifrados (`/EncryptMetadata`).
    pub fn encrypts_metadata(&self) -> bool {
        self.encrypt_metadata
    }
}

/// Método de un filtro de cifrado (`/CFM`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Method {
    Identity,
    Rc4,
    AesV2,
    AesV3,
    /// Filtro no definido o con un método desconocido: no se puede descifrar.
    Unknown,
}

/// Descifrado de un archivo: estado público, clave y filtros de cifrado.
pub(crate) struct Security {
    info: Encryption,
    /// El diccionario `/Encrypt` nunca va cifrado.
    encrypt_id: Option<ObjectId>,
    /// Clave del archivo, si la contraseña se aceptó.
    key: Option<Vec<u8>>,
    /// Contraseña aceptada, en la forma que la usa el manejador (ver
    /// [`Security::password`]).
    password: Option<String>,
    /// Longitud de la clave del archivo en bytes.
    key_len: usize,
    strings: Method,
    streams: Method,
    embedded_files: Method,
    /// Filtros con nombre de `/CF`, para el filtro `/Crypt` de un stream.
    filters: Vec<(Name, Method)>,
}

impl Security {
    /// Lee el diccionario `/Encrypt` (ya sin referencias) y autentica
    /// `password`. `first_id` es el primer elemento de `/ID` del trailer.
    pub(crate) fn new(
        dict: &Dictionary,
        encrypt_id: Option<ObjectId>,
        first_id: &[u8],
        password: &str,
    ) -> Self {
        let mut security = Self {
            info: Encryption {
                status: EncryptionStatus::PasswordRequired,
                handler: dict
                    .get(b"Filter")
                    .and_then(Object::as_name)
                    .cloned()
                    .unwrap_or_else(|| Name::from("Standard")),
                version: integer(dict, b"V"),
                revision: integer(dict, b"R"),
                cipher: None,
                permissions: integer(dict, b"P").map_or(Permissions::ALL, |p| {
                    Permissions(u32::try_from(p.rem_euclid(1 << 32)).unwrap_or(u32::MAX))
                }),
                encrypt_metadata: dict
                    .get(b"EncryptMetadata")
                    .and_then(Object::as_bool)
                    .unwrap_or(true),
                contents_encrypted: true,
            },
            encrypt_id,
            key: None,
            password: None,
            key_len: 0,
            strings: Method::Unknown,
            streams: Method::Unknown,
            embedded_files: Method::Unknown,
            filters: Vec::new(),
        };
        security.info.status = security
            .configure(dict, first_id, password)
            .unwrap_or_else(EncryptionStatus::Unsupported);
        if !matches!(security.info.status, EncryptionStatus::Unsupported(_)) {
            security.info.cipher = Some(security.cipher());
        }
        security.info.contents_encrypted =
            security.strings != Method::Identity || security.streams != Method::Identity;
        security
    }

    /// Diccionario `/Encrypt` ilegible o que no es un diccionario.
    pub(crate) fn unreadable(encrypt_id: Option<ObjectId>) -> Self {
        let mut security = Self::new(&Dictionary::new(), encrypt_id, &[], "");
        security.info.status =
            EncryptionStatus::Unsupported("unreadable /Encrypt dictionary".to_owned());
        security.info.cipher = None;
        security
    }

    /// Interpreta el diccionario y autentica; `Err` con el motivo si el
    /// cifrado no está soportado.
    fn configure(
        &mut self,
        dict: &Dictionary,
        first_id: &[u8],
        password: &str,
    ) -> Result<EncryptionStatus, String> {
        if self.info.handler.as_bytes() != b"Standard" {
            return Err(format!(
                "security handler /{}",
                String::from_utf8_lossy(self.info.handler.as_bytes())
            ));
        }
        let revision = self
            .info
            .revision
            .and_then(|r| u8::try_from(r).ok())
            .filter(|r| (2..=6).contains(r))
            .ok_or_else(|| unsupported_value("revision", self.info.revision))?;
        let version = self.info.version;

        let key_bits = match version {
            Some(1) => 40,
            Some(2) => integer(dict, b"Length").unwrap_or(40),
            Some(4) => {
                self.read_crypt_filters(dict)?;
                integer(dict, b"Length")
                    .or_else(|| stream_filter_length(dict))
                    .unwrap_or(128)
            }
            Some(5) => {
                self.read_crypt_filters(dict)?;
                256
            }
            _ => return Err(unsupported_value("algorithm", version)),
        };
        if matches!(version, Some(1 | 2)) {
            self.strings = Method::Rc4;
            self.streams = Method::Rc4;
            self.embedded_files = Method::Rc4;
        }
        if (version == Some(5)) != (revision >= 5) {
            return Err(format!(
                "algorithm {} with revision {revision}",
                version.unwrap_or_default()
            ));
        }
        let key_len = if revision >= 5 {
            32
        } else if revision == 2 {
            5
        } else if (40..=128).contains(&key_bits) && key_bits % 8 == 0 {
            usize::try_from(key_bits / 8).unwrap_or(16)
        } else {
            return Err(format!("key length of {key_bits} bits"));
        };
        self.key_len = key_len;

        let bytes = |key: &[u8]| {
            dict.get(key)
                .and_then(Object::as_string)
                .map_or(&[][..], PdfString::as_bytes)
        };
        let params = Params {
            revision,
            key_len,
            owner: bytes(b"O"),
            user: bytes(b"U"),
            owner_key: bytes(b"OE"),
            user_key: bytes(b"UE"),
            permissions: self.info.permissions.bits(),
            first_id,
            encrypt_metadata: self.info.encrypt_metadata,
        };
        if revision <= 4 && integer(dict, b"P").is_none() {
            return Err("missing /P entry".to_owned());
        }
        if !params.is_well_formed() {
            return Err("malformed /O, /U, /OE or /UE entries".to_owned());
        }

        Ok(match standard::authenticate(&params, password) {
            Some(found) => {
                self.key = Some(found.key);
                // Los bytes Latin-1 de una contraseña no ASCII no son UTF-8:
                // entonces vale la que se escribió.
                self.password =
                    Some(String::from_utf8(found.password).unwrap_or_else(|_| password.to_owned()));
                match found.auth {
                    Auth::User => EncryptionStatus::UserPassword,
                    Auth::Owner => EncryptionStatus::OwnerPassword,
                }
            }
            None => EncryptionStatus::PasswordRequired,
        })
    }

    /// Filtros de cifrado de V4 y V5 (§7.6.6): `/CF`, `/StmF`, `/StrF` y
    /// `/EFF`.
    fn read_crypt_filters(&mut self, dict: &Dictionary) -> Result<(), String> {
        if let Some(filters) = dict.get(b"CF").and_then(Object::as_dict) {
            for (name, filter) in filters.iter() {
                let method = filter
                    .as_dict()
                    .and_then(|filter| filter.get(b"CFM"))
                    .and_then(Object::as_name)
                    .map_or(Method::Identity, |cfm| match cfm.as_bytes() {
                        b"None" => Method::Identity,
                        b"V2" => Method::Rc4,
                        b"AESV2" => Method::AesV2,
                        b"AESV3" => Method::AesV3,
                        _ => Method::Unknown,
                    });
                self.filters.push((name.clone(), method));
            }
        }
        let selected = |key: &[u8]| {
            let Some(name) = dict.get(key).and_then(Object::as_name) else {
                return Ok(Method::Identity);
            };
            match self.named(name) {
                Method::Unknown => Err(format!(
                    "crypt filter /{}",
                    String::from_utf8_lossy(name.as_bytes())
                )),
                method => Ok(method),
            }
        };
        let streams = selected(b"StmF")?;
        let strings = selected(b"StrF")?;
        let embedded_files = if dict.contains_key(b"EFF") {
            selected(b"EFF")?
        } else {
            streams
        };
        (self.streams, self.strings, self.embedded_files) = (streams, strings, embedded_files);
        Ok(())
    }

    /// Método de un filtro de cifrado con nombre; `Identity` siempre es el
    /// filtro identidad (§7.6.6).
    fn named(&self, name: &Name) -> Method {
        if name.as_bytes() == b"Identity" {
            return Method::Identity;
        }
        self.filters
            .iter()
            .find(|(candidate, _)| candidate == name)
            .map_or(Method::Unknown, |&(_, method)| method)
    }

    /// El algoritmo de los streams; si van en claro, el de los strings o el
    /// de los adjuntos.
    fn cipher(&self) -> Cipher {
        let method = [self.streams, self.strings, self.embedded_files]
            .into_iter()
            .find(|&method| method != Method::Identity)
            .unwrap_or(Method::Identity);
        match method {
            Method::Rc4 => Cipher::Rc4 {
                key_bits: u16::try_from(self.key_len * 8).unwrap_or(u16::MAX),
            },
            Method::AesV3 if self.info.version == Some(5) => Cipher::Aes256,
            Method::AesV2 | Method::AesV3 => Cipher::Aes128,
            Method::Identity | Method::Unknown => Cipher::Identity,
        }
    }

    /// Estado público.
    /// Contraseña aceptada, tal como la usa el manejador: en R5 y R6 ya
    /// normalizada con `SASLprep` si así se aceptó. `None` si no se aceptó
    /// ninguna.
    pub(crate) fn password(&self) -> Option<&str> {
        self.password.as_deref()
    }

    pub(crate) fn info(&self) -> &Encryption {
        &self.info
    }

    /// El documento no se puede leer: ver [`Encryption::is_document_readable`].
    pub(crate) fn is_locked(&self) -> bool {
        !self.info.is_document_readable()
    }

    /// Descifra los strings de un objeto indirecto recién leído (no los de
    /// los objetos de un object stream, que se descifra entero).
    pub(crate) fn decrypt_object(&self, id: ObjectId, object: &mut Object) {
        let Some(key) = &self.key else {
            return;
        };
        if Some(id) == self.encrypt_id || matches!(self.strings, Method::Identity | Method::Unknown)
        {
            return;
        }
        // Los xref streams nunca van cifrados (§7.5.8.2).
        if object
            .as_stream()
            .is_some_and(|stream| stream_type(stream) == Some(b"XRef"))
        {
            return;
        }
        let method = self.strings;
        let object_key = object_key(key, id, method);
        decrypt_strings(object, &|bytes| decrypt(method, &object_key, bytes));
    }

    /// Datos de `stream` descifrados, antes de aplicar sus filtros. Si su
    /// primer filtro es `/Crypt`, lo quita de `steps` y usa el filtro de
    /// cifrado que nombra.
    ///
    /// `None` si están cifrados y no se pueden descifrar: contraseña no
    /// aceptada, cifrado no soportado o filtro de cifrado desconocido.
    pub(crate) fn stream_data<'a>(
        &self,
        stream: &Stream,
        steps: &mut Vec<FilterStep>,
        raw: &'a [u8],
    ) -> Option<Cow<'a, [u8]>> {
        let kind = stream_type(stream);
        if kind == Some(b"XRef") {
            return Some(Cow::Borrowed(raw));
        }
        let method = if steps
            .first()
            .is_some_and(|step| step.filter == Filter::Crypt)
        {
            let step = steps.remove(0);
            step.params
                .as_ref()
                .and_then(|params| params.get(b"Name"))
                .and_then(Object::as_name)
                .map_or(Method::Identity, |name| self.named(name))
        } else if kind == Some(b"Metadata") && !self.info.encrypt_metadata {
            Method::Identity
        } else if kind == Some(b"EmbeddedFile") {
            self.embedded_files
        } else {
            self.streams
        };
        if method == Method::Identity {
            return Some(Cow::Borrowed(raw));
        }
        let key = self.key.as_deref()?;
        // Los streams del archivo siempre son objetos indirectos.
        let id = stream.object_id()?;
        decrypt(method, &object_key(key, id, method), raw).map(Cow::Owned)
    }
}

impl fmt::Debug for Security {
    /// Sin la clave.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Security")
            .field("info", &self.info)
            .field("encrypt_id", &self.encrypt_id)
            .finish_non_exhaustive()
    }
}

fn integer(dict: &Dictionary, key: &[u8]) -> Option<i64> {
    dict.get(key).and_then(Object::as_integer)
}

fn unsupported_value(what: &str, value: Option<i64>) -> String {
    match value {
        Some(value) => format!("{what} {value}"),
        None => format!("missing {what}"),
    }
}

/// `/Length` del filtro de cifrado de los streams (V4 sin `/Length`). Algunos
/// productores lo dan en bytes en vez de en bits.
fn stream_filter_length(dict: &Dictionary) -> Option<i64> {
    let name = dict.get(b"StmF").and_then(Object::as_name)?;
    let length = dict
        .get(b"CF")
        .and_then(Object::as_dict)?
        .get(name.as_bytes())
        .and_then(Object::as_dict)?
        .get(b"Length")
        .and_then(Object::as_integer)?;
    Some(if length < 40 {
        length.saturating_mul(8)
    } else {
        length
    })
}

fn stream_type(stream: &Stream) -> Option<&[u8]> {
    stream
        .dict
        .get(b"Type")
        .and_then(Object::as_name)
        .map(Name::as_bytes)
}

/// Clave con que se cifra un objeto: la del archivo con AES-256 y la del
/// algoritmo 1 en los demás casos.
fn object_key(file_key: &[u8], id: ObjectId, method: Method) -> Cow<'_, [u8]> {
    match method {
        Method::Rc4 => Cow::Owned(standard::object_key(file_key, id, false)),
        Method::AesV2 => Cow::Owned(standard::object_key(file_key, id, true)),
        Method::AesV3 | Method::Identity | Method::Unknown => Cow::Borrowed(file_key),
    }
}

fn decrypt(method: Method, key: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    match method {
        Method::Identity => Some(data.to_vec()),
        Method::Rc4 => Some(cipher::rc4(key, data)),
        Method::AesV2 | Method::AesV3 => cipher::aes_decrypt(key, data),
        Method::Unknown => None,
    }
}

/// Descifra con `decrypt` todos los strings de `object`, también los de
/// arrays, diccionarios y diccionarios de stream. Un string que no se puede
/// descifrar se deja como está.
fn decrypt_strings(object: &mut Object, decrypt: &dyn Fn(&[u8]) -> Option<Vec<u8>>) {
    match object {
        Object::String(string) => {
            if let Some(plain) = decrypt(string.as_bytes()) {
                *string.bytes_mut() = plain;
            }
        }
        Object::Array(items) => {
            for item in items {
                decrypt_strings(item, decrypt);
            }
        }
        Object::Dictionary(dict) => {
            for value in dict.values_mut() {
                decrypt_strings(value, decrypt);
            }
        }
        Object::Stream(stream) => {
            for value in stream.dict.values_mut() {
                decrypt_strings(value, decrypt);
            }
        }
        Object::Null
        | Object::Boolean(_)
        | Object::Integer(_)
        | Object::Real(_)
        | Object::Name(_)
        | Object::Reference(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn name(value: &str) -> Object {
        Object::Name(Name::from(value))
    }

    fn dict(entries: Vec<(&str, Object)>) -> Dictionary {
        entries
            .into_iter()
            .map(|(key, value)| (Name::from(key), value))
            .collect()
    }

    fn status(dict: &Dictionary) -> EncryptionStatus {
        Security::new(dict, None, &[], "").info.status
    }

    #[test]
    fn permissions_bits() {
        let permissions = Permissions::from_bits(0xFFFF_F0C4 | 0x10);
        assert!(permissions.can_print());
        assert!(permissions.can_copy());
        assert!(!permissions.can_modify());
        assert!(!permissions.can_annotate());
        assert!(!permissions.can_fill_forms());
        assert!(!permissions.can_print_high_quality());
        assert!(Permissions::ALL.can_assemble());
        assert_eq!(format!("{permissions:?}"), "Permissions(0xFFFFF0D4)");
    }

    #[test]
    fn negative_and_unsigned_p_are_the_same() {
        let signed = dict(vec![("P", Object::Integer(-3904))]);
        let unsigned = dict(vec![("P", Object::Integer(0xFFFF_F0C0))]);
        let read = |d: &Dictionary| Security::new(d, None, &[], "").info.permissions;
        assert_eq!(read(&signed), read(&unsigned));
        assert_eq!(read(&signed).bits(), 0xFFFF_F0C0);
    }

    #[test]
    fn unsupported_configurations_explain_why() {
        let pubsec = dict(vec![("Filter", name("Adobe.PubSec"))]);
        assert_eq!(
            status(&pubsec),
            EncryptionStatus::Unsupported("security handler /Adobe.PubSec".to_owned())
        );
        let no_revision = dict(vec![("V", Object::Integer(2))]);
        assert_eq!(
            status(&no_revision),
            EncryptionStatus::Unsupported("missing revision".to_owned())
        );
        let v3 = dict(vec![("V", Object::Integer(3)), ("R", Object::Integer(3))]);
        assert_eq!(
            status(&v3),
            EncryptionStatus::Unsupported("algorithm 3".to_owned())
        );
        let mismatch = dict(vec![("V", Object::Integer(5)), ("R", Object::Integer(4))]);
        assert!(matches!(
            status(&mismatch),
            EncryptionStatus::Unsupported(_)
        ));
        let bad_length = dict(vec![
            ("V", Object::Integer(2)),
            ("R", Object::Integer(3)),
            ("Length", Object::Integer(44)),
        ]);
        assert_eq!(
            status(&bad_length),
            EncryptionStatus::Unsupported("key length of 44 bits".to_owned())
        );
        let short_entries = dict(vec![
            ("V", Object::Integer(2)),
            ("R", Object::Integer(3)),
            ("P", Object::Integer(-4)),
            ("O", Object::String(PdfString::literal(b"corto".to_vec()))),
        ]);
        assert!(matches!(
            status(&short_entries),
            EncryptionStatus::Unsupported(_)
        ));
        let unknown_method = dict(vec![
            ("V", Object::Integer(4)),
            ("R", Object::Integer(4)),
            (
                "CF",
                Object::Dictionary(dict(vec![(
                    "StdCF",
                    Object::Dictionary(dict(vec![("CFM", name("ChaCha"))])),
                )])),
            ),
            ("StmF", name("StdCF")),
        ]);
        assert_eq!(
            status(&unknown_method),
            EncryptionStatus::Unsupported("crypt filter /StdCF".to_owned())
        );
        let unreadable = Security::unreadable(None);
        assert!(unreadable.is_locked());
        assert_eq!(unreadable.info().cipher(), None);
    }

    #[test]
    fn crypt_filter_length_in_bytes_is_converted() {
        let filters = |length| {
            dict(vec![
                (
                    "CF",
                    Object::Dictionary(dict(vec![(
                        "StdCF",
                        Object::Dictionary(dict(vec![("Length", Object::Integer(length))])),
                    )])),
                ),
                ("StmF", name("StdCF")),
            ])
        };
        assert_eq!(stream_filter_length(&filters(16)), Some(128));
        assert_eq!(stream_filter_length(&filters(128)), Some(128));
        assert_eq!(stream_filter_length(&filters(i64::MIN)), Some(i64::MIN));
        assert_eq!(stream_filter_length(&Dictionary::new()), None);
    }

    #[test]
    fn statuses_display_in_english() {
        assert_eq!(EncryptionStatus::UserPassword.to_string(), "user password");
        assert!(EncryptionStatus::OwnerPassword.is_unlocked());
        assert!(!EncryptionStatus::PasswordRequired.is_unlocked());
        assert_eq!(
            EncryptionStatus::Unsupported("x".to_owned()).to_string(),
            "unsupported: x"
        );
        assert_eq!(Cipher::Rc4 { key_bits: 40 }.to_string(), "RC4 40-bit");
        assert_eq!(Cipher::Aes256.to_string(), "AES-256");
    }

    fn bytes(max: usize) -> impl Strategy<Value = Vec<u8>> {
        proptest::collection::vec(any::<u8>(), 0..max)
    }

    fn method() -> impl Strategy<Value = Method> {
        prop::sample::select(vec![
            Method::Identity,
            Method::Rc4,
            Method::AesV2,
            Method::AesV3,
            Method::Unknown,
        ])
    }

    proptest! {
        /// Diccionarios `/Encrypt` arbitrarios (longitudes, revisiones y
        /// entradas imposibles) nunca hacen entrar en pánico.
        #[test]
        fn arbitrary_encrypt_dictionaries_never_panic(
            version in 0i64..7,
            revision in 0i64..8,
            length in prop::option::of(-8i64..300),
            p in any::<i64>(),
            (owner, user) in (bytes(130), bytes(130)),
            (owner_key, user_key) in (bytes(40), bytes(40)),
            cfm in prop::sample::select(vec!["V2", "AESV2", "AESV3", "None", "X"]),
            first_id in bytes(20),
            password in "\\PC{0,8}",
            data in bytes(64),
        ) {
            let string = |b: &[u8]| Object::String(PdfString::hex(b.to_vec()));
            let mut entries = vec![
                ("Filter", name("Standard")),
                ("V", Object::Integer(version)),
                ("R", Object::Integer(revision)),
                ("P", Object::Integer(p)),
                ("O", string(&owner)),
                ("U", string(&user)),
                ("OE", string(&owner_key)),
                ("UE", string(&user_key)),
                (
                    "CF",
                    Object::Dictionary(dict(vec![(
                        "StdCF",
                        Object::Dictionary(dict(vec![("CFM", name(cfm))])),
                    )])),
                ),
                ("StmF", name("StdCF")),
                ("StrF", name("StdCF")),
            ];
            if let Some(length) = length {
                entries.push(("Length", Object::Integer(length)));
            }
            let security = Security::new(&dict(entries), None, &first_id, &password);

            let mut object = Object::String(PdfString::literal(data.clone()));
            security.decrypt_object(ObjectId::new(1, 0), &mut object);
            let mut stream = Stream::new(Dictionary::new(), 0..data.len());
            stream.set_object_id(ObjectId::new(2, 0));
            let _ = security.stream_data(&stream, &mut Vec::new(), &data);
        }

        /// Con cualquier clave y método, descifrar datos arbitrarios no
        /// entra en pánico (claves de longitud imposible incluidas).
        #[test]
        fn decrypting_with_any_key_never_panics(
            key in bytes(40),
            method in method(),
            number in any::<u32>(),
            generation in any::<u16>(),
            data in bytes(100),
        ) {
            let id = ObjectId::new(number, generation);
            let object_key = object_key(&key, id, method);
            let _ = decrypt(method, &object_key, &data);
        }
    }

    #[test]
    fn decrypt_strings_walks_nested_objects() {
        let string = |s: &str| Object::String(PdfString::literal(s.as_bytes().to_vec()));
        let mut object = Object::Array(vec![
            string("a"),
            Object::Dictionary(dict(vec![("K", string("b")), ("N", Object::Integer(1))])),
        ]);
        decrypt_strings(&mut object, &|bytes| Some(bytes.to_ascii_uppercase()));
        assert_eq!(
            object,
            Object::Array(vec![
                string("A"),
                Object::Dictionary(dict(vec![("K", string("B")), ("N", Object::Integer(1))])),
            ])
        );
    }
}
