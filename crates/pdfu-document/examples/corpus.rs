//! Recorre un corpus de PDFs y resume cómo los leen `pdfu-syntax` y
//! `pdfu-document`.
//!
//! ```sh
//! cargo run --release -p pdfu-document --example corpus -- \
//!     [--min-open-percent 99] [--passwords test_manifest.json] \
//!     [--password ARCHIVO.pdf=CONTRASEÑA]... DIR...
//! ```
//!
//! Por cada archivo: `File::parse`, todos los objetos de la xref y todos sus
//! streams decodificados; después, el catálogo y el árbol de páginas. Los
//! cifrados se abren con la contraseña vacía o, si se conoce, con la suya:
//! las de `--passwords` (el `test_manifest.json` de pdf.js) y `--password`. Un
//! archivo es **fatal** si `File::parse` falla (o si algo entra en pánico, lo
//! que nunca debería pasar). Termina con error si el porcentaje de archivos
//! abiertos queda por debajo del mínimo pedido. Normalmente se usa a través de
//! `scripts/corpus.sh run`.
#![allow(
    clippy::print_stdout,
    reason = "herramienta de línea de comandos para desarrolladores"
)]

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use pdfu_document::{Document, DocumentInfo, OutlineItem, Target};
use pdfu_syntax::{Encryption, EncryptionStatus, File, ObjectId, XrefEntry};

/// Contraseñas por nombre de archivo.
type Passwords = HashMap<String, String>;

/// Resultado de un archivo.
#[derive(Debug)]
enum Outcome {
    /// Se abrió. `errors` cuenta objetos o streams ilegibles por clase.
    Opened {
        recovered: bool,
        /// Cifrado, y si se usó una contraseña de `--passwords`.
        encryption: Option<(Encryption, bool)>,
        objects: usize,
        errors: BTreeMap<String, usize>,
        /// Resumen del documento, o el error del catálogo.
        document: Result<Box<DocumentSummary>, String>,
    },
    /// `File::parse` falló.
    Fatal(String),
    /// Pánico: un bug de `pdfu-syntax`.
    Panic(String),
}

/// Lo que `pdfu-document` sacó de un archivo.
#[derive(Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "indicadores independientes que solo se cuentan"
)]
struct DocumentSummary {
    pages: usize,
    /// Si las páginas salen de recuperar el árbol.
    tree_recovered: bool,
    /// Tiene diccionario de información con alguna entrada.
    info: bool,
    /// Tiene un paquete XMP legible.
    xmp: bool,
    /// Tiene título (del Info o del XMP).
    title: bool,
    xmp_error: Option<String>,
    /// Fechas del Info que no se pudieron leer: clave y texto.
    invalid_dates: Vec<(String, String)>,
    /// Marcadores, contando todos los niveles.
    outline_items: usize,
    /// Marcadores cuyo destino no lleva a ninguna página.
    broken_targets: usize,
    named_destinations: usize,
    invalid_named_destinations: usize,
    /// Rangos de etiquetas de página.
    label_ranges: usize,
    /// Entradas de `/PageLabels` descartadas.
    invalid_labels: usize,
}

impl DocumentSummary {
    fn new(document: &Document) -> Self {
        let metadata = document.metadata();
        let info = metadata.info();
        Self {
            pages: document.page_count(),
            tree_recovered: document.pages_recovered(),
            info: *info != DocumentInfo::default(),
            xmp: metadata.xmp().is_some(),
            title: metadata.title().is_some(),
            xmp_error: metadata.xmp_error().map(str::to_owned),
            invalid_dates: info.invalid_dates.clone(),
            outline_items: document
                .outline()
                .iter()
                .map(|item| 1 + item.descendant_count())
                .sum(),
            broken_targets: broken_targets(document.outline()),
            named_destinations: document.named_destinations().len(),
            invalid_named_destinations: document.named_destinations().invalid_count(),
            label_ranges: label_ranges(document),
            invalid_labels: document.page_labels().invalid_count(),
        }
    }
}

/// Rangos de etiquetas, tras calcular la etiqueta de cada página (para que
/// el recorrido la ejercite y mida su coste).
fn label_ranges(document: &Document) -> usize {
    let labels = document.page_labels();
    for index in 0..document.page_count() {
        std::hint::black_box(labels.label(index));
    }
    labels.ranges().len()
}

fn broken_targets(items: &[OutlineItem]) -> usize {
    items
        .iter()
        .map(|item| {
            usize::from(item.target == Some(Target::BrokenDestination))
                + broken_targets(&item.children)
        })
        .sum()
}

#[derive(Debug)]
struct Report {
    path: PathBuf,
    outcome: Outcome,
    elapsed: Duration,
}

fn main() -> ExitCode {
    let Args {
        min_percent,
        passwords,
        dirs,
    } = match parse_args() {
        Ok(args) => args,
        Err(message) => {
            eprintln!(
                "{message}\nuso: corpus [--min-open-percent N] [--passwords MANIFEST] \
                 [--password ARCHIVO=CONTRASEÑA]... DIR..."
            );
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
    let reports = check_all(&files, &passwords);
    let open_percent = summarize(&reports, &dirs);

    if open_percent + f64::EPSILON >= min_percent {
        println!("\nOK: {open_percent:.2} % abiertos (mínimo {min_percent} %)");
        ExitCode::SUCCESS
    } else {
        println!("\nFALLO: {open_percent:.2} % abiertos (mínimo {min_percent} %)");
        ExitCode::FAILURE
    }
}

struct Args {
    min_percent: f64,
    passwords: Passwords,
    dirs: Vec<PathBuf>,
}

fn parse_args() -> Result<Args, String> {
    let mut parsed = Args {
        min_percent: 0.0,
        passwords: Passwords::new(),
        dirs: Vec::new(),
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--min-open-percent" {
            let value = args.next().ok_or("falta el valor de --min-open-percent")?;
            parsed.min_percent = value
                .parse()
                .map_err(|_| format!("porcentaje inválido: {value}"))?;
        } else if arg == "--passwords" {
            let path = args.next().ok_or("falta el valor de --passwords")?;
            parsed.passwords.extend(read_passwords(Path::new(&path))?);
        } else if arg == "--password" {
            let value = args.next().ok_or("falta el valor de --password")?;
            let (file, password) = value
                .split_once('=')
                .ok_or_else(|| format!("se esperaba ARCHIVO=CONTRASEÑA: {value}"))?;
            parsed
                .passwords
                .insert(file.to_owned(), password.to_owned());
        } else {
            parsed.dirs.push(PathBuf::from(arg));
        }
    }
    if parsed.dirs.is_empty() {
        return Err("indica al menos un directorio".into());
    }
    Ok(parsed)
}

/// Contraseñas del manifiesto de pruebas de pdf.js: un array de objetos con
/// `file` (`pdfs/x.pdf`) y, en los cifrados, `password`.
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

/// Procesa los archivos en paralelo, uno por hilo disponible.
fn check_all(files: &[PathBuf], passwords: &Passwords) -> Vec<Report> {
    let next = AtomicUsize::new(0);
    let reports = Mutex::new(Vec::with_capacity(files.len()));
    let threads = std::thread::available_parallelism().map_or(4, usize::from);

    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while let Some(path) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let password = path
                        .file_name()
                        .and_then(|name| passwords.get(&*name.to_string_lossy()));
                    let report = check_file(path, password.map(String::as_str));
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

fn check_file(path: &Path, password: Option<&str>) -> Report {
    let start = Instant::now();
    let outcome = match std::fs::read(path) {
        Err(error) => Outcome::Fatal(format!("cannot read: {error}")),
        Ok(bytes) => std::panic::catch_unwind(|| read_everything(bytes, password))
            .unwrap_or_else(|panic| Outcome::Panic(panic_message(&panic))),
    };
    Report {
        path: path.to_owned(),
        outcome,
        elapsed: start.elapsed(),
    }
}

fn read_everything(bytes: Vec<u8>, password: Option<&str>) -> Outcome {
    let file = match File::parse_with_password(bytes, password.unwrap_or("")) {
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

    let recovered = file.is_recovered();
    let encryption = file
        .encryption()
        .map(|encryption| (encryption.clone(), password.is_some()));
    let document = Document::from_file(file)
        .map(|document| Box::new(DocumentSummary::new(&document)))
        .map_err(|error| error_chain(&error));
    Outcome::Opened {
        recovered,
        encryption,
        objects: ids.len(),
        errors,
        document,
    }
}

fn error_chain(error: &dyn std::error::Error) -> String {
    let mut message = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        message.push_str(": ");
        message.push_str(&cause.to_string());
        source = cause.source();
    }
    message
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

/// Recuento de los informes, listo para imprimir.
#[derive(Default)]
struct Tally<'r> {
    total: usize,
    opened: usize,
    clean: usize,
    recovered: usize,
    encrypted: usize,
    /// Cifrados abiertos con la contraseña vacía y con una conocida.
    decrypted: usize,
    decrypted_with_password: usize,
    /// Cifrados que no se pudieron descifrar, con su estado.
    locked: Vec<(&'r Report, &'r EncryptionStatus)>,
    objects: usize,
    /// Archivos legibles con objetos ilegibles, y cuántos.
    with_errors: Vec<(&'r Report, usize)>,
    /// Clase de error -> (archivos, objetos, un archivo de ejemplo).
    error_kinds: BTreeMap<&'r str, (usize, usize, &'r Path)>,
    fatal: Vec<(&'r Report, &'r str)>,
    panics: Vec<(&'r Report, &'r str)>,
    pages: usize,
    tree_recovered: usize,
    without_catalog: Vec<(&'r Report, &'r str)>,
    /// Documentos sin páginas.
    without_pages: Vec<&'r Report>,
    with_info: usize,
    with_xmp: usize,
    with_title: usize,
    xmp_errors: Vec<(&'r Report, &'r str)>,
    /// Fechas ilegibles: archivo, clave y texto.
    invalid_dates: Vec<(&'r Report, &'r str, &'r str)>,
    with_outline: usize,
    outline_items: usize,
    /// Archivos con marcadores rotos, y cuántos.
    broken_targets: Vec<(&'r Report, usize)>,
    with_named_destinations: usize,
    named_destinations: usize,
    invalid_named_destinations: usize,
    with_page_labels: usize,
    label_ranges: usize,
    /// Archivos con entradas de `/PageLabels` inválidas, y cuántas.
    invalid_labels: Vec<(&'r Report, usize)>,
}

impl<'r> Tally<'r> {
    fn new(reports: &'r [Report]) -> Self {
        let mut tally = Self {
            total: reports.len(),
            ..Self::default()
        };
        for report in reports {
            match &report.outcome {
                Outcome::Opened {
                    recovered,
                    encryption,
                    objects,
                    errors,
                    document,
                } => {
                    tally.opened += 1;
                    tally.objects += objects;
                    tally.recovered += usize::from(*recovered);
                    let locked = match encryption {
                        None => false,
                        Some((encryption, with_password)) => {
                            tally.encrypted += 1;
                            let readable = encryption.is_document_readable();
                            if !readable {
                                tally.locked.push((report, encryption.status()));
                            } else if *with_password {
                                tally.decrypted_with_password += 1;
                            } else {
                                tally.decrypted += 1;
                            }
                            !readable
                        }
                    };
                    tally.add_errors(report, errors, locked);
                    match document {
                        _ if locked => {}
                        Ok(summary) => tally.add_document(report, summary),
                        Err(error) => tally.without_catalog.push((report, error)),
                    }
                }
                Outcome::Fatal(error) => tally.fatal.push((report, error)),
                Outcome::Panic(message) => tally.panics.push((report, message)),
            }
        }
        tally
            .with_errors
            .sort_by_key(|&(_, failed)| std::cmp::Reverse(failed));
        tally
    }

    fn add_document(&mut self, report: &'r Report, summary: &'r DocumentSummary) {
        if summary.pages == 0 {
            self.without_pages.push(report);
        }
        self.pages += summary.pages;
        self.tree_recovered += usize::from(summary.tree_recovered);
        self.with_info += usize::from(summary.info);
        self.with_xmp += usize::from(summary.xmp);
        self.with_title += usize::from(summary.title);
        if let Some(error) = &summary.xmp_error {
            self.xmp_errors.push((report, error));
        }
        for (key, text) in &summary.invalid_dates {
            self.invalid_dates.push((report, key, text));
        }
        self.with_outline += usize::from(summary.outline_items > 0);
        self.outline_items += summary.outline_items;
        if summary.broken_targets > 0 {
            self.broken_targets.push((report, summary.broken_targets));
        }
        self.with_named_destinations += usize::from(summary.named_destinations > 0);
        self.named_destinations += summary.named_destinations;
        self.invalid_named_destinations += summary.invalid_named_destinations;
        self.with_page_labels += usize::from(summary.label_ranges > 0);
        self.label_ranges += summary.label_ranges;
        if summary.invalid_labels > 0 {
            self.invalid_labels.push((report, summary.invalid_labels));
        }
    }

    /// Los errores de los archivos cifrados que no se pudieron descifrar no
    /// cuentan: sus streams no se pueden leer.
    fn add_errors(
        &mut self,
        report: &'r Report,
        errors: &'r BTreeMap<String, usize>,
        locked: bool,
    ) {
        let failed: usize = errors.values().sum();
        if failed == 0 {
            self.clean += 1;
        } else if !locked {
            self.with_errors.push((report, failed));
            for (kind, count) in errors {
                let entry = self.error_kinds.entry(kind).or_insert((0, 0, &report.path));
                entry.0 += 1;
                entry.1 += count;
            }
        }
    }

    /// Porcentaje de archivos abiertos; 0 si hubo algún pánico.
    #[expect(
        clippy::cast_precision_loss,
        reason = "contadores pequeños convertidos a porcentaje"
    )]
    fn percent(&self, n: usize) -> f64 {
        100.0 * n as f64 / self.total as f64
    }

    fn open_percent(&self) -> f64 {
        if self.panics.is_empty() {
            self.percent(self.opened)
        } else {
            0.0
        }
    }
}

/// Imprime el resumen y devuelve el porcentaje de archivos abiertos.
fn summarize(reports: &[Report], dirs: &[PathBuf]) -> f64 {
    let name = |path: &Path| {
        let relative = dirs
            .iter()
            .find_map(|dir| path.strip_prefix(dir).ok())
            .unwrap_or(path);
        relative.display().to_string()
    };
    let tally = Tally::new(reports);
    print_totals(&tally);
    print_details(&tally, &name);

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
    tally.open_percent()
}

fn print_totals(t: &Tally<'_>) {
    println!("Archivos:                    {}", t.total);
    println!(
        "Abiertos:                    {} ({:.2} %)",
        t.opened,
        t.percent(t.opened)
    );
    println!(
        "  sin ningún error:          {} ({:.2} %)",
        t.clean,
        t.percent(t.clean)
    );
    println!("  con la xref reconstruida:  {}", t.recovered);
    println!("  cifrados:                  {}", t.encrypted);
    println!("  · contraseña vacía:        {}", t.decrypted);
    println!("  · contraseña conocida:     {}", t.decrypted_with_password);
    println!("  · sin descifrar:           {}", t.locked.len());
    println!("  con objetos ilegibles:     {}", t.with_errors.len());
    println!("Fatales:                     {}", t.fatal.len());
    println!("Pánicos (bugs):              {}", t.panics.len());
    println!("Objetos leídos:              {}", t.objects);

    println!("\nDocumentos (pdfu-document)");
    println!(
        "  con páginas:               {}",
        t.opened - t.locked.len() - t.without_catalog.len() - t.without_pages.len()
    );
    println!("  · con el árbol recuperado: {}", t.tree_recovered);
    println!("  sin páginas:               {}", t.without_pages.len());
    println!("  sin catálogo válido:       {}", t.without_catalog.len());
    println!("Páginas:                     {}", t.pages);

    println!("\nMetadatos");
    println!("  con diccionario de info:   {}", t.with_info);
    println!("  con XMP legible:           {}", t.with_xmp);
    println!("  con XMP ilegible:          {}", t.xmp_errors.len());
    println!("  con título:                {}", t.with_title);
    println!("  fechas ilegibles:          {}", t.invalid_dates.len());

    println!("\nNavegación");
    println!(
        "  con marcadores:            {} ({} marcadores)",
        t.with_outline, t.outline_items
    );
    println!(
        "  marcadores rotos:          {} (en {} archivos)",
        t.broken_targets
            .iter()
            .map(|(_, count)| count)
            .sum::<usize>(),
        t.broken_targets.len()
    );
    println!(
        "  con destinos con nombre:   {} ({} destinos)",
        t.with_named_destinations, t.named_destinations
    );
    println!(
        "  destinos con nombre rotos: {}",
        t.invalid_named_destinations
    );
    println!(
        "  con etiquetas de página:   {} ({} rangos)",
        t.with_page_labels, t.label_ranges
    );
    println!(
        "  etiquetas inválidas:       {} (en {} archivos)",
        t.invalid_labels
            .iter()
            .map(|(_, count)| count)
            .sum::<usize>(),
        t.invalid_labels.len()
    );
}

fn print_details(t: &Tally<'_>, name: &dyn Fn(&Path) -> String) {
    if !t.error_kinds.is_empty() {
        println!("\nErrores en objetos de archivos legibles (archivos, objetos):");
        for (kind, (files, count, example)) in &t.error_kinds {
            println!("  {files:>4} {count:>6}  {kind}");
            println!("              p. ej. {}", name(example));
        }
        println!("\nArchivos con más objetos ilegibles:");
        for (report, failed) in t.with_errors.iter().take(10) {
            println!("  {failed:>6}  {}", name(&report.path));
        }
    }
    let lists: [(&str, &[(&Report, &str)]); 4] = [
        ("Sin catálogo válido", &t.without_catalog),
        ("XMP ilegible", &t.xmp_errors),
        ("Fatales", &t.fatal),
        ("PÁNICOS", &t.panics),
    ];
    for (title, list) in lists {
        if !list.is_empty() {
            println!("\n{title}:");
            for (report, error) in list {
                println!("  {}: {error}", name(&report.path));
            }
        }
    }
    if !t.locked.is_empty() {
        println!("\nCifrados sin descifrar:");
        for (report, status) in &t.locked {
            println!("  {}: {status}", name(&report.path));
        }
    }
    if !t.invalid_dates.is_empty() {
        println!("\nFechas ilegibles (hasta 20):");
        for (report, key, text) in t.invalid_dates.iter().take(20) {
            println!("  {}: /{key} ({text:?})", name(&report.path));
        }
    }
    if !t.broken_targets.is_empty() {
        println!("\nMarcadores rotos:");
        for (report, count) in &t.broken_targets {
            println!("  {count:>6}  {}", name(&report.path));
        }
    }
    if !t.invalid_labels.is_empty() {
        println!("\nEntradas de etiquetas de página inválidas:");
        for (report, count) in &t.invalid_labels {
            println!("  {count:>6}  {}", name(&report.path));
        }
    }
    if !t.without_pages.is_empty() {
        println!("\nSin páginas:");
        for report in &t.without_pages {
            println!("  {}", name(&report.path));
        }
    }
}
