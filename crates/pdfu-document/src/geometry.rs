//! Geometría de página: rectángulos (§7.9.5) y rotación (§7.7.3.3).

use std::fmt;

/// Rectángulo en espacio de usuario, normalizado: `left <= right` y
/// `bottom <= top`. Las unidades son de espacio de usuario (1/72 de pulgada
/// salvo que la página tenga `/UserUnit`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    /// Coordenada x del borde izquierdo.
    pub left: f64,
    /// Coordenada y del borde inferior.
    pub bottom: f64,
    /// Coordenada x del borde derecho.
    pub right: f64,
    /// Coordenada y del borde superior.
    pub top: f64,
}

impl Rect {
    /// Carta US (8,5 × 11 pulgadas): el `MediaBox` que se asume cuando una
    /// página no tiene uno válido, como hacen los lectores habituales.
    pub const LETTER: Self = Self {
        left: 0.0,
        bottom: 0.0,
        right: 612.0,
        top: 792.0,
    };

    /// Rectángulo con dos esquinas opuestas cualesquiera (la norma permite
    /// escribirlas en cualquier orden).
    pub fn new(x0: f64, y0: f64, x1: f64, y1: f64) -> Self {
        Self {
            left: x0.min(x1),
            bottom: y0.min(y1),
            right: x0.max(x1),
            top: y0.max(y1),
        }
    }

    /// Rectángulo a partir de los cuatro números de un array PDF
    /// `[x0 y0 x1 y1]`. `None` si no son cuatro números finitos o si el ancho
    /// o el alto desbordan (`[-1e308 0 1e308 1]`).
    pub fn from_numbers(numbers: &[f64]) -> Option<Self> {
        match numbers {
            // `min` y `max` ignoran NaN: hay que comprobar cada número.
            &[x0, y0, x1, y1] if numbers.iter().all(|n| n.is_finite()) => {
                Some(Self::new(x0, y0, x1, y1))
                    .filter(|rect| rect.width().is_finite() && rect.height().is_finite())
            }
            _ => None,
        }
    }

    /// Ancho.
    pub fn width(&self) -> f64 {
        self.right - self.left
    }

    /// Alto.
    pub fn height(&self) -> f64 {
        self.top - self.bottom
    }

    /// Sin área: ancho o alto nulos.
    pub fn is_empty(&self) -> bool {
        self.width() <= 0.0 || self.height() <= 0.0
    }

    /// Intersección con `other`, si tiene área.
    pub fn intersection(&self, other: &Self) -> Option<Self> {
        let rect = Self {
            left: self.left.max(other.left),
            bottom: self.bottom.max(other.bottom),
            right: self.right.min(other.right),
            top: self.top.min(other.top),
        };
        (rect.left < rect.right && rect.bottom < rect.top).then_some(rect)
    }
}

impl fmt::Display for Rect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "[{} {} {} {}]",
            self.left, self.bottom, self.right, self.top
        )
    }
}

/// Rotación de una página al mostrarla, en el sentido de las agujas del reloj.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Rotation {
    /// Sin rotación.
    #[default]
    Deg0,
    /// 90°.
    Deg90,
    /// 180°.
    Deg180,
    /// 270°.
    Deg270,
}

impl Rotation {
    /// Rotación a partir del valor de `/Rotate`: un múltiplo de 90, también
    /// negativo o mayor que 360 (`-90` equivale a `270`). `None` si no es
    /// múltiplo de 90.
    pub fn from_degrees(degrees: i64) -> Option<Self> {
        if degrees % 90 != 0 {
            return None;
        }
        Some(match degrees.rem_euclid(360) {
            0 => Self::Deg0,
            90 => Self::Deg90,
            180 => Self::Deg180,
            _ => Self::Deg270,
        })
    }

    /// Grados: 0, 90, 180 o 270.
    pub fn degrees(self) -> u16 {
        match self {
            Self::Deg0 => 0,
            Self::Deg90 => 90,
            Self::Deg180 => 180,
            Self::Deg270 => 270,
        }
    }

    /// Intercambia ancho y alto al mostrar la página (90° o 270°).
    pub fn swaps_axes(self) -> bool {
        matches!(self, Self::Deg90 | Self::Deg270)
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::float_cmp,
        reason = "valores enteros, exactos en f64 (allow y no expect: clippy 1.92 avisa y versiones posteriores no)"
    )]

    use super::*;
    use proptest::prelude::*;

    #[test]
    fn corners_in_any_order_are_normalized() {
        let expected = Rect::new(0.0, 0.0, 612.0, 792.0);
        assert_eq!(expected, Rect::LETTER);
        assert_eq!(Rect::new(612.0, 792.0, 0.0, 0.0), expected);
        assert_eq!(Rect::new(0.0, 792.0, 612.0, 0.0), expected);
        assert_eq!(Rect::LETTER.width(), 612.0);
        assert_eq!(Rect::LETTER.height(), 792.0);
    }

    #[test]
    fn only_four_finite_numbers_make_a_rect() {
        assert_eq!(
            Rect::from_numbers(&[0.0, 0.0, 595.0, 842.0]),
            Some(Rect::new(0.0, 0.0, 595.0, 842.0))
        );
        assert_eq!(Rect::from_numbers(&[0.0, 0.0, 595.0]), None);
        assert_eq!(Rect::from_numbers(&[0.0, 0.0, 1.0, 2.0, 3.0]), None);
        assert_eq!(Rect::from_numbers(&[0.0, 0.0, f64::INFINITY, 2.0]), None);
        assert_eq!(Rect::from_numbers(&[0.0, f64::NAN, 1.0, 2.0]), None);
        assert_eq!(Rect::from_numbers(&[-1e308, 0.0, 1e308, 1.0]), None);
    }

    #[test]
    fn intersection_needs_area() {
        let a = Rect::new(0.0, 0.0, 10.0, 10.0);
        assert_eq!(
            a.intersection(&Rect::new(5.0, -5.0, 20.0, 5.0)),
            Some(Rect::new(5.0, 0.0, 10.0, 5.0))
        );
        // Solo se tocan en un borde.
        assert_eq!(a.intersection(&Rect::new(10.0, 0.0, 20.0, 10.0)), None);
        assert_eq!(a.intersection(&Rect::new(20.0, 20.0, 30.0, 30.0)), None);
    }

    #[test]
    fn empty_rects() {
        assert!(Rect::new(0.0, 0.0, 0.0, 10.0).is_empty());
        assert!(!Rect::LETTER.is_empty());
    }

    #[test]
    fn rotations_are_normalized_multiples_of_90() {
        for (degrees, expected) in [
            (0, Rotation::Deg0),
            (90, Rotation::Deg90),
            (180, Rotation::Deg180),
            (270, Rotation::Deg270),
            (360, Rotation::Deg0),
            (450, Rotation::Deg90),
            (-90, Rotation::Deg270),
            (-180, Rotation::Deg180),
            (-450, Rotation::Deg270),
        ] {
            assert_eq!(Rotation::from_degrees(degrees), Some(expected), "{degrees}");
        }
        assert_eq!(Rotation::from_degrees(45), None);
        assert_eq!(Rotation::from_degrees(i64::MAX), None);
        assert_eq!(Rotation::from_degrees(i64::MIN), None);
        assert_eq!(
            Rotation::from_degrees(i64::MIN / 90 * 90),
            Some(Rotation::Deg0)
        );
    }

    #[test]
    fn quarter_turns_swap_axes() {
        assert!(!Rotation::Deg0.swaps_axes());
        assert!(Rotation::Deg90.swaps_axes());
        assert!(!Rotation::Deg180.swaps_axes());
        assert!(Rotation::Deg270.swaps_axes());
        assert_eq!(Rotation::default().degrees(), 0);
    }

    proptest! {
        #[test]
        fn rects_are_always_normalized(
            x0 in -1e6..1e6f64, y0 in -1e6..1e6f64, x1 in -1e6..1e6f64, y1 in -1e6..1e6f64,
        ) {
            let rect = Rect::new(x0, y0, x1, y1);
            prop_assert!(rect.width() >= 0.0 && rect.height() >= 0.0);
            prop_assert_eq!(Rect::new(x1, y1, x0, y0), rect);
        }

        #[test]
        fn intersection_is_commutative_and_contained(
            a in proptest::array::uniform4(-1e3..1e3f64),
            b in proptest::array::uniform4(-1e3..1e3f64),
        ) {
            let a = Rect::new(a[0], a[1], a[2], a[3]);
            let b = Rect::new(b[0], b[1], b[2], b[3]);
            let ab = a.intersection(&b);
            prop_assert_eq!(ab, b.intersection(&a));
            if let Some(i) = ab {
                prop_assert!(!i.is_empty());
                prop_assert!(i.left >= a.left && i.right <= a.right);
                prop_assert!(i.bottom >= b.bottom && i.top <= b.top);
            }
        }

        #[test]
        fn rotation_of_multiples_of_90_round_trips(turns in -1_000_000i64..1_000_000) {
            let rotation = Rotation::from_degrees(turns * 90).unwrap();
            prop_assert_eq!(i64::from(rotation.degrees()), (turns * 90).rem_euclid(360));
        }
    }
}
