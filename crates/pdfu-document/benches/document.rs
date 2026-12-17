//! Benchmarks del modelo de documento: `cargo bench -p pdfu-document`.
//!
//! Los PDFs se generan en memoria (deterministas): árboles de páginas
//! equilibrados con nodos intermedios de hasta [`FANOUT`] hijos, como los que
//! escriben los productores habituales. Ver `docs/rendimiento.md`.
#![allow(
    clippy::unwrap_used,
    reason = "como en las pruebas: un benchmark con datos inválidos debe abortar"
)]

use std::fmt::Write as _;
use std::hint::black_box;

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use pdfu_document::Document;

const FANOUT: usize = 10;

/// Objetos de un PDF por número (el objeto `n` está en `objects[n - 1]`).
#[derive(Default)]
struct Builder {
    objects: Vec<String>,
}

impl Builder {
    fn reserve(&mut self) -> usize {
        self.objects.push(String::new());
        self.objects.len()
    }

    fn set(&mut self, number: usize, body: String) {
        self.objects[number - 1] = body;
    }

    /// Subárbol con `pages` páginas bajo `parent`; devuelve su número.
    fn subtree(&mut self, parent: usize, pages: usize) -> usize {
        let number = self.reserve();
        let body = if pages == 1 {
            format!("<< /Type /Page /Parent {parent} 0 R /Contents 3 0 R >>")
        } else {
            let kids = self.kids(number, pages);
            format!("<< /Type /Pages /Parent {parent} 0 R /Kids [{kids}] /Count {pages} >>")
        };
        self.set(number, body);
        number
    }

    /// Reparte `pages` entre hasta [`FANOUT`] hijos de `node`.
    fn kids(&mut self, node: usize, pages: usize) -> String {
        let per_kid = pages.div_ceil(FANOUT);
        let mut kids = String::new();
        let mut left = pages;
        while left > 0 {
            let count = per_kid.min(left);
            let kid = self.subtree(node, count);
            write!(kids, "{kid} 0 R ").unwrap();
            left -= count;
        }
        kids
    }

    fn finish(self) -> Vec<u8> {
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut offsets = Vec::with_capacity(self.objects.len());
        for (number, body) in (1..).zip(&self.objects) {
            offsets.push(out.len());
            out.extend_from_slice(format!("{number} 0 obj\n{body}\nendobj\n").as_bytes());
        }
        let size = self.objects.len() + 1;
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
}

/// PDF de `pages` páginas que heredan `MediaBox` y `Resources` de la raíz.
fn pdf_with_pages(pages: usize) -> Vec<u8> {
    let mut builder = Builder::default();
    let catalog = builder.reserve();
    let root = builder.reserve();
    let content = builder.reserve();
    let resources = builder.reserve();
    builder.set(catalog, format!("<< /Type /Catalog /Pages {root} 0 R >>"));
    builder.set(content, "<< /Length 0 >>\nstream\n\nendstream".into());
    builder.set(resources, "<< /Font << >> >>".into());
    let kids = builder.kids(root, pages);
    builder.set(
        root,
        format!(
            "<< /Type /Pages /Kids [{kids}] /Count {pages} \
             /MediaBox [0 0 612 792] /Resources {resources} 0 R >>"
        ),
    );
    builder.finish()
}

fn open(c: &mut Criterion) {
    let mut group = c.benchmark_group("open-document");
    for pages in [1_000, 10_000] {
        let bytes = pdf_with_pages(pages);
        let document = Document::from_bytes(bytes.clone()).unwrap();
        assert_eq!(document.page_count(), pages);
        assert_eq!(document.page(pages - 1).unwrap().size(), (612.0, 792.0));
        assert!(!document.pages_recovered());

        group.throughput(Throughput::Elements(pages as u64));
        group.bench_with_input(BenchmarkId::from_parameter(pages), &bytes, |b, bytes| {
            b.iter(|| Document::from_bytes(black_box(bytes.clone())).unwrap());
        });
    }
    group.finish();
}

criterion_group!(benches, open);
criterion_main!(benches);
