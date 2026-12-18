//! Pruebas de regresión visual: cada página de `tests/fixtures/render.pdf` se
//! compara con su imagen de referencia en `tests/references/`.
//!
//! La comparación admite una tolerancia pequeña (el antialiasing puede variar
//! en el último bit según las instrucciones SIMD de la CPU), pero detecta un
//! bloque de 10 × 10 píxeles cambiado. Cuando una prueba falla, la imagen
//! obtenida se guarda junto a la ruta que indica el mensaje, para compararla
//! a ojo.
//!
//! Para regenerar las referencias tras un cambio intencionado (revisando
//! después las imágenes nuevas antes de confirmarlas):
//!
//! ```sh
//! PDFU_UPDATE_REFERENCES=1 cargo test -p pdfu-render --test visual
//! ```

use std::io::Cursor;
use std::path::{Path, PathBuf};

use pdfu_document::Document;
use pdfu_render::{HayroRenderer, PageIndex, PageRenderer, Pixmap, RenderRequest};

/// Diferencia media máxima por canal (0–255) entre la imagen y su referencia.
const MAX_MEAN_DIFFERENCE: f64 = 0.5;
/// Diferencia por canal a partir de la cual un píxel cuenta como distinto.
const OUTLIER_THRESHOLD: u8 = 32;
/// Proporción máxima de píxeles distintos (0,2 %).
const MAX_OUTLIER_RATIO: f64 = 0.002;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn reference(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/references")
        .join(format!("{name}.png"))
}

fn render(page: u32, scale: f32) -> Pixmap {
    let path = fixture("render.pdf");
    let document = Document::open(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    HayroRenderer::new()
        .render(
            &document,
            &RenderRequest {
                page: PageIndex(page),
                scale,
            },
        )
        .unwrap_or_else(|e| panic!("page {}: {e}", page + 1))
}

fn encode_png(pixmap: &Pixmap) -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, pixmap.width(), pixmap.height());
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .unwrap_or_else(|e| panic!("png header: {e}"));
    writer
        .write_image_data(pixmap.data())
        .unwrap_or_else(|e| panic!("png data: {e}"));
    writer.finish().unwrap_or_else(|e| panic!("png end: {e}"));
    out
}

fn decode_png(path: &Path) -> Pixmap {
    let bytes = std::fs::read(path).unwrap_or_else(|e| {
        panic!(
            "{}: {e}. Para crearla: PDFU_UPDATE_REFERENCES=1 cargo test -p pdfu-render --test visual",
            path.display()
        )
    });
    let mut reader = png::Decoder::new(Cursor::new(bytes))
        .read_info()
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let size = reader
        .output_buffer_size()
        .unwrap_or_else(|| panic!("{}: image too large", path.display()));
    let mut data = vec![0; size];
    let info = reader
        .next_frame(&mut data)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    assert_eq!(
        (info.color_type, info.bit_depth),
        (png::ColorType::Rgba, png::BitDepth::Eight),
        "{}: references are RGBA with 8 bits per channel",
        path.display()
    );
    data.truncate(info.buffer_size());
    Pixmap::from_rgba(info.width, info.height, data)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Cuánto se parecen dos imágenes del mismo tamaño.
#[derive(Debug)]
struct Difference {
    /// Diferencia media por canal (0–255).
    mean: f64,
    /// Proporción de píxeles con algún canal que difiere más que
    /// [`OUTLIER_THRESHOLD`].
    outliers: f64,
}

impl Difference {
    fn between(a: &Pixmap, b: &Pixmap) -> Self {
        assert_eq!((a.width(), a.height()), (b.width(), b.height()));
        let mut total = 0_u64;
        let mut outliers = 0_u64;
        for (p, q) in a
            .data()
            .as_chunks::<4>()
            .0
            .iter()
            .zip(b.data().as_chunks::<4>().0)
        {
            let channels = p.iter().zip(q).map(|(x, y)| x.abs_diff(*y));
            let mut worst = 0;
            for d in channels {
                total += u64::from(d);
                worst = worst.max(d);
            }
            outliers += u64::from(worst > OUTLIER_THRESHOLD);
        }
        let pixels = u64::from(a.width()) * u64::from(a.height());
        #[expect(clippy::cast_precision_loss, reason = "imágenes de prueba pequeñas")]
        Self {
            mean: total as f64 / (pixels * 4) as f64,
            outliers: outliers as f64 / pixels as f64,
        }
    }

    fn acceptable(&self) -> bool {
        self.mean <= MAX_MEAN_DIFFERENCE && self.outliers <= MAX_OUTLIER_RATIO
    }
}

/// Compara la página con su referencia, o la reescribe si se pide.
fn check(name: &str, page: u32, scale: f32) {
    let actual = render(page, scale);
    let path = reference(name);
    if std::env::var_os("PDFU_UPDATE_REFERENCES").is_some() {
        std::fs::write(&path, encode_png(&actual))
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        return;
    }
    let expected = decode_png(&path);
    let saved = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}.actual.png"));
    let save_actual = || {
        std::fs::write(&saved, encode_png(&actual))
            .unwrap_or_else(|e| panic!("{}: {e}", saved.display()));
    };
    if (actual.width(), actual.height()) != (expected.width(), expected.height()) {
        save_actual();
        panic!(
            "{name}: {}x{} px, reference {}x{} px (obtained: {})",
            actual.width(),
            actual.height(),
            expected.width(),
            expected.height(),
            saved.display()
        );
    }
    let difference = Difference::between(&actual, &expected);
    if !difference.acceptable() {
        save_actual();
        panic!(
            "{name}: differs from {} ({difference:?}; obtained: {})",
            path.display(),
            saved.display()
        );
    }
}

#[test]
fn shapes_transparency_text_and_inline_image() {
    check("render-1", 0, 1.0);
}

#[test]
fn shapes_at_twice_the_scale() {
    check("render-1@2x", 0, 2.0);
}

#[test]
fn rotated_page_is_drawn_upright() {
    check("render-2-rotate-90", 1, 1.0);
}

#[test]
fn only_the_crop_box_is_drawn() {
    check("render-3-crop-box", 2, 1.0);
}

#[test]
fn user_unit_scales_the_drawing() {
    check("render-4-user-unit", 3, 1.0);
}

#[test]
fn the_comparison_notices_a_small_change() {
    let original = render(0, 1.0);
    assert!(Difference::between(&original, &original).acceptable());

    // Un bloque de 10 × 10 píxeles (0,25 % de la página) pintado de negro.
    let width = original.width();
    let mut data = original.data().to_vec();
    for y in 0..10 {
        for x in 0..10 {
            let at = usize::try_from((y * width + x) * 4).unwrap();
            data[at..at + 4].copy_from_slice(&[0, 0, 0, 255]);
        }
    }
    let changed = Pixmap::from_rgba(width, original.height(), data).unwrap();
    assert!(!Difference::between(&original, &changed).acceptable());
}
