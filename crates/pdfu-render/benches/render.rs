//! Benchmarks del renderizado: `cargo bench -p pdfu-render`.
//!
//! - `render-page`: una página ya leída, a 72 y 150 ppp. `simple` es la
//!   primera página del fixture `render.pdf` (formas, texto, una imagen en
//!   línea); `heavy` es una página generada aquí, determinista: 2000 curvas,
//!   200 rectángulos semitransparentes, 60 líneas de texto y una imagen de
//!   256 × 256.
//! - `first-render`: abrir el documento con pdfu, leerlo con hayro y dibujar
//!   la primera página a 150 ppp, como cuando el visor abre un archivo.
//! - `render-tile`: un tile de 256 × 256 de la página pesada a 400 %.
//!
//! Ver `docs/rendimiento.md`.
#![allow(
    clippy::unwrap_used,
    reason = "como en las pruebas: un benchmark con datos inválidos debe abortar"
)]

use std::fmt::Write as _;
use std::hint::black_box;
use std::path::Path;

use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use pdfu_document::Document;
use pdfu_render::{HayroRenderer, PageIndex, PageRenderer, PixelRect, RenderRequest};

/// 150 ppp, la resolución por defecto de `pdfu render`.
const SCALE_150_DPI: f32 = 150.0 / 72.0;

/// Generador congruencial lineal: números «aleatorios» reproducibles.
struct Lcg(u64);

impl Lcg {
    /// Un número en `0..max`.
    fn below(&mut self, max: u32) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        u32::try_from((self.0 >> 33) % u64::from(max)).unwrap()
    }
}

/// Contenido de la página pesada (Carta US).
fn heavy_content() -> String {
    let mut random = Lcg(0x5eed);
    let mut content = String::new();
    // Curvas de colores y grosores distintos.
    for _ in 0..2000 {
        let [x0, y0, x1, y1, x2, y2, x3, y3] = [(); 8].map(|()| random.below(600));
        let [r, g, b] = [(); 3].map(|()| random.below(100));
        let width = random.below(30);
        writeln!(
            content,
            "0.{r:02} 0.{g:02} 0.{b:02} RG {}.{} w {x0} {y0} m {x1} {y1} {x2} {y2} {x3} {y3} c S",
            width / 10,
            width % 10
        )
        .unwrap();
    }
    // Rectángulos semitransparentes.
    content.push_str("q /GS1 gs\n");
    for _ in 0..200 {
        let [left, bottom, width, height] = [(); 4].map(|()| random.below(300));
        let [r, g, b] = [(); 3].map(|()| random.below(100));
        writeln!(
            content,
            "0.{r:02} 0.{g:02} 0.{b:02} rg {left} {bottom} {width} {height} re f"
        )
        .unwrap();
    }
    content.push_str("Q\n");
    // Texto.
    content.push_str("BT /F1 11 Tf 13 TL 0 g 36 770 Td\n");
    for line in 0..60 {
        writeln!(
            content,
            "(Linea {line:02}: El veloz murcielago hindu comia feliz cardillo y kiwi.) '"
        )
        .unwrap();
    }
    content.push_str("ET\n");
    // Imagen.
    content.push_str("q 256 0 0 256 300 400 cm /Im1 Do Q\n");
    content
}

/// PDF de una página con [`heavy_content`].
fn heavy_pdf() -> Vec<u8> {
    let content = heavy_content();
    let image: Vec<u8> = (0..256_u32 * 256)
        .flat_map(|i| {
            let (x, y) = (i % 256, i / 256);
            [x, y, (x ^ y) & 0xff].map(|c| u8::try_from(c & 0xff).unwrap())
        })
        .collect();
    let mut objects: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R \
          /Resources << /Font << /F1 5 0 R >> /ExtGState << /GS1 6 0 R >> \
          /XObject << /Im1 7 0 R >> >> >>"
            .to_vec(),
        format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len() + 1
        )
        .into_bytes(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        b"<< /Type /ExtGState /ca 0.4 >>".to_vec(),
    ];
    let mut stream = format!(
        "<< /Type /XObject /Subtype /Image /Width 256 /Height 256 /ColorSpace /DeviceRGB \
         /BitsPerComponent 8 /Length {} >>\nstream\n",
        image.len()
    )
    .into_bytes();
    stream.extend_from_slice(&image);
    stream.extend_from_slice(b"\nendstream");
    objects.push(stream);

    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (number, body) in (1..).zip(&objects) {
        offsets.push(out.len());
        out.extend_from_slice(format!("{number} 0 obj\n").as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let size = objects.len() + 1;
    let xref = out.len();
    let mut table = format!("xref\n0 {size}\n0000000000 65535 f \n");
    for offset in offsets {
        writeln!(table, "{offset:010} 00000 n ").unwrap();
    }
    write!(
        table,
        "trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"
    )
    .unwrap();
    out.extend_from_slice(table.as_bytes());
    out
}

fn simple_pdf() -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/render.pdf");
    std::fs::read(path).unwrap()
}

fn render_page(c: &mut Criterion) {
    let mut group = c.benchmark_group("render-page");
    for (name, bytes) in [("simple", simple_pdf()), ("heavy", heavy_pdf())] {
        let document = Document::from_bytes(bytes).unwrap();
        let renderer = HayroRenderer::new();
        for (dpi, scale) in [(72, 1.0), (150, SCALE_150_DPI)] {
            let request = RenderRequest::new(PageIndex(0), scale);
            // Comprueba que dibuja y deja el documento leído por hayro.
            renderer.render(&document, &request).unwrap();
            group.bench_function(BenchmarkId::new(name, format!("{dpi}dpi")), |b| {
                b.iter(|| renderer.render(black_box(&document), &request).unwrap());
            });
        }
    }
    group.finish();
}

fn first_render(c: &mut Criterion) {
    let mut group = c.benchmark_group("first-render");
    for (name, bytes) in [("simple", simple_pdf()), ("heavy", heavy_pdf())] {
        let request = RenderRequest::new(PageIndex(0), SCALE_150_DPI);
        group.bench_function(BenchmarkId::from_parameter(name), |b| {
            b.iter(|| {
                let document = Document::from_bytes(black_box(bytes.clone())).unwrap();
                HayroRenderer::new().render(&document, &request).unwrap()
            });
        });
    }
    group.finish();
}

fn render_tile(c: &mut Criterion) {
    let document = Document::from_bytes(heavy_pdf()).unwrap();
    let renderer = HayroRenderer::new();
    // Un tile del centro de la página a 400 % (2448 × 3168 px).
    let tile = PixelRect {
        x: 1096,
        y: 1456,
        width: 256,
        height: 256,
    };
    let request = RenderRequest::new(PageIndex(0), 4.0).with_region(tile);
    renderer.render(&document, &request).unwrap();
    c.bench_function("render-tile/heavy-400%", |b| {
        b.iter(|| renderer.render(black_box(&document), &request).unwrap());
    });
}

criterion_group!(benches, render_page, first_render, render_tile);
criterion_main!(benches);
