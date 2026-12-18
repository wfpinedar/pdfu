//! Renderiza todas las páginas de una colección de PDFs y resume qué tal fue:
//! páginas dibujadas, errores del motor (agrupados), pánicos capturados y
//! tiempos. Con `--out DIR` guarda además cada página en PNG, para
//! compararla con otro renderizador.
//!
//! Termina con error si alguna página no mide lo que dice `pdfu-document` o
//! si el porcentaje de páginas dibujadas queda por debajo de
//! `--min-render-percent`. Normalmente se usa a través de
//! `scripts/corpus.sh render`.
//!
//! ```sh
//! cargo run --release -p pdfu-render --example render_corpus -- \
//!     [--scale 0.5] [--pages N] [--out DIR] [--min-render-percent P] \
//!     [--passwords manifiesto.json] [--password ARCHIVO=CONTRASEÑA] DIR...
//! ```
#![allow(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "herramienta de línea de comandos para desarrolladores"
)]

use std::collections::BTreeMap;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use pdfu_document::Document;
use pdfu_render::{HayroRenderer, PageIndex, PageRenderer, Pixmap, RenderError, RenderRequest};

type Passwords = std::collections::HashMap<String, String>;

struct Args {
    scale: f32,
    max_pages: usize,
    min_percent: f64,
    out: Option<PathBuf>,
    passwords: Passwords,
    dirs: Vec<PathBuf>,
}

/// Resultado de un archivo.
struct Report {
    path: PathBuf,
    /// `None` si `pdfu-document` no lo abre (no es asunto del renderizador).
    pages: Option<usize>,
    rendered: usize,
    /// Páginas cuyo pixmap no mide lo que dice `pdfu-document` (más de un
    /// píxel de diferencia): el motor y el modelo ven páginas distintas.
    size_mismatches: Vec<usize>,
    errors: Vec<(usize, RenderError)>,
    elapsed: Duration,
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(args) => args,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    let mut files = Vec::new();
    for dir in &args.dirs {
        collect_pdfs(dir, &mut files);
    }
    files.sort();
    if let Some(out) = &args.out
        && let Err(error) = std::fs::create_dir_all(out)
    {
        eprintln!("{}: {error}", out.display());
        return ExitCode::from(2);
    }

    // Los pánicos de hayro los captura el adaptador; no hace falta verlos.
    std::panic::set_hook(Box::new(|_| {}));
    let start = Instant::now();
    let reports = render_all(&files, &args);
    let totals = summarize(&reports, &args, start.elapsed());

    let percent = 100.0 * ratio(totals.rendered, totals.pages);
    let mut ok = true;
    if totals.size_mismatches > 0 {
        println!(
            "\nFALLO: {} páginas no miden lo que dice pdfu-document",
            totals.size_mismatches
        );
        ok = false;
    }
    if percent < args.min_percent {
        println!(
            "\nFALLO: {percent:.2} % de páginas dibujadas, por debajo del mínimo ({} %)",
            args.min_percent
        );
        ok = false;
    }
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Recuentos que deciden si la pasada es aceptable.
struct Totals {
    pages: usize,
    rendered: usize,
    size_mismatches: usize,
}

fn parse_args() -> Result<Args, String> {
    let mut parsed = Args {
        scale: 0.5,
        max_pages: usize::MAX,
        min_percent: 0.0,
        out: None,
        passwords: Passwords::new(),
        dirs: Vec::new(),
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("falta el valor de {arg}"));
        match arg.as_str() {
            "--scale" => {
                let text = value()?;
                parsed.scale = text
                    .parse()
                    .map_err(|_| format!("escala inválida: {text}"))?;
            }
            "--pages" => {
                let text = value()?;
                parsed.max_pages = text
                    .parse()
                    .map_err(|_| format!("número inválido: {text}"))?;
            }
            "--min-render-percent" => {
                let text = value()?;
                parsed.min_percent = text
                    .parse()
                    .map_err(|_| format!("porcentaje inválido: {text}"))?;
            }
            "--out" => parsed.out = Some(PathBuf::from(value()?)),
            "--passwords" => {
                let path = value()?;
                parsed.passwords.extend(read_passwords(Path::new(&path))?);
            }
            "--password" => {
                let text = value()?;
                let (file, password) = text
                    .split_once('=')
                    .ok_or_else(|| format!("se esperaba ARCHIVO=CONTRASEÑA: {text}"))?;
                parsed
                    .passwords
                    .insert(file.to_owned(), password.to_owned());
            }
            _ => parsed.dirs.push(PathBuf::from(arg)),
        }
    }
    if parsed.dirs.is_empty() {
        return Err("indica al menos un directorio".into());
    }
    Ok(parsed)
}

/// Contraseñas del manifiesto de pruebas de pdf.js (`file` y `password`).
fn read_passwords(path: &Path) -> Result<Passwords, String> {
    let text =
        std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let manifest: serde_json::Value =
        serde_json::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))?;
    let entries = manifest
        .as_array()
        .ok_or_else(|| format!("{}: se esperaba un array", path.display()))?;
    Ok(entries
        .iter()
        .filter_map(|entry| {
            let file = Path::new(entry.get("file")?.as_str()?).file_name()?;
            let password = entry.get("password")?.as_str()?;
            Some((file.to_string_lossy().into_owned(), password.to_owned()))
        })
        .collect())
}

fn collect_pdfs(dir: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.file_name().is_some_and(|name| name == ".git") {
            continue;
        }
        if path.is_dir() {
            collect_pdfs(&path, files);
        } else if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
        {
            files.push(path);
        }
    }
}

/// Un archivo por hilo disponible.
fn render_all(files: &[PathBuf], args: &Args) -> Vec<Report> {
    let next = AtomicUsize::new(0);
    let reports = Mutex::new(Vec::with_capacity(files.len()));
    let threads = std::thread::available_parallelism().map_or(4, usize::from);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while let Some(path) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let report = render_file(path, args);
                    reports
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push(report);
                }
            });
        }
    });
    let mut reports = reports.into_inner().unwrap_or_else(PoisonError::into_inner);
    reports.sort_by(|a, b| a.path.cmp(&b.path));
    reports
}

fn render_file(path: &Path, args: &Args) -> Report {
    let start = Instant::now();
    let password = path
        .file_name()
        .and_then(|name| args.passwords.get(&*name.to_string_lossy()));
    let document = std::fs::read(path).ok().and_then(|bytes| match password {
        Some(password) => Document::from_bytes_with_password(bytes, password).ok(),
        None => Document::from_bytes(bytes).ok(),
    });
    let mut report = Report {
        path: path.to_owned(),
        pages: document.as_ref().map(Document::page_count),
        rendered: 0,
        size_mismatches: Vec::new(),
        errors: Vec::new(),
        elapsed: Duration::ZERO,
    };
    if let Some(document) = &document {
        let renderer = HayroRenderer::new();
        for index in 0..document.page_count().min(args.max_pages) {
            let request = RenderRequest {
                page: PageIndex(u32::try_from(index).unwrap_or(u32::MAX)),
                scale: args.scale,
            };
            match renderer.render(document, &request) {
                Ok(pixmap) => {
                    report.rendered += 1;
                    if let Some(page) = document.page(index)
                        && !same_size(page.size(), args.scale, &pixmap)
                    {
                        report.size_mismatches.push(index);
                    }
                    if let Some(out) = &args.out {
                        save(&pixmap, &out.join(png_name(path, index)));
                    }
                }
                Err(error) => report.errors.push((index, error)),
            }
        }
    }
    report.elapsed = start.elapsed();
    report
}

/// El pixmap mide lo que la página de `pdfu-document` a esa escala, con un
/// píxel de margen por el redondeo.
fn same_size((width, height): (f64, f64), scale: f32, pixmap: &Pixmap) -> bool {
    let close =
        |points: f64, pixels: u32| (points * f64::from(scale) - f64::from(pixels)).abs() <= 1.0;
    close(width, pixmap.width()) && close(height, pixmap.height())
}

/// `archivo-N.png`, con N desde 1, como `pdftoppm`.
fn png_name(path: &Path, index: usize) -> String {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    format!("{stem}-{}.png", index + 1)
}

fn save(pixmap: &Pixmap, path: &Path) {
    let Ok(file) = std::fs::File::create(path) else {
        eprintln!("cannot create {}", path.display());
        return;
    };
    let mut encoder = png::Encoder::new(BufWriter::new(file), pixmap.width(), pixmap.height());
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let written = encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(pixmap.data()));
    if let Err(error) = written {
        eprintln!("{}: {error}", path.display());
    }
}

/// Clase de un error, sin números: agrupa los que solo cambian de página.
fn error_class(error: &RenderError) -> String {
    let text = error.to_string();
    let class: String = text
        .chars()
        .map(|c| if c.is_ascii_digit() { '#' } else { c })
        .collect();
    class.chars().take(90).collect()
}

fn summarize(reports: &[Report], args: &Args, elapsed: Duration) -> Totals {
    let opened: Vec<&Report> = reports.iter().filter(|r| r.pages.is_some()).collect();
    let pages: usize = opened
        .iter()
        .map(|r| r.pages.unwrap_or(0).min(args.max_pages))
        .sum();
    let rendered: usize = opened.iter().map(|r| r.rendered).sum();
    let failed: Vec<&&Report> = opened.iter().filter(|r| !r.errors.is_empty()).collect();

    println!("Archivos:                {}", reports.len());
    println!("Abiertos (pdfu):         {}", opened.len());
    println!(
        "Escala:                  {} ({} ppp)",
        args.scale,
        args.scale * 72.0
    );
    println!("Páginas pedidas:         {pages}");
    println!(
        "Páginas dibujadas:       {rendered} ({:.2} %)",
        100.0 * ratio(rendered, pages)
    );
    println!(
        "Archivos con errores:    {} ({} páginas)",
        failed.len(),
        pages - rendered
    );
    let mismatched: Vec<&&Report> = opened
        .iter()
        .filter(|r| !r.size_mismatches.is_empty())
        .collect();
    let size_mismatches = mismatched
        .iter()
        .map(|r| r.size_mismatches.len())
        .sum::<usize>();
    println!(
        "Tamaño distinto del de pdfu-document: {size_mismatches} páginas en {} archivos",
        mismatched.len()
    );
    for report in mismatched.iter().take(10) {
        let pages: Vec<String> = report
            .size_mismatches
            .iter()
            .take(5)
            .map(|index| (index + 1).to_string())
            .collect();
        println!("  págs. {}  {}", pages.join(", "), short(&report.path));
    }
    println!("Tiempo total:            {:.1} s", elapsed.as_secs_f64());

    let mut classes: BTreeMap<String, (usize, usize, &Path)> = BTreeMap::new();
    for report in &failed {
        let mut seen = Vec::new();
        for (_, error) in &report.errors {
            let class = error_class(error);
            let entry = classes.entry(class.clone()).or_insert((0, 0, &report.path));
            entry.1 += 1;
            if !seen.contains(&class) {
                entry.0 += 1;
                seen.push(class);
            }
        }
    }
    if !classes.is_empty() {
        println!("\nErrores (archivos, páginas):");
        let mut classes: Vec<_> = classes.into_iter().collect();
        classes.sort_by_key(|class| std::cmp::Reverse(class.1.1));
        for (class, (files, pages, example)) in classes {
            println!("  {files:>4} {pages:>5}  {class}");
            println!("              p. ej. {}", short(example));
        }
    }

    if !failed.is_empty() {
        println!("\nArchivos con errores (páginas fallidas / páginas):");
        for report in &failed {
            println!(
                "  {:>4} / {:<4}  {}",
                report.errors.len(),
                report.pages.unwrap_or(0),
                short(&report.path)
            );
        }
    }

    let mut slowest: Vec<&&Report> = opened.iter().collect();
    slowest.sort_by_key(|report| std::cmp::Reverse(report.elapsed));
    println!("\nMás lentos (todas sus páginas):");
    for report in slowest.iter().take(8) {
        println!(
            "  {:>9.1} ms  {:>4} págs.  {}",
            report.elapsed.as_secs_f64() * 1000.0,
            report.pages.unwrap_or(0),
            short(&report.path)
        );
    }
    Totals {
        pages,
        rendered,
        size_mismatches,
    }
}

fn ratio(part: usize, whole: usize) -> f64 {
    #[expect(clippy::cast_precision_loss, reason = "recuentos pequeños")]
    if whole == 0 {
        1.0
    } else {
        part as f64 / whole as f64
    }
}

fn short(path: &Path) -> String {
    let parts: Vec<_> = path.iter().rev().take(2).collect();
    parts
        .iter()
        .rev()
        .map(|part| part.to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}
