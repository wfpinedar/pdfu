use crate::filter::FilterError;
use crate::object::ObjectId;

/// Error sintáctico con la posición (offset en bytes) donde se detectó.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{kind} at byte {offset}")]
pub struct SyntaxError {
    kind: SyntaxErrorKind,
    offset: usize,
}

impl SyntaxError {
    pub(crate) fn new(kind: SyntaxErrorKind, offset: usize) -> Self {
        Self { kind, offset }
    }

    /// Tipo de error.
    pub fn kind(&self) -> &SyntaxErrorKind {
        &self.kind
    }

    /// Offset en bytes donde se detectó el error.
    ///
    /// Es absoluto dentro del archivo, salvo en objetos que vienen de un object
    /// stream: ahí es relativo al stream decodificado.
    pub fn offset(&self) -> usize {
        self.offset
    }
}

/// Clases de error sintáctico.
///
/// `#[non_exhaustive]`: se añadirán variantes a lo largo de M1 sin romper a
/// quienes hagan `match`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum SyntaxErrorKind {
    // --- Cabecera ---
    /// No aparece `%PDF-` dentro de la ventana de búsqueda.
    #[error("missing %PDF- header")]
    MissingHeader,
    /// Aparece `%PDF-` pero no le sigue una versión `d.d`.
    #[error("malformed PDF version")]
    MalformedVersion,
    /// Versión con formato correcto pero fuera de 1.x / 2.x.
    #[error("unsupported PDF version {major}.{minor}")]
    UnsupportedVersion {
        /// Versión mayor leída.
        major: u8,
        /// Versión menor leída.
        minor: u8,
    },

    // --- Lexer ---
    /// Byte que no puede iniciar ningún token (p. ej. un `)` suelto).
    #[error("unexpected byte 0x{0:02X}")]
    UnexpectedByte(u8),
    /// Secuencia que empieza como número pero no lo es (`1.2.3`, `-`).
    #[error("invalid number")]
    InvalidNumber,
    /// String literal `(…)` o hexadecimal `<…>` sin cerrar.
    #[error("unterminated string")]
    UnterminatedString,
    /// Carácter no hexadecimal dentro de `<…>`.
    #[error("invalid character in hex string")]
    InvalidHexString,

    // --- Parser ---
    /// La entrada terminó en mitad de un objeto.
    #[error("unexpected end of input")]
    UnexpectedEof,
    /// Token válido pero fuera de lugar.
    #[error("unexpected token, expected {expected}")]
    UnexpectedToken {
        /// Qué se esperaba en esa posición.
        expected: &'static str,
    },
    /// Arrays o diccionarios anidados más allá del límite (protege la pila).
    #[error("objects nested too deeply")]
    NestingTooDeep,
    /// Stream sin `endstream` localizable.
    #[error("unterminated stream")]
    UnterminatedStream,

    // --- Estructura del archivo ---
    /// No se encuentra `startxref` o no le sigue un offset válido.
    #[error("missing or invalid startxref")]
    MissingStartXref,
    /// Tabla de referencias cruzadas mal formada.
    #[error("invalid cross-reference table")]
    InvalidXref,
    /// Object stream ilegible: no es un stream, faltan `/N` o `/First`, o
    /// su cabecera no contiene el objeto pedido.
    #[error("invalid object stream {0}")]
    InvalidObjectStream(ObjectId),
    /// En el offset indicado por la xref hay otro objeto.
    #[error("expected object {expected}, found {found}")]
    ObjectMismatch {
        /// Objeto pedido.
        expected: ObjectId,
        /// Objeto encontrado.
        found: ObjectId,
    },
    /// Un objeto depende de sí mismo para poder leerse (p. ej. `/Length` circular).
    #[error("reference cycle through object {0}")]
    ReferenceCycle(ObjectId),

    // --- Streams ---
    /// No se pudieron aplicar los filtros de un stream. El offset es el del
    /// inicio de sus datos.
    #[error("cannot decode stream: {0}")]
    Filter(FilterError),
    /// Stream cifrado que no se puede descifrar: falta la contraseña, el
    /// cifrado no está soportado o su filtro `/Crypt` es desconocido (ver
    /// [`crate::File::encryption`]). El offset es el del inicio de sus datos.
    #[error("encrypted stream cannot be decrypted")]
    EncryptedData,
}
