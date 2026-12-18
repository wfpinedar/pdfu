//! Object streams (§7.5.7): streams `/Type /ObjStm` que guardan objetos
//! comprimidos, sin `obj … endobj`.
//!
//! Los datos decodificados empiezan con `/N` pares `número offset` (offsets
//! relativos a `/First`), seguidos de los objetos.
//!
//! Cada objeto se lee solo hasta el offset del siguiente, como en poppler:
//! dentro de un object stream no hay `endobj` que detenga al parser
//! tolerante, y sin ese límite un array sin cerrar se leería hasta el final
//! de los datos una vez por objeto (coste cuadrático).

use crate::error::{SyntaxError, SyntaxErrorKind};
use crate::lexer::{Lexer, Token};
use crate::object::{Object, ObjectId};
use crate::parser::Parser;

/// Object stream decodificado, con su cabecera ya leída.
#[derive(Debug)]
pub(crate) struct ObjectStream {
    id: ObjectId,
    data: Vec<u8>,
    /// `(número de objeto, offset absoluto en `data`)`, en orden.
    entries: Vec<(u32, usize)>,
    /// Offsets de `entries`, ordenados y sin repetir: cada objeto acaba
    /// donde empieza el siguiente.
    starts: Vec<usize>,
}

impl ObjectStream {
    /// Lee la cabecera de `data` (el stream ya decodificado).
    ///
    /// Si la cabecera tiene menos pares de los que dice `/N`, se conservan
    /// los leídos (con un aviso). Los offsets fuera de los datos se detectan
    /// al pedir el objeto.
    pub(crate) fn parse(
        id: ObjectId,
        data: Vec<u8>,
        count: usize,
        first: usize,
    ) -> Result<Self, SyntaxError> {
        let header = data.get(..first).unwrap_or(&data);
        let mut lexer = Lexer::new(header);
        let mut entries = Vec::new();

        while entries.len() < count {
            let (Ok(Some((_, Token::Integer(number)))), Ok(Some((_, Token::Integer(offset))))) =
                (lexer.next_token(), lexer.next_token())
            else {
                break;
            };
            let number = u32::try_from(number).ok();
            let offset = usize::try_from(offset)
                .ok()
                .and_then(|offset| offset.checked_add(first));
            let (Some(number), Some(offset)) = (number, offset) else {
                break;
            };
            entries.push((number, offset));
        }

        if entries.is_empty() && count > 0 {
            return Err(SyntaxError::new(
                SyntaxErrorKind::InvalidObjectStream(id),
                0,
            ));
        }
        if entries.len() < count {
            tracing::warn!(
                %id,
                declared = count,
                found = entries.len(),
                "object stream header shorter than /N"
            );
        }
        let mut starts: Vec<usize> = entries.iter().map(|&(_, offset)| offset).collect();
        starts.sort_unstable();
        starts.dedup();
        Ok(Self {
            id,
            data,
            entries,
            starts,
        })
    }

    /// Números de objeto de la cabecera, con su posición.
    pub(crate) fn numbers(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.entries
            .iter()
            .zip(0u32..)
            .map(|(&(number, _), index)| (number, index))
    }

    /// Objeto `number`, que según la xref está en la posición `index`.
    ///
    /// Si en esa posición hay otro número, se busca por número (algunos
    /// productores escriben índices incorrectos). Los offsets de los errores
    /// son relativos a los datos decodificados.
    pub(crate) fn object(&self, number: u32, index: u32) -> Result<Object, SyntaxError> {
        let at_index = usize::try_from(index)
            .ok()
            .and_then(|index| self.entries.get(index));
        let offset = match at_index {
            Some(&(found, offset)) if found == number => offset,
            _ => {
                let Some(&(_, offset)) = self.entries.iter().find(|(found, _)| *found == number)
                else {
                    let kind = match at_index {
                        Some(&(found, _)) => SyntaxErrorKind::ObjectMismatch {
                            expected: ObjectId::new(number, 0),
                            found: ObjectId::new(found, 0),
                        },
                        None => SyntaxErrorKind::InvalidObjectStream(self.id),
                    };
                    return Err(SyntaxError::new(kind, 0));
                };
                tracing::warn!(stream = %self.id, number, index, "wrong index in xref stream");
                offset
            }
        };

        if offset >= self.data.len() {
            return Err(SyntaxError::new(SyntaxErrorKind::UnexpectedEof, offset));
        }
        let next = self.starts.partition_point(|&start| start <= offset);
        let end = self
            .starts
            .get(next)
            .map_or(self.data.len(), |&end| end.min(self.data.len()));
        // Dentro de un object stream no hay streams (§7.5.7): basta con
        // `parse_object`, sin resolutor de `/Length`.
        Parser::at(&self.data[..end], offset).parse_object()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;

    const ID: ObjectId = ObjectId::new(9, 0);

    /// Object stream con `objects`, como lo escribiría un productor.
    fn build(objects: &[(u32, &str)]) -> (Vec<u8>, usize, usize) {
        let mut header = String::new();
        let mut body = String::new();
        for (number, object) in objects {
            write!(header, "{number} {} ", body.len()).unwrap();
            body.push_str(object);
            body.push('\n');
        }
        let first = header.len();
        ((header + &body).into_bytes(), objects.len(), first)
    }

    fn stream(objects: &[(u32, &str)]) -> ObjectStream {
        let (data, count, first) = build(objects);
        ObjectStream::parse(ID, data, count, first).unwrap()
    }

    #[test]
    fn reads_objects_by_index() {
        let objstm = stream(&[(5, "<< /Type /Font >>"), (7, "[1 2 3]"), (8, "42")]);

        assert_eq!(objstm.object(8, 2).unwrap(), Object::Integer(42));
        assert_eq!(
            objstm.object(7, 1).unwrap().as_array().map(<[Object]>::len),
            Some(3)
        );
        assert!(objstm.object(5, 0).unwrap().as_dict().is_some());
    }

    #[test]
    fn each_object_ends_where_the_next_one_starts() {
        // Un array sin cerrar no se come los objetos siguientes.
        let objstm = stream(&[(5, "[1 2 /A"), (6, "true"), (7, "[3]")]);
        assert_eq!(
            objstm.object(5, 0).unwrap_err().kind(),
            &SyntaxErrorKind::UnexpectedEof
        );
        assert_eq!(objstm.object(6, 1).unwrap(), Object::Boolean(true));

        // Con los offsets desordenados en la cabecera, igual.
        let data = b"7 5 6 0 true [1 2 3]".to_vec();
        let objstm = ObjectStream::parse(ID, data, 2, 8).unwrap();
        assert_eq!(objstm.object(6, 1).unwrap(), Object::Boolean(true));
        assert_eq!(
            objstm.object(7, 0).unwrap().as_array().map(<[Object]>::len),
            Some(3)
        );
    }

    #[test]
    fn references_inside_objects() {
        let objstm = stream(&[(5, "<< /Parent 2 0 R >>")]);
        let object = objstm.object(5, 0).unwrap();
        assert_eq!(
            object.as_dict().and_then(|d| d.get(b"Parent")),
            Some(&Object::Reference(ObjectId::new(2, 0)))
        );
    }

    #[test]
    fn falls_back_to_the_number_when_the_index_is_wrong() {
        let objstm = stream(&[(5, "1"), (7, "2")]);
        assert_eq!(objstm.object(7, 0).unwrap(), Object::Integer(2));
        assert_eq!(objstm.object(5, 99).unwrap(), Object::Integer(1));
    }

    #[test]
    fn missing_objects_are_errors() {
        let objstm = stream(&[(5, "1")]);
        assert_eq!(
            objstm.object(6, 0).unwrap_err().kind(),
            &SyntaxErrorKind::ObjectMismatch {
                expected: ObjectId::new(6, 0),
                found: ObjectId::new(5, 0)
            }
        );
        assert_eq!(
            objstm.object(6, 3).unwrap_err().kind(),
            &SyntaxErrorKind::InvalidObjectStream(ID)
        );
    }

    #[test]
    fn short_headers_and_bad_offsets() {
        // /N dice 3, pero la cabecera solo tiene un par: se conserva.
        let (data, _, first) = build(&[(5, "true")]);
        let objstm = ObjectStream::parse(ID, data, 3, first).unwrap();
        assert_eq!(objstm.object(5, 0).unwrap(), Object::Boolean(true));

        // Sin ningún par legible es un error.
        assert_eq!(
            ObjectStream::parse(ID, b"x y 1".to_vec(), 1, 4)
                .unwrap_err()
                .kind(),
            &SyntaxErrorKind::InvalidObjectStream(ID)
        );

        // Offset más allá de los datos.
        let objstm = ObjectStream::parse(ID, b"5 900 null".to_vec(), 1, 6).unwrap();
        assert_eq!(
            objstm.object(5, 0).unwrap_err().kind(),
            &SyntaxErrorKind::UnexpectedEof
        );
    }

    #[test]
    fn empty_object_stream() {
        let objstm = ObjectStream::parse(ID, Vec::new(), 0, 0).unwrap();
        assert!(objstm.object(1, 0).is_err());
    }
}
