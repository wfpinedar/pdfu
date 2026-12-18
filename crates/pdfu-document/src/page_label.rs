//! Etiquetas de página (§12.4.2): el número que el documento muestra en cada
//! página («iv», «A-3», «Portada»), que puede no coincidir con su posición.
//!
//! El catálogo las guarda en `/PageLabels`, un árbol de números cuyas claves
//! son el índice (desde 0) de la primera página de cada rango, y cuyos
//! valores son diccionarios con el estilo (`/S`), un prefijo (`/P`) y el
//! primer número del rango (`/St`, 1 si falta).
//!
//! Tolerancia, como pdf.js y poppler: se descartan las entradas con clave
//! fuera de las páginas, repetida (vale la primera) o con un valor que no es
//! un diccionario; un `/St` inválido vale 1 y un `/S` desconocido se trata
//! como ausente (solo el prefijo). Las páginas anteriores al primer rango no
//! tienen etiqueta: quien la muestre usa su número de página.

use pdfu_syntax::{Dictionary, File, Name, Object};

use crate::text::decode_text_string;
use crate::tree;

/// Mayor número que se escribe en números romanos; por encima se usan
/// cifras decimales. La notación clásica no pasa de 3999 (MMMCMXCIX).
pub const MAX_ROMAN: u64 = 3999;

/// Mayor número que se escribe con letras: 100 repeticiones de la Z. Por
/// encima se usan cifras decimales, para que un `/St` enorme no produzca
/// etiquetas de megabytes.
pub const MAX_LETTERS: u64 = 26 * 100;

/// Estilo de numeración de un rango (`/S`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NumberingStyle {
    /// `/D`: 1, 2, 3…
    Decimal,
    /// `/R`: I, II, III…
    UpperRoman,
    /// `/r`: i, ii, iii…
    LowerRoman,
    /// `/A`: A … Z, AA … ZZ, AAA…
    UpperLetters,
    /// `/a`: a … z, aa … zz, aaa…
    LowerLetters,
}

impl NumberingStyle {
    /// Estilo de un nombre de `/S`, si es uno de los de la norma.
    pub fn from_name(name: &[u8]) -> Option<Self> {
        match name {
            b"D" => Some(Self::Decimal),
            b"R" => Some(Self::UpperRoman),
            b"r" => Some(Self::LowerRoman),
            b"A" => Some(Self::UpperLetters),
            b"a" => Some(Self::LowerLetters),
            _ => None,
        }
    }

    /// Nombre de `/S` de este estilo.
    pub fn name(self) -> &'static str {
        match self {
            Self::Decimal => "D",
            Self::UpperRoman => "R",
            Self::LowerRoman => "r",
            Self::UpperLetters => "A",
            Self::LowerLetters => "a",
        }
    }

    /// `number` escrito en este estilo. Los números que el estilo no puede
    /// escribir (el 0, o los mayores que [`MAX_ROMAN`] o [`MAX_LETTERS`]) se
    /// escriben en decimal.
    ///
    /// ```
    /// use pdfu_document::NumberingStyle;
    ///
    /// assert_eq!(NumberingStyle::LowerRoman.format(14), "xiv");
    /// assert_eq!(NumberingStyle::UpperLetters.format(28), "BB");
    /// assert_eq!(NumberingStyle::UpperRoman.format(4000), "4000");
    /// ```
    pub fn format(self, number: u64) -> String {
        match self {
            Self::UpperRoman if (1..=MAX_ROMAN).contains(&number) => roman(number),
            Self::LowerRoman if (1..=MAX_ROMAN).contains(&number) => {
                roman(number).to_ascii_lowercase()
            }
            Self::UpperLetters if (1..=MAX_LETTERS).contains(&number) => letters(number, b'A'),
            Self::LowerLetters if (1..=MAX_LETTERS).contains(&number) => letters(number, b'a'),
            _ => number.to_string(),
        }
    }
}

/// Números romanos en mayúsculas, para `1..=MAX_ROMAN`.
fn roman(mut number: u64) -> String {
    const SYMBOLS: [(u64, &str); 13] = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut text = String::new();
    for (value, symbol) in SYMBOLS {
        while number >= value {
            text.push_str(symbol);
            number -= value;
        }
    }
    text
}

/// Letras de la norma, para `1..=MAX_LETTERS`: la letra avanza con cada
/// número y se repite una vez más cada 26 (A … Z, AA … ZZ, AAA…).
fn letters(number: u64, first: u8) -> String {
    let index = number - 1;
    let letter = char::from(first + u8::try_from(index % 26).unwrap_or(0));
    let repeat = usize::try_from(index / 26 + 1).unwrap_or(1);
    std::iter::repeat_n(letter, repeat).collect()
}

/// Rango de páginas que comparten estilo y prefijo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LabelRange {
    /// Índice (desde 0) de la primera página del rango.
    pub start: usize,
    /// Estilo de numeración; `None` si las etiquetas son solo el prefijo.
    pub style: Option<NumberingStyle>,
    /// Prefijo de todas las etiquetas del rango (`/P`); puede estar vacío.
    pub prefix: String,
    /// Número de la primera página del rango (`/St`), al menos 1.
    pub first_number: u64,
}

impl LabelRange {
    /// Etiqueta de la página `index`, que debe estar en este rango
    /// (`index >= start`).
    pub fn label(&self, index: usize) -> String {
        let Some(style) = self.style else {
            return self.prefix.clone();
        };
        let offset = u64::try_from(index.saturating_sub(self.start)).unwrap_or(u64::MAX);
        let number = self.first_number.saturating_add(offset);
        let mut label = self.prefix.clone();
        label.push_str(&style.format(number));
        label
    }
}

/// Etiquetas de página de un documento: rangos ordenados por su primera
/// página. Vacío si el documento no tiene `/PageLabels`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageLabels {
    ranges: Vec<LabelRange>,
    page_count: usize,
    invalid: usize,
}

impl PageLabels {
    /// Rangos, ordenados por su primera página y sin repetidas.
    pub fn ranges(&self) -> &[LabelRange] {
        &self.ranges
    }

    /// El documento no tiene etiquetas de página (utilizables).
    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    /// Rango al que pertenece la página `index`.
    pub fn range_of(&self, index: usize) -> Option<&LabelRange> {
        if index >= self.page_count {
            return None;
        }
        let after = self.ranges.partition_point(|range| range.start <= index);
        after.checked_sub(1).map(|at| &self.ranges[at])
    }

    /// Etiqueta de la página `index` (desde 0). `None` si la página no
    /// existe o no está en ningún rango: entonces se muestra su número.
    ///
    /// ```
    /// # let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/page-labels.pdf");
    /// let document = pdfu_document::Document::open(path)?;
    /// let labels = document.page_labels();
    /// assert_eq!(labels.label(0).as_deref(), Some("i"));
    /// assert_eq!(labels.label(2).as_deref(), Some("Cap. 5"));
    /// # Ok::<(), pdfu_document::DocumentError>(())
    /// ```
    pub fn label(&self, index: usize) -> Option<String> {
        self.range_of(index).map(|range| range.label(index))
    }

    /// Entradas de `/PageLabels` descartadas por inválidas: claves que no
    /// son enteros, fuera de las páginas o repetidas, y valores que no son
    /// diccionarios.
    pub fn invalid_count(&self) -> usize {
        self.invalid
    }
}

/// Etiquetas del catálogo para un documento de `page_count` páginas.
pub(crate) fn read(file: &File, catalog: &Dictionary, page_count: usize) -> PageLabels {
    let mut labels = PageLabels {
        page_count,
        ..PageLabels::default()
    };
    let Some(root) = catalog.get(b"PageLabels") else {
        return labels;
    };
    let (entries, invalid_keys) = tree::numbers(file, root);
    labels.invalid = invalid_keys;
    for (start, value) in entries {
        let start = usize::try_from(start)
            .ok()
            .filter(|&start| start < page_count);
        let dict = file.resolve(&value).ok();
        if let Some((start, dict)) = start.zip(dict.as_deref().and_then(Object::as_dict)) {
            labels.ranges.push(range_from(file, start, dict));
        } else {
            tracing::warn!("page label entry out of range or not a dictionary, skipped");
            labels.invalid += 1;
        }
    }
    // Ordenados, y para una misma página vale el primero en el árbol.
    labels.ranges.sort_by_key(|range| range.start);
    let before = labels.ranges.len();
    labels.ranges.dedup_by_key(|range| range.start);
    labels.invalid += before - labels.ranges.len();
    labels
}

fn range_from(file: &File, start: usize, dict: &Dictionary) -> LabelRange {
    let resolved = |key: &[u8]| dict.get(key).and_then(|value| file.resolve(value).ok());

    let style = resolved(b"S").and_then(|style| {
        let found = style.as_name().map(Name::as_bytes);
        let parsed = found.and_then(NumberingStyle::from_name);
        if parsed.is_none() {
            tracing::warn!("unknown page label style, only the prefix is used");
        }
        parsed
    });
    let prefix = resolved(b"P").map_or_else(String::new, |prefix| {
        if let Object::String(prefix) = &*prefix {
            decode_text_string(prefix.as_bytes())
        } else {
            tracing::warn!("page label prefix is not a string, ignored");
            String::new()
        }
    });
    let first_number = match resolved(b"St").as_deref() {
        None => 1,
        Some(Object::Integer(number)) if *number >= 1 => u64::try_from(*number).unwrap_or(1),
        Some(_) => {
            tracing::warn!("invalid page label start number, using 1");
            1
        }
    };
    LabelRange {
        start,
        style,
        prefix,
        first_number,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use NumberingStyle::{Decimal, LowerLetters, LowerRoman, UpperLetters, UpperRoman};

    #[test]
    fn roman_numerals() {
        let cases = [
            (1, "I"),
            (4, "IV"),
            (9, "IX"),
            (14, "XIV"),
            (40, "XL"),
            (90, "XC"),
            (400, "CD"),
            (1999, "MCMXCIX"),
            (2026, "MMXXVI"),
            (3999, "MMMCMXCIX"),
        ];
        for (number, text) in cases {
            assert_eq!(UpperRoman.format(number), text);
            assert_eq!(LowerRoman.format(number), text.to_ascii_lowercase());
        }
    }

    #[test]
    fn letters_repeat_every_26() {
        assert_eq!(UpperLetters.format(1), "A");
        assert_eq!(UpperLetters.format(26), "Z");
        assert_eq!(UpperLetters.format(27), "AA");
        assert_eq!(LowerLetters.format(28), "bb");
        assert_eq!(LowerLetters.format(53), "aaa");
        assert_eq!(UpperLetters.format(MAX_LETTERS), "Z".repeat(100));
    }

    #[test]
    fn numbers_a_style_cannot_write_are_decimal() {
        assert_eq!(UpperRoman.format(0), "0");
        assert_eq!(LowerRoman.format(MAX_ROMAN + 1), "4000");
        assert_eq!(UpperLetters.format(0), "0");
        assert_eq!(LowerLetters.format(MAX_LETTERS + 1), "2601");
        assert_eq!(Decimal.format(u64::MAX), u64::MAX.to_string());
    }

    #[test]
    fn style_names_round_trip() {
        for style in [Decimal, UpperRoman, LowerRoman, UpperLetters, LowerLetters] {
            assert_eq!(
                NumberingStyle::from_name(style.name().as_bytes()),
                Some(style)
            );
        }
        assert_eq!(NumberingStyle::from_name(b"d"), None);
    }

    fn range(start: usize, style: Option<NumberingStyle>, prefix: &str, first: u64) -> LabelRange {
        LabelRange {
            start,
            style,
            prefix: prefix.to_owned(),
            first_number: first,
        }
    }

    #[test]
    fn range_labels_count_from_their_first_number() {
        let chapter = range(10, Some(Decimal), "Cap. ", 5);
        assert_eq!(chapter.label(10), "Cap. 5");
        assert_eq!(chapter.label(12), "Cap. 7");
        assert_eq!(range(0, None, "Portada", 1).label(3), "Portada");
        // Sin desbordar con un /St enorme.
        let huge = range(0, Some(Decimal), "", u64::MAX);
        assert_eq!(huge.label(5), u64::MAX.to_string());
    }

    #[test]
    fn pages_before_the_first_range_or_past_the_end_have_no_label() {
        let labels = PageLabels {
            ranges: vec![
                range(2, Some(LowerRoman), "", 1),
                range(4, Some(Decimal), "", 1),
            ],
            page_count: 6,
            invalid: 0,
        };
        let shown: Vec<_> = (0..7).map(|index| labels.label(index)).collect();
        let expected = [
            None,
            None,
            Some("i"),
            Some("ii"),
            Some("1"),
            Some("2"),
            None,
        ];
        assert_eq!(shown, expected.map(|label| label.map(str::to_owned)));
    }

    #[test]
    fn empty_labels() {
        let labels = PageLabels::default();
        assert!(labels.is_empty());
        assert_eq!(labels.label(0), None);
        assert_eq!(labels.invalid_count(), 0);
    }
}
