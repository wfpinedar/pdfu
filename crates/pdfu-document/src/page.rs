//! Páginas (§7.7.3.3), con los atributos heredados ya resueltos.

use std::sync::Arc;

use pdfu_syntax::{Dictionary, Object, ObjectId};

use crate::geometry::{Rect, Rotation};

/// Una página del documento.
///
/// Los atributos heredables (§7.7.3.4: `Resources`, `MediaBox`, `CropBox` y
/// `Rotate`) ya vienen resueltos desde sus antecesores en el árbol de páginas.
/// Los valores ausentes o inválidos se sustituyen por los de la norma, como
/// hacen los lectores habituales.
#[derive(Debug, Clone)]
pub struct Page {
    pub(crate) id: Option<ObjectId>,
    pub(crate) dict: Arc<Dictionary>,
    pub(crate) media_box: Rect,
    pub(crate) crop_box: Rect,
    pub(crate) rotation: Rotation,
    pub(crate) user_unit: f64,
    pub(crate) resources: Option<Arc<Object>>,
}

impl Page {
    /// Objeto de la página. `None` si su diccionario estaba escrito
    /// directamente en el `/Kids` de su padre (no es válido, pero ocurre).
    pub fn id(&self) -> Option<ObjectId> {
        self.id
    }

    /// Diccionario de la página, tal como está en el archivo (sin herencia).
    pub fn dict(&self) -> &Dictionary {
        &self.dict
    }

    /// Superficie física del medio. Carta US si no hay uno válido.
    pub fn media_box(&self) -> Rect {
        self.media_box
    }

    /// Región visible: el `/CropBox` recortado por el `MediaBox`, o el
    /// `MediaBox` si no hay uno válido (§14.11.2).
    pub fn crop_box(&self) -> Rect {
        self.crop_box
    }

    /// Rotación al mostrar la página.
    pub fn rotation(&self) -> Rotation {
        self.rotation
    }

    /// Tamaño de la unidad de espacio de usuario en puntos (`/UserUnit`,
    /// PDF 1.6). Normalmente 1.
    pub fn user_unit(&self) -> f64 {
        self.user_unit
    }

    /// Recursos de la página (heredados si no tiene propios): un diccionario
    /// o una referencia a uno, sin resolver.
    pub fn resources(&self) -> Option<&Object> {
        self.resources.as_deref()
    }

    /// Ancho y alto visibles en puntos (1/72 de pulgada): los del `CropBox`,
    /// con `/UserUnit` aplicado e intercambiados si la rotación es de 90° o
    /// 270°. Siempre finitos: un tamaño absurdo satura en `f64::MAX`.
    pub fn size(&self) -> (f64, f64) {
        let width = (self.crop_box.width() * self.user_unit).min(f64::MAX);
        let height = (self.crop_box.height() * self.user_unit).min(f64::MAX);
        if self.rotation.swaps_axes() {
            (height, width)
        } else {
            (width, height)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(crop_box: Rect, rotation: Rotation, user_unit: f64) -> Page {
        Page {
            id: None,
            dict: Arc::new(Dictionary::new()),
            media_box: crop_box,
            crop_box,
            rotation,
            user_unit,
            resources: None,
        }
    }

    #[test]
    fn size_applies_user_unit_and_rotation() {
        let a4 = Rect::new(0.0, 0.0, 595.0, 842.0);
        assert_eq!(page(a4, Rotation::Deg0, 1.0).size(), (595.0, 842.0));
        assert_eq!(page(a4, Rotation::Deg90, 1.0).size(), (842.0, 595.0));
        assert_eq!(page(a4, Rotation::Deg180, 2.0).size(), (1190.0, 1684.0));
        assert_eq!(page(a4, Rotation::Deg270, 0.5).size(), (421.0, 297.5));
    }

    #[test]
    fn huge_sizes_saturate_instead_of_becoming_infinite() {
        let huge = Rect::new(0.0, 0.0, f64::MAX, 1.0);
        assert_eq!(
            page(huge, Rotation::Deg0, 75_000.0).size(),
            (f64::MAX, 75_000.0)
        );
    }
}
