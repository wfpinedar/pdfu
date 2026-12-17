//! Árboles de nombres (§7.9.6): claves de texto ordenadas repartidas en
//! nodos con `/Kids` y hojas con `/Names [clave valor …]`.
//!
//! Se recorren enteros, sin fiarse de `/Limits`: en archivos reales a menudo
//! faltan o están mal, y entonces una búsqueda binaria no encontraría claves
//! que sí existen. El recorrido es iterativo y visita cada nodo una vez, así
//! que un árbol hostil no puede desbordar la pila ni hacer bucles.

use std::collections::HashSet;

use pdfu_syntax::{File, Object};

/// Pares clave-valor del árbol con raíz `root`, en el orden del árbol. Los
/// valores quedan sin resolver; las claves que no son strings (o nombres,
/// que algunos escritores usan) se saltan.
pub(crate) fn entries(file: &File, root: &Object) -> Vec<(Vec<u8>, Object)> {
    let mut entries = Vec::new();
    let mut visited = HashSet::new();
    let mut stack = vec![root.clone()];
    while let Some(node) = stack.pop() {
        if let Object::Reference(id) = node
            && !visited.insert(id)
        {
            tracing::warn!(?id, "name tree node visited twice, skipped");
            continue;
        }
        let Ok(node) = file.resolve(&node) else {
            tracing::warn!("unreadable name tree node, skipped");
            continue;
        };
        let Some(dict) = node.as_dict() else {
            continue;
        };
        if let Some(names) = array(file, dict.get(b"Names")) {
            let (pairs, _) = names.as_chunks::<2>();
            for [key, value] in pairs {
                let key = match file.resolve(key).as_deref() {
                    Ok(Object::String(key)) => key.as_bytes().to_vec(),
                    Ok(Object::Name(key)) => key.as_bytes().to_vec(),
                    _ => {
                        tracing::warn!("name tree key is not a string, skipped");
                        continue;
                    }
                };
                entries.push((key, value.clone()));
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
        let entries = entries(&empty_file(), &root);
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
        assert_eq!(keys(&entries(&empty_file(), &root)), ["nombre"]);
    }
}
