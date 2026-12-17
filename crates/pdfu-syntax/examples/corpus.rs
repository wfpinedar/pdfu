//! Recorre un corpus de PDFs y resume cómo los lee `pdfu-syntax`.
//!
//! ```sh
//! cargo run --release -p pdfu-syntax --example corpus -- [--min-open-percent 99] DIR...
//! ```
//!
//! Por cada archivo: `File::parse`, todos los objetos de la xref y todos sus
//! streams decodificados. Un archivo es **fatal** si no se puede abrir (o si
//! algo entra en pánico, lo que nunca debería pasar). Termina con error si el
//! porcentaje de archivos abiertos queda por debajo del mínimo pedido.
//! Normalmente se usa a través de `scripts/corpus.sh run`.
#![allow(
    clippy::print_stdout,
    reason = "herramienta de línea de comandos para desarrolladores"
)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use pdfu_syntax::{File, ObjectId, XrefEntry};

/// Resultado de un archivo.
#[derive(Debug)]
enum Outcome {
    /// Se abrió. `errors` cuenta objetos o streams ilegibles por clase.
    Opened {
        recovered: bool,
        encrypted: bool,
        objects: usize,
        errors: BTreeMap<String, usize>,
    },
    /// `File::parse` falló.
    Fatal(String),
    /// Pánico: un bug de `pdfu-syntax`.
    Panic(String),
}

#[derive(Debug)]
struct Report {
    path: PathBuf,
    outcome: Outcome,
    elapsed: Duration,
}

fn main() -> ExitCode {
    let (min_percent, dirs) = match parse_args() {
        Ok(args) => args,
        Err(message) => {
            eprintln!("{message}\nuso: corpus [--min-open-percent N] DIR...");
            return ExitCode::from(2);
        }
    };

    let mut files = Vec::new();
    for dir in &dirs {
        collect_pdfs(dir, &mut files);
    }
    files.sort();
    if files.is_empty() {
        eprintln!("no hay PDFs en {dirs:?}");
        return ExitCode::from(2);
    }

    // Los pánicos se capturan y se informan; no hace falta verlos dos veces.
    std::panic::set_hook(Box::new(|_| {}));
    let reports = check_all(&files);
    let open_percent = summarize(&reports, &dirs);

    if open_percent + f64::EPSILON >= min_percent {
        println!("\nOK: {open_percent:.2} % abiertos (mínimo {min_percent} %)");
        ExitCode::SUCCESS
    } else {
        println!("\nFALLO: {open_percent:.2} % abiertos (mínimo {min_percent} %)");
        ExitCode::FAILURE
    }
}

fn parse_args() -> Result<(f64, Vec<PathBuf>), String> {
    let mut min_percent = 0.0;
    let mut dirs = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--min-open-percent" {
            let value = args.next().ok_or("falta el valor de --min-open-percent")?;
            min_percent = value
                .parse()
                .map_err(|_| format!("porcentaje inválido: {value}"))?;
        } else {
            dirs.push(PathBuf::from(arg));
        }
    }
    if dirs.is_empty() {
        return Err("indica al menos un directorio".into());
    }
    Ok((min_percent, dirs))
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

/// Procesa los archivos en paralelo, uno por hilo disponible.
fn check_all(files: &[PathBuf]) -> Vec<Report> {
    let next = AtomicUsize::new(0);
    let reports = Mutex::new(Vec::with_capacity(files.len()));
    let threads = std::thread::available_parallelism().map_or(4, usize::from);

    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while let Some(path) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let report = check_file(path);
                    reports
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .push(report);
                }
            });
        }
    });

    let mut reports = reports
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    reports.sort_by(|a, b| a.path.cmp(&b.path));
    reports
}

fn check_file(path: &Path) -> Report {
    let start = Instant::now();
    let outcome = match std::fs::read(path) {
        Err(error) => Outcome::Fatal(format!("cannot read: {error}")),
        Ok(bytes) => std::panic::catch_unwind(|| read_everything(bytes))
            .unwrap_or_else(|panic| Outcome::Panic(panic_message(&panic))),
    };
    Report {
        path: path.to_owned(),
        outcome,
        elapsed: start.elapsed(),
    }
}

fn read_everything(bytes: Vec<u8>) -> Outcome {
    let file = match File::parse(bytes) {
        Ok(file) => file,
        Err(error) => return Outcome::Fatal(error.kind().to_string()),
    };

    let ids: Vec<ObjectId> = file
        .xref()
        .iter()
        .filter_map(|(number, entry)| match entry {
            XrefEntry::InUse { generation, .. } => Some(ObjectId::new(number, generation)),
            XrefEntry::Compressed { .. } => Some(ObjectId::new(number, 0)),
            _ => None,
        })
        .collect();

    let mut errors: BTreeMap<String, usize> = BTreeMap::new();
    for &id in &ids {
        let result = file.get(id).and_then(|object| match object.as_stream() {
            Some(stream) => file.decode_stream(stream).map(drop),
            None => Ok(()),
        });
        if let Err(error) = result {
            *errors
                .entry(error_class(&error.kind().to_string()))
                .or_default() += 1;
        }
    }

    Outcome::Opened {
        recovered: file.is_recovered(),
        encrypted: file.trailer().contains_key(b"Encrypt"),
        objects: ids.len(),
        errors,
    }
}

/// Clase de un error: el mensaje con las palabras numéricas sustituidas por
/// `N`, para agrupar "expected object 12 0, found 3 0" con sus variantes
/// (`ASCII85Decode` o `0x29` se conservan).
fn error_class(message: &str) -> String {
    let mut class = String::with_capacity(message.len());
    let mut rest = message;
    while !rest.is_empty() {
        let word_len = rest
            .find(|c: char| !c.is_ascii_alphanumeric())
            .unwrap_or(rest.len());
        let (word, after) = rest.split_at(word_len);
        if !word.is_empty() && word.bytes().all(|b| b.is_ascii_digit()) {
            class.push('N');
        } else {
            class.push_str(word);
        }
        let mut chars = after.chars();
        if let Some(separator) = chars.next() {
            class.push(separator);
        }
        rest = chars.as_str();
    }
    class
}

fn panic_message(panic: &Box<dyn std::any::Any + Send>) -> String {
    panic
        .downcast_ref::<&str>()
        .map(ToString::to_string)
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "panic".into())
}

/// Imprime el resumen y devuelve el porcentaje de archivos abiertos.
#[expect(
    clippy::cast_precision_loss,
    reason = "contadores pequeños convertidos a porcentaje"
)]
fn summarize(reports: &[Report], dirs: &[PathBuf]) -> f64 {
    let name = |path: &Path| {
        let relative = dirs
            .iter()
            .find_map(|dir| path.strip_prefix(dir).ok())
            .unwrap_or(path);
        relative.display().to_string()
    };
    let total = reports.len();
    let mut opened = 0;
    let mut clean = 0;
    let mut recovered = 0;
    let mut encrypted = 0;
    let mut objects = 0;
    let mut with_errors: Vec<(&Report, usize)> = Vec::new();
    // Clase -> (archivos, objetos, un archivo de ejemplo).
    let mut error_kinds: BTreeMap<&str, (usize, usize, &Path)> = BTreeMap::new();
    let mut fatal: Vec<(&Report, &str)> = Vec::new();
    let mut panics: Vec<(&Report, &str)> = Vec::new();

    for report in reports {
        match &report.outcome {
            Outcome::Opened {
                recovered: was_recovered,
                encrypted: is_encrypted,
                objects: count,
                errors,
            } => {
                opened += 1;
                objects += count;
                recovered += usize::from(*was_recovered);
                encrypted += usize::from(*is_encrypted);
                let failed: usize = errors.values().sum();
                if failed == 0 {
                    clean += 1;
                } else if !is_encrypted {
                    with_errors.push((report, failed));
                    for (kind, count) in errors {
                        let entry = error_kinds.entry(kind).or_insert((0, 0, &report.path));
                        entry.0 += 1;
                        entry.1 += count;
                    }
                }
            }
            Outcome::Fatal(error) => fatal.push((report, error)),
            Outcome::Panic(message) => panics.push((report, message)),
        }
    }

    let percent = |n: usize| 100.0 * n as f64 / total as f64;
    println!("Archivos:                    {total}");
    println!(
        "Abiertos:                    {opened} ({:.2} %)",
        percent(opened)
    );
    println!(
        "  sin ningún error:          {clean} ({:.2} %)",
        percent(clean)
    );
    println!("  con la xref reconstruida:  {recovered}");
    println!("  cifrados (descifrado: M2): {encrypted}");
    println!("  con objetos ilegibles:     {}", with_errors.len());
    println!("Fatales:                     {}", fatal.len());
    println!("Pánicos (bugs):              {}", panics.len());
    println!("Objetos leídos:              {objects}");

    if !error_kinds.is_empty() {
        println!("\nErrores en objetos de archivos sin cifrar (archivos, objetos):");
        for (kind, (files, count, example)) in &error_kinds {
            println!("  {files:>4} {count:>6}  {kind}");
            println!("              p. ej. {}", name(example));
        }
        with_errors.sort_by_key(|&(_, failed)| std::cmp::Reverse(failed));
        println!("\nArchivos con más objetos ilegibles:");
        for (report, failed) in with_errors.iter().take(10) {
            println!("  {failed:>6}  {}", name(&report.path));
        }
    }
    if !fatal.is_empty() {
        println!("\nFatales:");
        for (report, error) in &fatal {
            println!("  {}: {error}", name(&report.path));
        }
    }
    if !panics.is_empty() {
        println!("\nPÁNICOS:");
        for (report, message) in &panics {
            println!("  {}: {message}", name(&report.path));
        }
    }

    let mut slowest: Vec<&Report> = reports.iter().collect();
    slowest.sort_by_key(|report| std::cmp::Reverse(report.elapsed));
    println!("\nMás lentos:");
    for report in slowest.iter().take(5) {
        println!(
            "  {:>8.1} ms  {}",
            report.elapsed.as_secs_f64() * 1000.0,
            name(&report.path)
        );
    }

    if panics.is_empty() {
        percent(opened)
    } else {
        0.0
    }
}
