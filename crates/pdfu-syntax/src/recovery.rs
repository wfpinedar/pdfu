//! Recuperación de archivos con la xref rota: escaneo de los bytes en busca
//! de objetos (`n g obj`) y de trailers.
//!
//! La norma no define este proceso; se sigue lo que hacen los visores
//! habituales: la última definición de un objeto gana (las actualizaciones
//! incrementales van al final) y no se buscan objetos dentro de los datos de
//! un stream, donde un `1 0 obj` sería solo contenido.

use std::collections::BTreeMap;

use crate::lexer::{is_delimiter, is_whitespace};
use crate::object::ObjectId;

/// Lo encontrado al escanear un archivo.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Scan {
    /// Número de objeto → (identificador, offset de `n g obj`). Si un número
    /// aparece varias veces, queda la última definición del archivo.
    pub(crate) objects: BTreeMap<u32, (ObjectId, usize)>,
    /// Offsets justo después de cada palabra clave `trailer`, en orden.
    pub(crate) trailers: Vec<usize>,
}

impl Scan {
    /// Offset de un objeto si el escaneo lo encontró con esa generación.
    pub(crate) fn offset_of(&self, id: ObjectId) -> Option<usize> {
        self.objects
            .get(&id.number)
            .filter(|(found, _)| *found == id)
            .map(|&(_, offset)| offset)
    }
}

/// Recorre `data` una vez buscando objetos y trailers.
pub(crate) fn scan(data: &[u8]) -> Scan {
    let mut result = Scan::default();
    let mut pos = 0;
    // Si una búsqueda de `endstream` falla, las siguientes también fallarán:
    // no se repiten (evita un coste cuadrático con muchos `stream` sueltos).
    let mut endstream_exhausted = false;

    while pos < data.len() {
        let rest = &data[pos..];
        if rest.starts_with(b"obj") && ends_token(data, pos + 3) {
            if let Some((id, start)) = object_header_before(data, pos) {
                result.objects.insert(id.number, (id, start));
            }
            pos += 3;
        } else if rest.starts_with(b"stream")
            && starts_token(data, pos)
            && ends_token(data, pos + 6)
        {
            // Los datos de un stream pueden contener cualquier cosa: se saltan
            // hasta `endstream`. Sin `endstream`, se sigue escaneando byte a byte.
            let end = if endstream_exhausted {
                None
            } else {
                find(data, pos + 6, b"endstream")
            };
            endstream_exhausted = end.is_none();
            pos = end.map_or(pos + 6, |end| end + 9);
        } else if rest.starts_with(b"trailer")
            && starts_token(data, pos)
            && ends_token(data, pos + 7)
        {
            result.trailers.push(pos + 7);
            pos += 7;
        } else {
            pos += 1;
        }
    }
    result
}

/// `n g` antes de un `obj` en `obj_at`: devuelve el identificador y el offset
/// donde empieza `n`.
fn object_header_before(data: &[u8], obj_at: usize) -> Option<(ObjectId, usize)> {
    let generation_end = skip_whitespace_back(data, obj_at)?;
    let (generation, generation_start) = digits_back(data, generation_end)?;
    let number_end = skip_whitespace_back(data, generation_start)?;
    let (number, number_start) = digits_back(data, number_end)?;
    if !starts_token(data, number_start) {
        return None;
    }

    let number = u32::try_from(number).ok().filter(|&n| n > 0)?;
    let generation = u16::try_from(generation).ok()?;
    Some((ObjectId::new(number, generation), number_start))
}

/// Retrocede sobre al menos un espacio desde `end` (exclusivo).
fn skip_whitespace_back(data: &[u8], end: usize) -> Option<usize> {
    let mut pos = end;
    while pos > 0 && is_whitespace(data[pos - 1]) {
        pos -= 1;
    }
    (pos < end).then_some(pos)
}

/// Retrocede sobre un número decimal que termina en `end` (exclusivo). Se
/// limita a 10 dígitos: no hay números de objeto mayores.
fn digits_back(data: &[u8], end: usize) -> Option<(u64, usize)> {
    let mut start = end;
    while start > 0 && end - start < 10 && data[start - 1].is_ascii_digit() {
        start -= 1;
    }
    if start == end || (start > 0 && data[start - 1].is_ascii_digit()) {
        return None;
    }
    let value = data[start..end]
        .iter()
        .fold(0u64, |acc, &digit| acc * 10 + u64::from(digit - b'0'));
    Some((value, start))
}

/// Hay un límite de token antes de `pos`.
fn starts_token(data: &[u8], pos: usize) -> bool {
    pos == 0 || is_whitespace(data[pos - 1]) || is_delimiter(data[pos - 1])
}

/// Hay un límite de token en `pos`.
fn ends_token(data: &[u8], pos: usize) -> bool {
    data.get(pos)
        .is_none_or(|&byte| is_whitespace(byte) || is_delimiter(byte))
}

fn find(data: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    data.get(from..)?
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|at| from + at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn id(number: u32, generation: u16) -> ObjectId {
        ObjectId::new(number, generation)
    }

    #[test]
    fn finds_objects_and_keeps_the_last_definition() {
        let data = b"%PDF-1.7\n1 0 obj\n<< >>\nendobj\n2 3 obj 5 endobj\n1 0 obj (nuevo) endobj";
        let scan = scan(data);

        assert_eq!(scan.objects.len(), 2);
        assert_eq!(scan.objects[&2], (id(2, 3), 30));
        assert_eq!(scan.offset_of(id(1, 0)), Some(47));
        assert_eq!(scan.offset_of(id(2, 0)), None, "different generation");
    }

    #[test]
    fn ignores_things_that_only_look_like_objects() {
        // `endobj`, números pegados a letras, número 0 y números enormes.
        let data = b"x1 0 obj\n0 0 obj\n99999999999 0 obj\n1 99999 obj\n1 0 objeto\n1 0obj";
        assert!(scan(data).objects.is_empty());
    }

    #[test]
    fn skips_stream_data() {
        let data = b"1 0 obj << /Length 9 >> stream\n9 0 obj x\nendstream endobj\n\
                     2 0 obj<</Length 3>>stream\nabc\nendstream\nendobj";
        let scan = scan(data);
        let numbers: Vec<u32> = scan.objects.keys().copied().collect();
        assert_eq!(numbers, [1, 2]);
    }

    #[test]
    fn stream_without_endstream_does_not_hide_the_rest() {
        let data = b"1 0 obj << >> stream\nbasura\n2 0 obj 7 endobj";
        assert!(scan(data).objects.contains_key(&2));
    }

    #[test]
    fn finds_trailers() {
        let data = b"xref\n0 0\ntrailer\n<< /Size 1 >>\nstartxref 0 %%EOF\ntrailer<<>>";
        assert_eq!(scan(data).trailers, [16, 56]);
    }

    #[test]
    fn handles_edges_of_the_input() {
        assert_eq!(scan(b""), Scan::default());
        assert_eq!(scan(b"obj").objects.len(), 0);
        assert_eq!(scan(b"7 0 obj").objects[&7], (id(7, 0), 0));
    }

    #[test]
    fn many_unterminated_streams_scan_in_linear_time() {
        // 2 MB de `stream` sin `endstream`: con búsquedas repetidas serían
        // billones de comparaciones; debe terminar al instante.
        let data = b" stream".repeat(300_000);
        let start = std::time::Instant::now();
        assert!(scan(&data).objects.is_empty());
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
    }

    proptest! {
        #[test]
        fn never_panics_and_offsets_point_at_objects(data in proptest::collection::vec(any::<u8>(), 0..512)) {
            let scan = scan(&data);
            for (number, (found, offset)) in &scan.objects {
                prop_assert_eq!(*number, found.number);
                prop_assert!(data[*offset].is_ascii_digit());
            }
        }
    }
}
