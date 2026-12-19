//! Huellas de página para la regresión visual del corpus.
//!
//! Una huella resume una página dibujada en 76 bytes: la luminancia media de
//! una rejilla de 8 × 8 celdas y el color medio (RGB) de una de 2 × 2. Basta
//! para notar una página que se queda en blanco, contenido que se mueve o
//! desaparece y colores que cambian, y es estable frente al antialiasing.
//! Como no contiene la imagen, se puede versionar sin redistribuir los PDFs.
//!
//! El archivo de huellas es un TSV: `archivo  página  ancho×alto  huella`,
//! con la huella en hexadecimal y las líneas ordenadas.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use pdfu_render::Pixmap;

/// Celdas por lado de la rejilla de luminancia.
const LUMA_GRID: usize = 8;
/// Celdas por lado de la rejilla de color.
const COLOR_GRID: usize = 2;
/// Bytes de una huella.
const LEN: usize = LUMA_GRID * LUMA_GRID + COLOR_GRID * COLOR_GRID * 3;

/// Diferencia máxima admitida en cualquier byte de la huella (0–255). Entre
/// Windows y Linux la mayor diferencia observada es mucho menor; ver
/// `docs/rendimiento.md`.
pub(crate) const TOLERANCE: u8 = 8;

/// Resumen de una página dibujada.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Fingerprint([u8; LEN]);

impl Fingerprint {
    /// Huella de `pixmap` (opaco: el renderizador pinta sobre blanco).
    pub(crate) fn of(pixmap: &Pixmap) -> Self {
        let mut bytes = [0; LEN];
        let luma = cell_means(pixmap, LUMA_GRID);
        for (byte, [r, g, b]) in bytes.iter_mut().zip(luma) {
            // Rec. 601 en enteros: (77 R + 150 G + 29 B) / 256.
            *byte = u8::try_from((77 * r + 150 * g + 29 * b) >> 8).unwrap_or(u8::MAX);
        }
        let color = cell_means(pixmap, COLOR_GRID);
        for (chunk, rgb) in bytes[LUMA_GRID * LUMA_GRID..]
            .as_chunks_mut::<3>()
            .0
            .iter_mut()
            .zip(color)
        {
            for (byte, channel) in chunk.iter_mut().zip(rgb) {
                *byte = u8::try_from(channel).unwrap_or(u8::MAX);
            }
        }
        Self(bytes)
    }

    /// Mayor diferencia entre dos bytes correspondientes.
    pub(crate) fn distance(&self, other: &Self) -> u8 {
        self.0
            .iter()
            .zip(&other.0)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap_or(0)
    }

    fn to_hex(self) -> String {
        self.0
            .iter()
            .fold(String::with_capacity(LEN * 2), |mut hex, byte| {
                let _ = write!(hex, "{byte:02x}");
                hex
            })
    }

    fn from_hex(hex: &str) -> Option<Self> {
        if hex.len() != LEN * 2 || !hex.is_ascii() {
            return None;
        }
        let mut bytes = [0; LEN];
        for (byte, pair) in bytes.iter_mut().zip(hex.as_bytes().as_chunks::<2>().0) {
            *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
        }
        Some(Self(bytes))
    }
}

/// Color medio de cada celda de una rejilla de `cells × cells`, fila a fila.
/// En páginas de menos de `cells` píxeles, varias celdas comparten píxeles.
fn cell_means(pixmap: &Pixmap, cells: usize) -> Vec<[u64; 3]> {
    let (width, height) = (pixmap.width() as usize, pixmap.height() as usize);
    let data = pixmap.data();
    let mut means = Vec::with_capacity(cells * cells);
    for row in 0..cells {
        let (top, bottom) = span(row, cells, height);
        for column in 0..cells {
            let (left, right) = span(column, cells, width);
            let mut sum = [0_u64; 3];
            for y in top..bottom {
                let line = &data[(y * width + left) * 4..(y * width + right) * 4];
                for pixel in line.as_chunks::<4>().0 {
                    for (total, &channel) in sum.iter_mut().zip(pixel) {
                        *total += u64::from(channel);
                    }
                }
            }
            let count = ((bottom - top) * (right - left)) as u64;
            means.push(sum.map(|total| total / count));
        }
    }
    means
}

/// Píxeles `start..end` de la celda `index` de `cells` en un lado de `len`
/// píxeles (al menos uno).
fn span(index: usize, cells: usize, len: usize) -> (usize, usize) {
    let start = index * len / cells;
    let end = ((index + 1) * len / cells).max(start + 1).min(len);
    (start, end)
}

/// Huellas por archivo (relativo al corpus) y página (desde 1).
pub(crate) type Store = BTreeMap<(String, usize), Entry>;

/// Lo que se guarda de cada página.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Entry {
    /// Ancho y alto del pixmap.
    pub(crate) size: (u32, u32),
    /// Huella.
    pub(crate) fingerprint: Fingerprint,
}

/// Cabecera del archivo; la escala forma parte del formato.
fn header(scale: f32) -> String {
    format!(
        "# Huellas del renderizado del corpus a escala {scale} (scripts/corpus.sh render).\n\
         # Regenerar tras un cambio intencionado: UPDATE_FINGERPRINTS=1 scripts/corpus.sh render\n\
         # archivo\tpágina\tancho×alto\thuella (luminancia 8×8 y color 2×2)\n"
    )
}

/// Escribe las huellas.
pub(crate) fn write(path: &Path, scale: f32, store: &Store) -> std::io::Result<()> {
    let mut text = header(scale);
    for ((file, page), entry) in store {
        let (width, height) = entry.size;
        let _ = writeln!(
            text,
            "{file}\t{page}\t{width}x{height}\t{}",
            entry.fingerprint.to_hex()
        );
    }
    std::fs::write(path, text)
}

/// Lee las huellas, comprobando que se hicieron a la escala `scale`.
pub(crate) fn read(path: &Path, scale: f32) -> Result<Store, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !text.starts_with(&header(scale)) {
        return Err(format!(
            "{}: not made at scale {scale} (or the header changed)",
            path.display()
        ));
    }
    let mut store = Store::new();
    for (number, line) in (1..).zip(text.lines()) {
        if line.starts_with('#') {
            continue;
        }
        let invalid = || format!("{}:{number}: invalid line", path.display());
        let mut fields = line.split('\t');
        let (Some(file), Some(page), Some(size), Some(hex), None) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            return Err(invalid());
        };
        let page = page.parse().map_err(|_| invalid())?;
        let (width, height) = size.split_once('x').ok_or_else(invalid)?;
        let size = (
            width.parse().map_err(|_| invalid())?,
            height.parse().map_err(|_| invalid())?,
        );
        let fingerprint = Fingerprint::from_hex(hex).ok_or_else(invalid)?;
        store.insert((file.to_owned(), page), Entry { size, fingerprint });
    }
    Ok(store)
}

/// Resultado de comparar las huellas de ahora con las guardadas.
#[derive(Debug, Default)]
pub(crate) struct Comparison {
    /// Páginas comparadas.
    pub(crate) matched: usize,
    /// Mayor distancia entre las páginas comparadas del mismo tamaño.
    pub(crate) max_distance: u8,
    /// Páginas que han cambiado de tamaño o más que [`TOLERANCE`], con el
    /// motivo.
    pub(crate) changed: Vec<((String, usize), String)>,
    /// Páginas que antes se dibujaban y ahora no (o cuyo archivo falta).
    pub(crate) lost: Vec<(String, usize)>,
    /// Páginas que se dibujan ahora y no tenían huella.
    pub(crate) new: Vec<(String, usize)>,
}

impl Comparison {
    /// Sin cambios, páginas perdidas ni páginas nuevas.
    pub(crate) fn is_clean(&self) -> bool {
        self.changed.is_empty() && self.lost.is_empty() && self.new.is_empty()
    }
}

/// Compara `actual` con `expected`.
pub(crate) fn compare(expected: &Store, actual: &Store) -> Comparison {
    let mut comparison = Comparison::default();
    for (key, before) in expected {
        let Some(now) = actual.get(key) else {
            comparison.lost.push(key.clone());
            continue;
        };
        comparison.matched += 1;
        if now.size != before.size {
            let reason = format!(
                "size {}x{} -> {}x{}",
                before.size.0, before.size.1, now.size.0, now.size.1
            );
            comparison.changed.push((key.clone(), reason));
            continue;
        }
        let distance = now.fingerprint.distance(&before.fingerprint);
        comparison.max_distance = comparison.max_distance.max(distance);
        if distance > TOLERANCE {
            comparison
                .changed
                .push((key.clone(), format!("distance {distance}")));
        }
    }
    comparison.new = actual
        .keys()
        .filter(|key| !expected.contains_key(*key))
        .cloned()
        .collect();
    comparison
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixmap(width: u32, height: u32, paint: impl Fn(u32, u32) -> [u8; 4]) -> Pixmap {
        let data = (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .flat_map(|(x, y)| paint(x, y))
            .collect();
        Pixmap::from_rgba(width, height, data).unwrap()
    }

    #[test]
    fn blank_pages_are_white_and_identical() {
        let a = Fingerprint::of(&pixmap(100, 130, |_, _| [255; 4]));
        let b = Fingerprint::of(&pixmap(3, 2, |_, _| [255; 4]));
        assert_eq!(a, Fingerprint([255; LEN]));
        assert_eq!(a.distance(&b), 0);
    }

    #[test]
    fn a_missing_block_is_noticed_and_a_pixel_is_not() {
        let page = pixmap(80, 80, |x, y| {
            if x < 40 && y < 40 {
                [0, 0, 0, 255]
            } else {
                [255; 4]
            }
        });
        let blank = pixmap(80, 80, |_, _| [255; 4]);
        let speck = pixmap(80, 80, |x, y| {
            if (x, y) == (70, 70) {
                [0, 0, 0, 255]
            } else {
                [255; 4]
            }
        });
        let page = Fingerprint::of(&page);
        assert_eq!(page.distance(&Fingerprint::of(&blank)), 255);
        assert!(Fingerprint::of(&blank).distance(&Fingerprint::of(&speck)) <= TOLERANCE);
    }

    #[test]
    fn color_changes_with_the_same_luma_are_noticed() {
        // Rojo y verde con luminancias parecidas: la rejilla de color los separa.
        let red = Fingerprint::of(&pixmap(10, 10, |_, _| [200, 60, 60, 255]));
        let green = Fingerprint::of(&pixmap(10, 10, |_, _| [40, 145, 40, 255]));
        assert!(red.0[0].abs_diff(green.0[0]) <= TOLERANCE);
        assert!(red.distance(&green) > TOLERANCE);
    }

    #[test]
    fn hex_round_trips() {
        let print = Fingerprint::of(&pixmap(9, 7, |x, y| {
            [
                u8::try_from(x * 20).unwrap(),
                u8::try_from(y * 30).unwrap(),
                7,
                255,
            ]
        }));
        assert_eq!(Fingerprint::from_hex(&print.to_hex()), Some(print));
        assert_eq!(Fingerprint::from_hex("00"), None);
        assert_eq!(Fingerprint::from_hex(&"zz".repeat(LEN)), None);
    }

    #[test]
    fn stores_round_trip_and_compare() {
        let dir = std::env::temp_dir().join(format!("pdfu-fingerprints-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("prints.tsv");
        let white = Fingerprint([255; LEN]);
        let mut store = Store::new();
        store.insert(
            ("a.pdf".into(), 1),
            Entry {
                size: (10, 20),
                fingerprint: white,
            },
        );
        store.insert(
            ("b/c.pdf".into(), 2),
            Entry {
                size: (5, 5),
                fingerprint: white,
            },
        );
        write(&path, 0.5, &store).unwrap();
        assert_eq!(read(&path, 0.5).unwrap(), store);
        assert!(read(&path, 1.0).is_err(), "another scale");

        let mut now = store.clone();
        now.remove(&("a.pdf".into(), 1));
        now.insert(
            ("b/c.pdf".into(), 2),
            Entry {
                size: (6, 5),
                fingerprint: white,
            },
        );
        now.insert(
            ("d.pdf".into(), 1),
            Entry {
                size: (1, 1),
                fingerprint: white,
            },
        );
        let comparison = compare(&store, &now);
        assert_eq!(comparison.lost, [("a.pdf".to_owned(), 1)]);
        assert_eq!(comparison.changed.len(), 1);
        assert_eq!(comparison.new, [("d.pdf".to_owned(), 1)]);
        assert!(!comparison.is_clean());
        assert!(compare(&store, &store).is_clean());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
