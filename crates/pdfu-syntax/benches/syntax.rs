//! Benchmarks de la capa sintáctica: `cargo bench -p pdfu-syntax`.
//!
//! Los PDFs se generan en memoria al empezar (deterministas), así que no hay
//! archivos grandes en el repositorio. Ver `docs/rendimiento.md`.
#![allow(
    clippy::unwrap_used,
    reason = "como en las pruebas: un benchmark con datos inválidos debe abortar"
)]

use std::fmt::Write as _;
use std::hint::black_box;
use std::time::Duration;

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use miniz_oxide::deflate::compress_to_vec_zlib;
use pdfu_syntax::{DecodeLimits, File, Filter, FilterStep, ObjectId, XrefEntry, decode};

const PAGES: u32 = 1000;
const OBJECTS_PER_STREAM: usize = 100;

/// Constructor mínimo de PDFs para los benchmarks.
struct Builder {
    out: Vec<u8>,
    offsets: Vec<(u32, usize)>,
}

impl Builder {
    fn new() -> Self {
        Self {
            out: b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec(),
            offsets: Vec::new(),
        }
    }

    fn object(&mut self, number: u32, body: &[u8]) {
        self.offsets.push((number, self.out.len()));
        self.out
            .extend_from_slice(format!("{number} 0 obj\n").as_bytes());
        self.out.extend_from_slice(body);
        self.out.extend_from_slice(b"\nendobj\n");
    }

    fn stream(&mut self, number: u32, dict: &str, data: &[u8]) {
        let mut body = format!("<< /Length {} {dict} >>\nstream\n", data.len()).into_bytes();
        body.extend_from_slice(data);
        body.extend_from_slice(b"\nendstream");
        self.object(number, &body);
    }

    /// Tabla xref clásica con todos los objetos escritos y el trailer.
    fn classic_xref(mut self, trailer: &str) -> Vec<u8> {
        self.offsets.sort_unstable();
        let size = self.offsets.last().map_or(1, |&(n, _)| n + 1);
        let xref = self.out.len();
        self.out
            .extend_from_slice(format!("xref\n0 {size}\n0000000000 65535 f \n").as_bytes());
        for (expected, &(number, offset)) in (1..).zip(&self.offsets) {
            assert_eq!(number, expected, "numbers must be consecutive");
            self.out
                .extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        self.out.extend_from_slice(
            format!("trailer\n<< /Size {size} {trailer} >>\nstartxref\n{xref}\n%%EOF\n").as_bytes(),
        );
        self.out
    }

    /// Xref stream (Flate + PNG Up, `/W [1 4 2]`) con las entradas dadas.
    fn xref_stream(
        mut self,
        number: u32,
        compressed: &[(u32, u32, u32)],
        trailer: &str,
    ) -> Vec<u8> {
        let xref = self.out.len();
        let mut rows: Vec<(u32, [u8; 7])> = vec![(0, row(0, 0, 0xFFFF))];
        for &(n, offset) in &self.offsets {
            rows.push((n, row(1, u32::try_from(offset).unwrap(), 0)));
        }
        rows.push((number, row(1, u32::try_from(xref).unwrap(), 0)));
        for &(n, stream, index) in compressed {
            rows.push((n, row(2, stream, u16::try_from(index).unwrap())));
        }
        rows.sort_unstable_by_key(|&(n, _)| n);
        let size = rows.last().map_or(1, |&(n, _)| n + 1);
        assert_eq!(
            usize::try_from(size).unwrap(),
            rows.len(),
            "numbers must be consecutive"
        );

        // Predictor PNG Up: cada fila menos la anterior.
        let mut data = Vec::with_capacity(rows.len() * 8);
        let mut previous = [0u8; 7];
        for (_, current) in &rows {
            data.push(2);
            data.extend(current.iter().zip(previous).map(|(c, p)| c.wrapping_sub(p)));
            previous = *current;
        }
        let data = compress_to_vec_zlib(&data, 6);
        self.stream(
            number,
            &format!(
                "/Type /XRef /Size {size} /W [1 4 2] {trailer} /Filter /FlateDecode \
                 /DecodeParms << /Predictor 12 /Columns 7 >>"
            ),
            &data,
        );
        self.out
            .extend_from_slice(format!("startxref\n{xref}\n%%EOF\n").as_bytes());
        self.out
    }
}

fn row(kind: u8, second: u32, third: u16) -> [u8; 7] {
    let mut row = [kind, 0, 0, 0, 0, 0, 0];
    row[1..5].copy_from_slice(&second.to_be_bytes());
    row[5..].copy_from_slice(&third.to_be_bytes());
    row
}

fn page_content(page: u32) -> Vec<u8> {
    let mut text = String::new();
    for line in 0..40 {
        writeln!(
            text,
            "BT /F1 11 Tf 72 {} Td (Pagina {page}, linea {line}: texto de relleno) Tj ET",
            760 - line * 18
        )
        .unwrap();
    }
    compress_to_vec_zlib(text.as_bytes(), 6)
}

fn page_dict(page: u32) -> String {
    format!(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] \
         /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>",
        page_content_number(page)
    )
}

fn page_number(page: u32) -> u32 {
    4 + 2 * page
}

fn page_content_number(page: u32) -> u32 {
    page_number(page) + 1
}

fn kids() -> String {
    let mut kids = String::new();
    for page in 0..PAGES {
        write!(kids, "{} 0 R ", page_number(page)).unwrap();
    }
    kids
}

const FONT: &[u8] = b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>";

/// PDF 1.4: 1000 páginas con xref clásica y todos los objetos sueltos.
fn classic_pdf() -> Vec<u8> {
    let mut b = Builder::new();
    b.object(1, b"<< /Type /Catalog /Pages 2 0 R >>");
    b.object(
        2,
        format!("<< /Type /Pages /Count {PAGES} /Kids [{}] >>", kids()).as_bytes(),
    );
    b.object(3, FONT);
    for page in 0..PAGES {
        b.object(page_number(page), page_dict(page).as_bytes());
        b.stream(
            page_content_number(page),
            "/Filter /FlateDecode",
            &page_content(page),
        );
    }
    b.classic_xref("/Root 1 0 R")
}

/// PDF 1.5: las mismas 1000 páginas con los diccionarios en object streams
/// y xref stream.
fn modern_pdf() -> Vec<u8> {
    let mut b = Builder::new();
    let mut loose: Vec<(u32, String)> = vec![
        (1, "<< /Type /Catalog /Pages 2 0 R >>".into()),
        (
            2,
            format!("<< /Type /Pages /Count {PAGES} /Kids [{}] >>", kids()),
        ),
        (3, String::from_utf8_lossy(FONT).into_owned()),
    ];
    for page in 0..PAGES {
        loose.push((page_number(page), page_dict(page)));
        b.stream(
            page_content_number(page),
            "/Filter /FlateDecode",
            &page_content(page),
        );
    }

    let mut next = page_content_number(PAGES - 1) + 1;
    let mut compressed = Vec::new();
    for chunk in loose.chunks(OBJECTS_PER_STREAM) {
        let (mut header, mut body) = (String::new(), String::new());
        for (index, (number, object)) in chunk.iter().enumerate() {
            write!(header, "{number} {} ", body.len()).unwrap();
            body.push_str(object);
            body.push('\n');
            compressed.push((*number, next, u32::try_from(index).unwrap()));
        }
        let data = compress_to_vec_zlib((header.clone() + &body).as_bytes(), 6);
        b.stream(
            next,
            &format!(
                "/Type /ObjStm /N {} /First {} /Filter /FlateDecode",
                chunk.len(),
                header.len()
            ),
            &data,
        );
        next += 1;
    }
    b.xref_stream(next, &compressed, "/Root 1 0 R")
}

/// Xref clásica de 100 000 enteros: mide sobre todo la lectura de la tabla.
fn big_xref_pdf() -> Vec<u8> {
    let mut b = Builder::new();
    b.object(1, b"<< /Type /Catalog /Pages 2 0 R >>");
    b.object(2, b"<< /Type /Pages /Count 0 /Kids [] >>");
    for number in 3..100_000 {
        b.object(number, number.to_string().as_bytes());
    }
    b.classic_xref("/Root 1 0 R")
}

/// Todos los objetos en uso o comprimidos de la xref.
fn object_ids(file: &File) -> Vec<ObjectId> {
    file.xref()
        .iter()
        .filter_map(|(number, entry)| match entry {
            XrefEntry::InUse { generation, .. } => Some(ObjectId::new(number, generation)),
            XrefEntry::Compressed { .. } => Some(ObjectId::new(number, 0)),
            _ => None,
        })
        .collect()
}

fn load_everything(bytes: &[u8]) -> usize {
    let file = File::parse(bytes.to_vec()).unwrap();
    let mut decoded = 0;
    for id in object_ids(&file) {
        let object = file.get(id).unwrap();
        if let Some(stream) = object.as_stream() {
            decoded += file.decode_stream(stream).unwrap().data.len();
        }
    }
    decoded
}

/// Quita `startxref` para forzar la reconstrucción por escaneo.
fn without_startxref(bytes: &[u8]) -> Vec<u8> {
    let at = bytes.windows(9).rposition(|w| w == b"startxref").unwrap();
    bytes[..at].to_vec()
}

fn benches(c: &mut Criterion) {
    let documents = [
        ("classic-1000-pages", classic_pdf()),
        ("modern-1000-pages", modern_pdf()),
        ("xref-100k-objects", big_xref_pdf()),
    ];

    let mut open = c.benchmark_group("open");
    for (name, bytes) in &documents {
        open.throughput(Throughput::Bytes(bytes.len() as u64));
        open.bench_with_input(BenchmarkId::from_parameter(name), bytes, |b, bytes| {
            b.iter(|| File::parse(black_box(bytes.clone())).unwrap());
        });
    }
    open.finish();

    let mut load = c.benchmark_group("load-all-objects");
    load.measurement_time(Duration::from_secs(10));
    for (name, bytes) in &documents[..2] {
        load.throughput(Throughput::Bytes(bytes.len() as u64));
        load.bench_with_input(BenchmarkId::from_parameter(name), bytes, |b, bytes| {
            b.iter(|| load_everything(black_box(bytes)));
        });
    }
    load.finish();

    let mut recover = c.benchmark_group("recover");
    recover.measurement_time(Duration::from_secs(10));
    for (name, bytes) in &documents[..2] {
        let broken = without_startxref(bytes);
        recover.throughput(Throughput::Bytes(broken.len() as u64));
        recover.bench_with_input(BenchmarkId::from_parameter(name), &broken, |b, broken| {
            b.iter(|| {
                let file = File::parse(black_box(broken.clone())).unwrap();
                assert!(file.is_recovered());
            });
        });
    }
    recover.finish();

    let text: Vec<u8> = (0..20_000)
        .flat_map(|i| format!("BT /F1 11 Tf 72 {i} Td (Texto de relleno {i}) Tj ET\n").into_bytes())
        .collect();
    let flate = compress_to_vec_zlib(&text, 6);
    let mut filters = c.benchmark_group("decode");
    filters.throughput(Throughput::Bytes(text.len() as u64));
    filters.bench_function("flate", |b| {
        let steps = [FilterStep::new(Filter::Flate)];
        b.iter(|| decode(black_box(&flate), &steps, DecodeLimits::default()).unwrap());
    });
    filters.finish();
}

criterion_group!(syntax, benches);
criterion_main!(syntax);
