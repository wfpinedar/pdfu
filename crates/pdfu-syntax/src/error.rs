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

    /// Offset en bytes, desde el inicio del archivo, donde se detectó el error.
    pub fn offset(&self) -> usize {
        self.offset
    }
}

/// Clases de error sintáctico.
///
/// `#[non_exhaustive]`: se añadirán variantes en M1 (lexer, xref, filtros)
/// sin romper a quienes hagan `match`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum SyntaxErrorKind {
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
}
