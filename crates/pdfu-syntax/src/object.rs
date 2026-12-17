//! Modelo de objetos PDF (ISO 32000-2, §7.3).

use std::fmt;
use std::ops::Range;

/// Identificador de un objeto indirecto: número y generación.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ObjectId {
    /// Número de objeto.
    pub number: u32,
    /// Número de generación.
    pub generation: u16,
}

impl ObjectId {
    /// Crea un identificador.
    pub const fn new(number: u32, generation: u16) -> Self {
        Self { number, generation }
    }
}

impl fmt::Display for ObjectId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.number, self.generation)
    }
}

/// Nombre PDF (`/Type`), ya decodificado (sin secuencias `#xx`).
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Name(Vec<u8>);

impl Name {
    /// Crea un nombre a partir de sus bytes decodificados.
    pub fn new(bytes: impl Into<Vec<u8>>) -> Self {
        Self(bytes.into())
    }

    /// Bytes del nombre, sin la barra inicial.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

impl From<&str> for Name {
    fn from(value: &str) -> Self {
        Self::new(value.as_bytes())
    }
}

impl PartialEq<[u8]> for Name {
    fn eq(&self, other: &[u8]) -> bool {
        self.0 == other
    }
}

impl fmt::Debug for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "/{}", String::from_utf8_lossy(&self.0))
    }
}

/// String PDF: secuencia de bytes, ya decodificada.
///
/// Recuerda si se escribió como literal `(…)` o hexadecimal `<…>` para poder
/// reescribirla igual (M7).
#[derive(Clone, PartialEq, Eq, Hash, Default)]
pub struct PdfString {
    bytes: Vec<u8>,
    hex: bool,
}

impl PdfString {
    /// String escrita como literal `(…)`.
    pub fn literal(bytes: impl Into<Vec<u8>>) -> Self {
        Self {
            bytes: bytes.into(),
            hex: false,
        }
    }

    /// String escrita en hexadecimal `<…>`.
    pub fn hex(bytes: impl Into<Vec<u8>>) -> Self {
        Self {
            bytes: bytes.into(),
            hex: true,
        }
    }

    /// Bytes decodificados.
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// `true` si se escribió en hexadecimal.
    pub fn is_hex(&self) -> bool {
        self.hex
    }

    /// Bytes, para descifrarlos en el sitio.
    pub(crate) fn bytes_mut(&mut self) -> &mut Vec<u8> {
        &mut self.bytes
    }
}

impl fmt::Debug for PdfString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", String::from_utf8_lossy(&self.bytes))
    }
}

/// Diccionario PDF. Conserva el orden de inserción; las claves son únicas.
///
/// Se guarda como vector: los diccionarios PDF suelen tener pocas claves y la
/// búsqueda lineal es más rápida que un `HashMap` a ese tamaño.
#[derive(Clone, PartialEq, Default)]
pub struct Dictionary {
    entries: Vec<(Name, Object)>,
}

impl Dictionary {
    /// Diccionario vacío.
    pub fn new() -> Self {
        Self::default()
    }

    /// Valor asociado a una clave (sin la barra: `b"Type"`).
    pub fn get(&self, key: &[u8]) -> Option<&Object> {
        self.entries
            .iter()
            .find(|(name, _)| name.as_bytes() == key)
            .map(|(_, value)| value)
    }

    /// `true` si la clave existe.
    pub fn contains_key(&self, key: &[u8]) -> bool {
        self.get(key).is_some()
    }

    /// Inserta o reemplaza una clave; devuelve el valor anterior.
    pub fn insert(&mut self, key: Name, value: Object) -> Option<Object> {
        if let Some((_, slot)) = self.entries.iter_mut().find(|(name, _)| *name == key) {
            return Some(std::mem::replace(slot, value));
        }
        self.entries.push((key, value));
        None
    }

    /// Número de claves.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// `true` si no tiene claves.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Recorre las entradas en orden de inserción.
    pub fn iter(&self) -> impl Iterator<Item = (&Name, &Object)> {
        self.entries.iter().map(|(name, value)| (name, value))
    }

    /// Valores, modificables, en orden de inserción.
    pub(crate) fn values_mut(&mut self) -> impl Iterator<Item = &mut Object> {
        self.entries.iter_mut().map(|(_, value)| value)
    }
}

impl FromIterator<(Name, Object)> for Dictionary {
    fn from_iter<I: IntoIterator<Item = (Name, Object)>>(iter: I) -> Self {
        let mut dictionary = Self::new();
        for (key, value) in iter {
            dictionary.insert(key, value);
        }
        dictionary
    }
}

impl fmt::Debug for Dictionary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

/// Stream: diccionario más datos binarios.
///
/// Los datos **no se copian**: se guarda el rango de bytes dentro del archivo
/// (los streams nunca están dentro de object streams, §7.5.7). Se leen con
/// [`crate::File::raw_stream_data`].
#[derive(Debug, Clone, PartialEq)]
pub struct Stream {
    /// Diccionario del stream (`/Length`, `/Filter`…).
    pub dict: Dictionary,
    data: Range<usize>,
    /// Objeto indirecto que lo contiene: hace falta para descifrarlo.
    owner: Option<ObjectId>,
}

impl Stream {
    pub(crate) fn new(dict: Dictionary, data: Range<usize>) -> Self {
        Self {
            dict,
            data,
            owner: None,
        }
    }

    /// Identificador del objeto indirecto que contiene el stream, si se leyó
    /// de un [`crate::File`].
    pub fn object_id(&self) -> Option<ObjectId> {
        self.owner
    }

    pub(crate) fn set_object_id(&mut self, id: ObjectId) {
        self.owner = Some(id);
    }

    /// Rango de los datos codificados dentro del archivo.
    pub fn raw_range(&self) -> Range<usize> {
        self.data.clone()
    }

    /// Longitud de los datos codificados.
    pub fn raw_len(&self) -> usize {
        self.data.len()
    }
}

/// Cualquier objeto PDF.
#[derive(Debug, Clone, PartialEq)]
pub enum Object {
    /// `null`
    Null,
    /// `true` / `false`
    Boolean(bool),
    /// Entero.
    Integer(i64),
    /// Real.
    Real(f64),
    /// String literal o hexadecimal.
    String(PdfString),
    /// Nombre.
    Name(Name),
    /// Array.
    Array(Vec<Object>),
    /// Diccionario.
    Dictionary(Dictionary),
    /// Stream.
    Stream(Stream),
    /// Referencia indirecta `n g R`.
    Reference(ObjectId),
}

impl Object {
    /// `true` si es `null`.
    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    /// Valor booleano.
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Boolean(value) => Some(*value),
            _ => None,
        }
    }

    /// Valor entero.
    pub fn as_integer(&self) -> Option<i64> {
        match self {
            Self::Integer(value) => Some(*value),
            _ => None,
        }
    }

    /// Valor numérico: enteros y reales (PDF los intercambia libremente).
    #[allow(clippy::cast_precision_loss)] // enteros PDF de más de 2^53 no son realistas
    pub fn as_number(&self) -> Option<f64> {
        match self {
            Self::Integer(value) => Some(*value as f64),
            Self::Real(value) => Some(*value),
            _ => None,
        }
    }

    /// Nombre.
    pub fn as_name(&self) -> Option<&Name> {
        match self {
            Self::Name(name) => Some(name),
            _ => None,
        }
    }

    /// String.
    pub fn as_string(&self) -> Option<&PdfString> {
        match self {
            Self::String(string) => Some(string),
            _ => None,
        }
    }

    /// Elementos del array.
    pub fn as_array(&self) -> Option<&[Object]> {
        match self {
            Self::Array(items) => Some(items),
            _ => None,
        }
    }

    /// Diccionario. Para un stream devuelve su diccionario.
    pub fn as_dict(&self) -> Option<&Dictionary> {
        match self {
            Self::Dictionary(dict) => Some(dict),
            Self::Stream(stream) => Some(&stream.dict),
            _ => None,
        }
    }

    /// Stream.
    pub fn as_stream(&self) -> Option<&Stream> {
        match self {
            Self::Stream(stream) => Some(stream),
            _ => None,
        }
    }

    /// Referencia indirecta.
    pub fn as_reference(&self) -> Option<ObjectId> {
        match self {
            Self::Reference(id) => Some(*id),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dictionary_keeps_order_and_replaces_duplicates() {
        let mut dict = Dictionary::new();
        assert_eq!(dict.insert("Type".into(), Object::Integer(1)), None);
        dict.insert("Size".into(), Object::Integer(2));

        let previous = dict.insert("Type".into(), Object::Integer(3));

        assert_eq!(previous, Some(Object::Integer(1)));
        assert_eq!(dict.len(), 2);
        assert_eq!(dict.get(b"Type"), Some(&Object::Integer(3)));
        let keys: Vec<_> = dict.iter().map(|(k, _)| k.as_bytes().to_vec()).collect();
        assert_eq!(keys, [b"Type".to_vec(), b"Size".to_vec()]);
    }

    #[test]
    fn accessors_return_none_for_other_types() {
        let integer = Object::Integer(7);
        assert_eq!(integer.as_integer(), Some(7));
        assert_eq!(integer.as_number(), Some(7.0));
        assert_eq!(integer.as_name(), None);
        assert_eq!(Object::Real(1.5).as_integer(), None);
        assert!(Object::Null.is_null());
    }

    #[test]
    fn stream_exposes_its_dictionary() {
        let mut dict = Dictionary::new();
        dict.insert("Length".into(), Object::Integer(3));
        let stream = Object::Stream(Stream::new(dict, 10..13));

        assert_eq!(
            stream.as_dict().and_then(|d| d.get(b"Length")),
            Some(&Object::Integer(3))
        );
        assert_eq!(stream.as_stream().map(Stream::raw_len), Some(3));
    }
}
