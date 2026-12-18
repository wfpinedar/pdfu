//! Árboles de nombres (§7.9.6) y de números (§7.9.7): claves ordenadas
//! repartidas en nodos con `/Kids` y hojas con `/Names [clave valor …]` o
//! `/Nums [clave valor …]`.
//!
//! Se recorren enteros, sin fiarse de `/Limits`: en archivos reales a menudo
//! faltan o están mal, y entonces una búsqueda binaria no encontraría claves
//! que sí existen. El recorrido es iterativo y visita cada nodo una vez, así
//! que un árbol hostil no puede desbordar la pila ni hacer bucles.

use std::collections::HashSet;

use pdfu_syntax::{File, Object};

/// Pares del árbol de nombres con raíz `root`, en el orden del árbol. Los
/// valores quedan sin resolver; las claves que no son strings (o nombres,
/// que algunos escritores usan) se saltan.
pub(crate) fn names(file: &File, root: &Object) -> Vec<(Vec<u8>, Object)> {
    leaves(file, root, b"Names")
        .into_iter()
        .filter_map(|(key, value)| match key {
            Object::String(key) => Some((key.as_bytes().to_vec(), value)),
            Object::Name(key) => Some((key.as_bytes().to_vec(), value)),
            _ => {
                tracing::warn!("name tree key is not a string, skipped");
                None
            }
        })
        .collect()
}

/// Pares del árbol de números con raíz `root`, en el orden del árbol. Los
/// valores quedan sin resolver; las claves que no son enteros se saltan y
/// se cuentan en el segundo valor devuelto.
pub(crate) fn numbers(file: &File, root: &Object) -> (Vec<(i64, Object)>, usize) {
    let mut invalid = 0;
    let entries = leaves(file, root, b"Nums")
        .into_iter()
        .filter_map(|(key, value)| {
            if let Object::Integer(key) = key {
                Some((key, value))
            } else {
                tracing::warn!("number tree key is not an integer, skipped");
                invalid += 1;
                None
            }
        })
        .collect();
    (entries, invalid)
}

/// Pares `[clave valor]` de las hojas (`leaf_key`), con la clave resuelta.
fn leaves(file: &File, root: &Object, leaf_key: &[u8]) -> Vec<(Object, Object)> {
    let mut entries = Vec::new();
    let mut visited = HashSet::new();
    let mut stack = vec![root.clone()];
    while let Some(node) = stack.pop() {
        if let Object::Reference(id) = node
            && !visited.insert(id)
        {
            tracing::warn!(?id, "tree node visited twice, skipped");
            continue;
        }
        let Ok(node) = file.resolve(&node) else {
            tracing::warn!("unreadable tree node, skipped");
            continue;
        };
        let Some(dict) = node.as_dict() else {
            continue;
        };
        if let Some(pairs) = array(file, dict.get(leaf_key)) {
            let (pairs, rest) = pairs.as_chunks::<2>();
            if !rest.is_empty() {
                tracing::warn!("tree leaf with an odd number of elements, last one skipped");
            }
            for [key, value] in pairs {
                let Ok(key) = file.resolve(key) else {
                    tracing::warn!("unreadable tree key, skipped");
                    continue;
                };
                entries.push((Object::clone(&key), value.clone()));
            }
        }
        if let Some(kids) = array(file, dict.get(b"Kids")) {
            // En orden inverso: la pila devuelve primero el primer hijo.
            stack.extend(kids.iter().rev().cloned());
        }
    }
    entries
}

/// Array (resuelto) de un valor opcional.
fn array(file: &File, value: Option<&Object>) -> Option<Vec<Object>> {
    let value = file.resolve(value?).ok()?;
    value.as_array().map(<[Object]>::to_vec)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pdfu_syntax::{Dictionary, Name, ObjectId, PdfString};

    fn string(text: &str) -> Object {
        Object::String(PdfString::literal(text.as_bytes()))
    }

    fn dict(entries: Vec<(&str, Object)>) -> Object {
        let mut dict = Dictionary::new();
        for (key, value) in entries {
            dict.insert(Name::from(key), value);
        }
        Object::Dictionary(dict)
    }

    fn keys(entries: &[(Vec<u8>, Object)]) -> Vec<String> {
        entries
            .iter()
            .map(|(key, _)| String::from_utf8_lossy(key).into_owned())
            .collect()
    }

    fn empty_file() -> File {
        File::parse(
            b"%PDF-1.7\n1 0 obj\n<< /Type /Catalog >>\nendobj\ntrailer\n<< /Root 1 0 R >>\n"
                .to_vec(),
        )
        .unwrap()
    }

    #[test]
    fn direct_tree_in_order() {
        let leaf = |a: &str, b: &str| {
            dict(vec![(
                "Names",
                Object::Array(vec![
                    string(a),
                    Object::Integer(1),
                    string(b),
                    Object::Integer(2),
                ]),
            )])
        };
        let root = dict(vec![(
            "Kids",
            Object::Array(vec![leaf("a", "b"), leaf("c", "d")]),
        )]);
        let entries = names(&empty_file(), &root);
        assert_eq!(keys(&entries), ["a", "b", "c", "d"]);
        assert_eq!(entries[3].1, Object::Integer(2));
    }

    #[test]
    fn tolerates_bad_keys_odd_arrays_and_missing_nodes() {
        let root = dict(vec![
            (
                "Names",
                Object::Array(vec![
                    Object::Integer(7),
                    Object::Null,
                    Object::Name(Name::from("nombre")),
                    Object::Integer(1),
                    string("huérfana"),
                ]),
            ),
            (
                "Kids",
                Object::Array(vec![Object::Reference(ObjectId::new(40, 0)), Object::Null]),
            ),
        ]);
        assert_eq!(keys(&names(&empty_file(), &root)), ["nombre"]);
    }

    #[test]
    fn number_tree_keeps_integer_keys_in_tree_order() {
        let leaf = |pairs: Vec<Object>| dict(vec![("Nums", Object::Array(pairs))]);
        let root = dict(vec![(
            "Kids",
            Object::Array(vec![
                leaf(vec![
                    Object::Integer(0),
                    string("cero"),
                    string("3"),
                    string("clave de texto"),
                ]),
                leaf(vec![
                    Object::Integer(7),
                    string("siete"),
                    Object::Real(8.0),
                    string("clave real"),
                    Object::Integer(-1),
                ]),
            ]),
        )]);
        let (entries, invalid) = numbers(&empty_file(), &root);
        assert_eq!(
            entries,
            [(0, string("cero")), (7, string("siete"))],
            "las claves que no son enteros se descartan"
        );
        assert_eq!(invalid, 2);
    }

    #[test]
    fn names_are_not_read_as_numbers() {
        let root = dict(vec![(
            "Names",
            Object::Array(vec![Object::Integer(1), string("uno")]),
        )]);
        assert_eq!(numbers(&empty_file(), &root), (Vec::new(), 0));
    }
}
