//! Árbol de páginas (§7.7.3): recorrido con herencia de atributos y
//! tolerancia a árboles rotos.
//!
//! El recorrido es iterativo (pila explícita) y cada nodo se visita una sola
//! vez: un árbol hostil no puede desbordar la pila ni hacer bucles. Si el árbol
//! no da ninguna página, se buscan los objetos `/Type /Page` del archivo.

use std::collections::HashSet;
use std::sync::Arc;

use pdfu_syntax::{Dictionary, File, Name, Object, ObjectId, XrefEntry};

use crate::geometry::{Rect, Rotation};
use crate::page::Page;

/// Páginas encontradas y cómo se encontraron.
pub(crate) struct PageTree {
    pub(crate) pages: Vec<Page>,
    /// El árbol no servía: las páginas salen de buscar `/Type /Page`.
    pub(crate) recovered: bool,
}

/// Lee las páginas a partir del catálogo.
pub(crate) fn read(file: &File, catalog: &Dictionary) -> PageTree {
    let pages = walk(file, catalog.get(b"Pages"));
    if !pages.is_empty() {
        return PageTree {
            pages,
            recovered: false,
        };
    }
    let pages = scan(file);
    if !pages.is_empty() {
        tracing::warn!(
            count = pages.len(),
            "unusable page tree, pages found by looking for /Type /Page objects"
        );
    }
    PageTree {
        recovered: !pages.is_empty(),
        pages,
    }
}

/// Atributos heredables (§7.7.3.4) acumulados desde la raíz.
#[derive(Debug, Clone, Default)]
struct Inherited {
    resources: Option<Arc<Object>>,
    media_box: Option<Rect>,
    crop_box: Option<Rect>,
    rotation: Option<Rotation>,
}

impl Inherited {
    /// Los atributos válidos de `node` sustituyen a los heredados.
    fn merge(&self, file: &File, node: &Dictionary) -> Self {
        Self {
            resources: resources(node).or_else(|| self.resources.clone()),
            media_box: rect(file, node, b"MediaBox").or(self.media_box),
            crop_box: rect(file, node, b"CropBox").or(self.crop_box),
            rotation: rotation(file, node).or(self.rotation),
        }
    }
}

/// Recorrido en profundidad desde `root`, en el orden de `/Kids`.
fn walk(file: &File, root: Option<&Object>) -> Vec<Page> {
    let mut pages = Vec::new();
    let Some(root) = root else {
        tracing::warn!("catalog without /Pages");
        return pages;
    };

    let mut visited = HashSet::new();
    let mut declared_count = None;
    let mut stack = vec![(root.clone(), Inherited::default())];
    while let Some((node, inherited)) = stack.pop() {
        let Some((id, object)) = load_node(file, &node, &mut visited) else {
            continue;
        };
        let Some(dict) = object.as_dict() else {
            tracing::warn!(?id, "page tree node is not a dictionary, skipped");
            continue;
        };
        if declared_count.is_none() {
            declared_count = Some(dict.get(b"Count").and_then(Object::as_integer));
        }
        let attributes = inherited.merge(file, dict);

        if !is_intermediate_node(dict) {
            pages.push(page(file, id, dict, &attributes));
            continue;
        }
        let Some(kids) = dict.get(b"Kids") else {
            tracing::warn!(?id, "page tree node without /Kids");
            continue;
        };
        match file.resolve(kids).ok().as_deref() {
            // En orden inverso: la pila devuelve primero el primer hijo.
            Some(Object::Array(items)) => stack.extend(
                items
                    .iter()
                    .rev()
                    .map(|kid| (kid.clone(), attributes.clone())),
            ),
            // Como poppler: un /Kids que lleva a un solo nodo es ese nodo.
            // Se apila el original (la referencia) para detectar ciclos.
            Some(Object::Dictionary(_)) => {
                tracing::warn!(?id, "page tree /Kids is a single node instead of an array");
                stack.push((kids.clone(), attributes));
            }
            _ => tracing::warn!(?id, "page tree node without a valid /Kids array"),
        }
    }

    if let Some(Some(count)) = declared_count
        && usize::try_from(count).ok() != Some(pages.len())
    {
        tracing::warn!(
            declared = count,
            found = pages.len(),
            "page tree /Count does not match its pages"
        );
    }
    pages
}

/// Objeto de un nodo del árbol: una referencia (que no se haya visitado ya)
/// o, tolerando escritores incorrectos, un diccionario directo.
fn load_node(
    file: &File,
    node: &Object,
    visited: &mut HashSet<ObjectId>,
) -> Option<(Option<ObjectId>, Arc<Object>)> {
    match node {
        Object::Reference(id) => {
            if !visited.insert(*id) {
                tracing::warn!(%id, "page tree node reached twice (cycle or shared kid), skipped");
                return None;
            }
            match file.get(*id) {
                Ok(object) => Some((Some(*id), object)),
                Err(error) => {
                    tracing::warn!(%id, %error, "unreadable page tree node, skipped");
                    None
                }
            }
        }
        Object::Dictionary(_) => Some((None, Arc::new(node.clone()))),
        _ => {
            tracing::warn!("page tree kid is neither a reference nor a dictionary, skipped");
            None
        }
    }
}

/// Nodo intermedio (`/Type /Pages`) u hoja. Sin `/Type`, decide `/Kids`.
fn is_intermediate_node(dict: &Dictionary) -> bool {
    match dict
        .get(b"Type")
        .and_then(Object::as_name)
        .map(Name::as_bytes)
    {
        Some(b"Pages") => true,
        Some(b"Page") => false,
        _ => dict.contains_key(b"Kids"),
    }
}

/// Último recurso: los objetos `/Type /Page` del archivo, por número de
/// objeto, con la herencia que dé su cadena `/Parent`.
fn scan(file: &File) -> Vec<Page> {
    let ids: Vec<ObjectId> = file
        .xref()
        .iter()
        .filter_map(|(number, entry)| match entry {
            XrefEntry::InUse { generation, .. } => Some(ObjectId::new(number, generation)),
            XrefEntry::Compressed { .. } => Some(ObjectId::new(number, 0)),
            _ => None,
        })
        .collect();

    let mut pages = Vec::new();
    for id in ids {
        let Ok(object) = file.get(id) else {
            continue;
        };
        let Some(dict) = object.as_dict() else {
            continue;
        };
        let is_page = dict
            .get(b"Type")
            .and_then(Object::as_name)
            .is_some_and(|name| name.as_bytes() == b"Page");
        if is_page {
            let attributes = inherited_from_parents(file, dict).merge(file, dict);
            pages.push(page(file, Some(id), dict, &attributes));
        }
    }
    pages
}

/// Atributos heredados siguiendo `/Parent` hacia arriba (sin repetir nodos).
fn inherited_from_parents(file: &File, page: &Dictionary) -> Inherited {
    let mut ancestors = Vec::new();
    let mut visited = HashSet::new();
    let mut parent = page.get(b"Parent").and_then(Object::as_reference);
    while let Some(id) = parent {
        if !visited.insert(id) {
            break;
        }
        let Ok(object) = file.get(id) else {
            break;
        };
        parent = object
            .as_dict()
            .and_then(|dict| dict.get(b"Parent"))
            .and_then(Object::as_reference);
        ancestors.push(object);
    }
    ancestors
        .iter()
        .rev()
        .filter_map(|object| object.as_dict())
        .fold(Inherited::default(), |inherited, node| {
            inherited.merge(file, node)
        })
}

fn page(file: &File, id: Option<ObjectId>, dict: &Dictionary, attributes: &Inherited) -> Page {
    let media_box = attributes
        .media_box
        .filter(|rect| !rect.is_empty())
        .unwrap_or(Rect::LETTER);
    let crop_box = attributes
        .crop_box
        .and_then(|crop| crop.intersection(&media_box))
        .unwrap_or(media_box);
    Page {
        id,
        dict: Arc::new(dict.clone()),
        media_box,
        crop_box,
        rotation: attributes.rotation.unwrap_or_default(),
        user_unit: user_unit(file, dict),
        resources: attributes.resources.clone(),
    }
}

/// `/Resources` propio: un diccionario o una referencia (se resuelve al
/// usarlo).
fn resources(node: &Dictionary) -> Option<Arc<Object>> {
    let object = node.get(b"Resources")?;
    if let Object::Dictionary(_) | Object::Reference(_) = object {
        Some(Arc::new(object.clone()))
    } else {
        tracing::warn!("/Resources is not a dictionary, ignored");
        None
    }
}

/// Número de `object`, resolviendo una referencia.
fn number(file: &File, object: &Object) -> Option<f64> {
    file.resolve(object).ok()?.as_number()
}

/// Rectángulo `key` del nodo, si existe y es válido.
fn rect(file: &File, node: &Dictionary, key: &[u8]) -> Option<Rect> {
    let value = node.get(key)?;
    let rect = file.resolve(value).ok().and_then(|array| {
        let numbers: Option<Vec<f64>> = array
            .as_array()?
            .iter()
            .map(|item| number(file, item))
            .collect();
        Rect::from_numbers(&numbers?)
    });
    if rect.is_none() {
        tracing::warn!(
            key = %String::from_utf8_lossy(key),
            "invalid rectangle, ignored"
        );
    }
    rect
}

/// `/Rotate` del nodo, si existe y es múltiplo de 90.
fn rotation(file: &File, node: &Dictionary) -> Option<Rotation> {
    let value = node.get(b"Rotate")?;
    let degrees = number(file, value).filter(|n| n.fract() == 0.0 && n.abs() < 1e15);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "entero comprobado y por debajo de 1e15"
    )]
    let rotation = degrees.and_then(|degrees| Rotation::from_degrees(degrees as i64));
    if rotation.is_none() {
        tracing::warn!("/Rotate is not a multiple of 90, ignored");
    }
    rotation
}

/// Mayor `/UserUnit` admitido (límite de implementación, anexo C).
const MAX_USER_UNIT: f64 = 75_000.0;

/// `/UserUnit` (no se hereda): un número positivo hasta [`MAX_USER_UNIT`];
/// 1 si falta o no vale.
fn user_unit(file: &File, page: &Dictionary) -> f64 {
    page.get(b"UserUnit")
        .and_then(|value| number(file, value))
        .filter(|unit| *unit > 0.0 && *unit <= MAX_USER_UNIT)
        .unwrap_or(1.0)
}
