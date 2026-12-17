//! Marcadores (outline, §12.3.3): árbol de títulos que llevan a destinos.
//!
//! Cada nivel es una lista enlazada (`/First`, `/Next`). Un archivo hostil
//! puede enlazarla en ciclo o anidarla sin fin: cada elemento se visita una
//! sola vez y la profundidad se limita a [`MAX_DEPTH`].

use std::collections::HashSet;

use pdfu_syntax::{Dictionary, Object, ObjectId};

use crate::destination::{Resolver, Target};
use crate::text::decode_text_string;

/// Niveles de anidamiento que se leen. Los índices reales rara vez pasan de
/// 6; más allá, se ignoran los hijos.
pub const MAX_DEPTH: usize = 64;

/// Un marcador.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct OutlineItem {
    /// Título (vacío si falta).
    pub title: String,
    /// Adónde lleva; `None` si no lleva a ninguna parte.
    pub target: Option<Target>,
    /// Sus hijos se muestran desplegados (`/Count` positivo).
    pub open: bool,
    /// Color del título (`/C`, RGB de 0 a 1), si no es el negro por defecto.
    pub color: Option<[f32; 3]>,
    /// Título en negrita (`/F`, bit 2).
    pub bold: bool,
    /// Título en cursiva (`/F`, bit 1).
    pub italic: bool,
    /// Marcadores hijos.
    pub children: Vec<OutlineItem>,
}

impl OutlineItem {
    /// Número de descendientes (hijos, nietos…).
    pub fn descendant_count(&self) -> usize {
        self.children
            .iter()
            .map(|child| 1 + child.descendant_count())
            .sum()
    }
}

/// Lee los marcadores del catálogo.
pub(crate) fn read(resolver: &Resolver<'_>, catalog: &Dictionary) -> Vec<OutlineItem> {
    let file = resolver.file;
    let Some(root) = catalog.get(b"Outlines") else {
        return Vec::new();
    };
    let mut visited = HashSet::new();
    if let Object::Reference(id) = root {
        visited.insert(*id);
    }
    let Some(root) = file.resolve(root).ok() else {
        tracing::warn!("unreadable /Outlines");
        return Vec::new();
    };
    let Some(first) = root.as_dict().and_then(|root| root.get(b"First")) else {
        return Vec::new();
    };
    let mut reader = Reader { resolver, visited };
    reader.siblings(first, 0)
}

struct Reader<'r, 'd> {
    resolver: &'r Resolver<'d>,
    /// Elementos ya leídos: un ciclo termina la lista en la que aparece.
    visited: HashSet<ObjectId>,
}

impl Reader<'_, '_> {
    /// Lista que empieza en `first`, siguiendo `/Next`.
    fn siblings(&mut self, first: &Object, depth: usize) -> Vec<OutlineItem> {
        let file = self.resolver.file;
        let mut items = Vec::new();
        let mut next = Some(first.clone());
        while let Some(object) = next.take() {
            if let Object::Reference(id) = object
                && !self.visited.insert(id)
            {
                tracing::warn!(?id, "outline item visited twice, list cut");
                break;
            }
            let Ok(resolved) = file.resolve(&object) else {
                tracing::warn!("unreadable outline item, list cut");
                break;
            };
            let Some(dict) = resolved.as_dict() else {
                break;
            };
            let children = match dict.get(b"First") {
                Some(first) if depth + 1 < MAX_DEPTH => self.siblings(first, depth + 1),
                Some(_) => {
                    tracing::warn!(depth, "outline nested too deep, children ignored");
                    Vec::new()
                }
                None => Vec::new(),
            };
            items.push(self.item(dict, children));
            next = dict.get(b"Next").cloned();
        }
        items
    }

    fn item(&self, dict: &Dictionary, children: Vec<OutlineItem>) -> OutlineItem {
        let file = self.resolver.file;
        let value = |key: &[u8]| dict.get(key).and_then(|value| file.resolve(value).ok());
        let title = value(b"Title")
            .and_then(|title| {
                title
                    .as_string()
                    .map(|title| decode_text_string(title.as_bytes()))
            })
            .unwrap_or_default();
        let flags = value(b"F")
            .and_then(|flags| flags.as_integer())
            .unwrap_or(0);
        OutlineItem {
            title,
            target: self.resolver.target(dict),
            open: value(b"Count")
                .and_then(|count| count.as_integer())
                .is_some_and(|count| count > 0),
            color: value(b"C").and_then(|color| rgb(file, color.as_array()?)),
            bold: flags & 2 != 0,
            italic: flags & 1 != 0,
            children,
        }
    }
}

/// Color RGB de un array de tres números, acotados a [0, 1]. El negro (el
/// valor por defecto) se omite.
fn rgb(file: &pdfu_syntax::File, array: &[Object]) -> Option<[f32; 3]> {
    let [r, g, b] = array else {
        return None;
    };
    let channel = |object: &Object| -> Option<f32> {
        let value = file.resolve(object).ok()?.as_number()?;
        #[expect(
            clippy::cast_possible_truncation,
            reason = "valor acotado a [0, 1]: f32 basta"
        )]
        value.is_finite().then(|| value.clamp(0.0, 1.0) as f32)
    };
    let color = [channel(r)?, channel(g)?, channel(b)?];
    // Los canales ya están acotados a [0, 1]: negro si ninguno es positivo.
    color.iter().any(|&channel| channel > 0.0).then_some(color)
}
