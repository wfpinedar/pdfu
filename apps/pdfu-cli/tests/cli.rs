//! Pruebas de extremo a extremo del binario `pdfu`.

use std::path::PathBuf;
use std::process::{Command, Output};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn pdfu(args: &[&std::ffi::OsStr]) -> Output {
    pdfu_with_env(args, None)
}

/// `pdfu` con `PDFU_PASSWORD` (sin heredarla del entorno de las pruebas).
fn pdfu_with_env(args: &[&std::ffi::OsStr], password: Option<&str>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_pdfu"));
    command.args(args).env_remove("PDFU_PASSWORD");
    if let Some(password) = password {
        command.env("PDFU_PASSWORD", password);
    }
    command.output().expect("the pdfu binary should run")
}

#[test]
fn info_prints_version_and_size() {
    let path = fixture("minimal.pdf");
    let size = std::fs::metadata(&path).unwrap().len();

    let output = pdfu(&["info".as_ref(), path.as_os_str()]);

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert_eq!(
        stdout,
        format!(
            "file:      {}\nversion:   1.7\nsize:      {size} bytes\npages:     1\n\
             page size: 612 x 792 (Letter)\nencrypted: no\n",
            path.display()
        )
    );
}

#[test]
fn pages_lists_size_and_rotation_of_each_page() {
    let output = pdfu(&["pages".as_ref(), fixture("page-tree.pdf").as_os_str()]);

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "page  object    rotate  size (pt)\n\
         \x20  1  3 0 R        90°  792 x 612 (Letter)\n\
         \x20  2  6 0 R         0°  575 x 822\n\
         \x20  3  7 0 R       270°  595 x 842 (A4)\n\
         \x20  4  5 0 R       180°  600 x 800\n"
    );
}

#[test]
fn pages_notes_a_damaged_page_tree() {
    let output = pdfu(&["pages".as_ref(), fixture("no-page-tree.pdf").as_os_str()]);

    assert!(output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("note: damaged page tree"),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8(output.stdout).unwrap().lines().count(), 4);
}

#[test]
fn info_fails_cleanly_on_missing_file() {
    let output = pdfu(&["info".as_ref(), "no-such-file.pdf".as_ref()]);

    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.starts_with("error: cannot open no-such-file.pdf"),
        "stderr: {stderr}"
    );
}

#[test]
fn rejects_unknown_subcommand() {
    let output = pdfu(&["explode".as_ref()]);
    assert!(!output.status.success());
}

#[test]
fn objects_dumps_trailer_and_every_object() {
    let output = pdfu(&["objects".as_ref(), fixture("minimal.pdf").as_os_str()]);

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        stdout.starts_with("trailer\n<< /Size 6 /Root 1 0 R >>\n"),
        "stdout: {stdout}"
    );
    assert!(stdout.contains("1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n"));
    assert!(stdout.contains("4 0 obj\n<< /Length 41 >> stream[41 bytes]\nendobj\n"));
    assert_eq!(stdout.matches(" obj\n").count(), 5);
}

#[test]
fn objects_can_show_a_single_object() {
    let output = pdfu(&[
        "objects".as_ref(),
        fixture("incremental.pdf").as_os_str(),
        "--number".as_ref(),
        "6".as_ref(),
    ]);

    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "6 0 obj\n<< /Title (Incremental) >>\nendobj\n\n"
    );
}

#[test]
fn objects_rejects_unknown_object_number() {
    let output = pdfu(&[
        "objects".as_ref(),
        fixture("minimal.pdf").as_os_str(),
        "-n".as_ref(),
        "42".as_ref(),
    ]);

    assert!(!output.status.success());
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("object 42 is not in use")
    );
}

#[test]
fn stream_writes_decoded_data() {
    let path = fixture("filters.pdf");
    let output = pdfu(&["stream".as_ref(), path.as_os_str(), "11".as_ref()]);

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"BT /F1 24 Tf 72 720 Td (Hola, pdfu) Tj ET");
}

#[test]
fn stream_raw_writes_encoded_data() {
    let path = fixture("filters.pdf");
    let output = pdfu(&[
        "stream".as_ref(),
        path.as_os_str(),
        "8".as_ref(),
        "--raw".as_ref(),
    ]);

    assert!(output.status.success());
    assert!(
        output.stdout.starts_with(b"4254202F4631"),
        "{:?}",
        output.stdout
    );
    assert!(output.stdout.ends_with(b">"));
}

#[test]
fn stream_notes_filters_left_undecoded() {
    let path = fixture("filters.pdf");
    let output = pdfu(&["stream".as_ref(), path.as_os_str(), "12".as_ref()]);

    assert!(output.status.success());
    assert_eq!(output.stdout, [0xFF, 0xD8, 0xFF, 0xD9]);
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("DCTDecode"), "stderr: {stderr}");
}

#[test]
fn stream_rejects_non_streams_and_bad_filters() {
    let path = fixture("filters.pdf");

    let output = pdfu(&["stream".as_ref(), path.as_os_str(), "1".as_ref()]);
    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.contains("object 1 0 is not a stream"),
        "stderr: {stderr}"
    );

    let output = pdfu(&["stream".as_ref(), path.as_os_str(), "15".as_ref()]);
    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.contains("unknown filter /Desconocido"),
        "stderr: {stderr}"
    );
}

#[test]
fn stream_reads_objects_through_xref_streams() {
    let path = fixture("xref-stream.pdf");
    let output = pdfu(&["stream".as_ref(), path.as_os_str(), "4".as_ref()]);

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"BT /F1 24 Tf 72 720 Td (Editado) Tj ET");
}

#[test]
fn objects_reads_compressed_objects() {
    let output = pdfu(&["objects".as_ref(), fixture("xref-stream.pdf").as_os_str()]);

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        stdout.contains("7 0 obj\n<< /Title (Xref stream) >>"),
        "stdout: {stdout}"
    );
}

#[test]
fn objects_notes_rebuilt_cross_reference_tables() {
    let output = pdfu(&[
        "objects".as_ref(),
        fixture("broken-incremental.pdf").as_os_str(),
    ]);

    assert!(output.status.success());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("rebuilt by scanning"), "stderr: {stderr}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    // Objeto 4 de la actualización incremental (38 bytes), no el original.
    assert!(stdout.contains("stream[38 bytes]"), "stdout: {stdout}");
}

#[test]
fn info_describes_encryption_and_permissions() {
    let path = fixture("encrypted-rc4-128.pdf");
    let output = pdfu(&[
        "info".as_ref(),
        "--password".as_ref(),
        "usuario".as_ref(),
        path.as_os_str(),
    ]);

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        stdout
            .ends_with("encrypted: yes (RC4 128-bit, R3; user password)\nallowed:   print, copy\n"),
        "stdout: {stdout}"
    );
}

#[test]
fn password_can_come_from_the_environment() {
    let path = fixture("encrypted-aes-256-password.pdf");
    let output = pdfu_with_env(&["info".as_ref(), path.as_os_str()], Some("propietario"));

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        stdout.contains("encrypted: yes (AES-256, R6; owner password)\nallowed:   all"),
        "stdout: {stdout}"
    );
}

#[test]
fn encrypted_documents_ask_for_the_password() {
    let path = fixture("encrypted-aes-256-password.pdf");

    let output = pdfu(&["pages".as_ref(), path.as_os_str()]);
    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.contains("needs a password (use --password)"),
        "stderr: {stderr}"
    );

    let output = pdfu(&[
        "pages".as_ref(),
        path.as_os_str(),
        "--password".as_ref(),
        "otra".as_ref(),
    ]);
    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("incorrect password"), "stderr: {stderr}");

    let output = pdfu(&[
        "info".as_ref(),
        fixture("encrypted-unsupported.pdf").as_os_str(),
    ]);
    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.contains("unsupported encryption: security handler /Adobe.PubSec"),
        "stderr: {stderr}"
    );
}

#[test]
fn locked_files_can_still_be_inspected() {
    let path = fixture("encrypted-rc4-128.pdf");

    let output = pdfu(&[
        "objects".as_ref(),
        path.as_os_str(),
        "-n".as_ref(),
        "1".as_ref(),
    ]);
    assert!(output.status.success());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.contains("note: encrypted file (password required)"),
        "stderr: {stderr}"
    );
    assert!(
        String::from_utf8(output.stdout)
            .unwrap()
            .contains("/Type /Catalog")
    );

    let output = pdfu(&["stream".as_ref(), path.as_os_str(), "4".as_ref()]);
    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.contains("encrypted stream cannot be decrypted"),
        "stderr: {stderr}"
    );

    let output = pdfu(&[
        "stream".as_ref(),
        path.as_os_str(),
        "4".as_ref(),
        "--password".as_ref(),
        "propietario".as_ref(),
    ]);
    assert!(output.status.success());
    assert_eq!(output.stdout, b"BT /F1 24 Tf 72 720 Td (Hola, pdfu) Tj ET");
}

#[test]
fn info_shows_metadata_before_the_technical_details() {
    let path = fixture("metadata.pdf");
    let output = pdfu(&["info".as_ref(), path.as_os_str()]);

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let expected = "title:     Título — ñandú\n\
                    author:    Ana Pérez — Łukasz\n\
                    subject:   Metadatos de prueba ✓\n\
                    keywords:  pdf, rust\n\
                    creator:   Editor de pruebas\n\
                    producer:  pdfu fixtures\n\
                    created:   2026-12-17T10:30:00-05:00\n\
                    modified:  2026-12-18T00:00:00\n\
                    version:   1.7\n";
    assert!(stdout.contains(expected), "stdout: {stdout}");
}

#[test]
fn info_takes_missing_metadata_from_xmp() {
    let output = pdfu(&["info".as_ref(), fixture("xmp-metadata.pdf").as_os_str()]);

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("title:     Solo XMP\n"), "stdout: {stdout}");
    assert!(
        stdout.contains("author:    Ana; Luis\n"),
        "stdout: {stdout}"
    );
    assert!(stdout.contains("conforms:  PDF/A-2b\n"), "stdout: {stdout}");
}

#[test]
fn info_json_reports_metadata_pages_and_encryption() {
    let path = fixture("encrypted-rc4-128.pdf");
    let output = pdfu(&[
        "info".as_ref(),
        "--json".as_ref(),
        "--password".as_ref(),
        "usuario".as_ref(),
        path.as_os_str(),
    ]);

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["version"], "1.4");
    assert_eq!(report["pages"], 1);
    assert_eq!(report["size"], std::fs::metadata(&path).unwrap().len());
    assert_eq!(report["page_size"]["name"], "Letter");
    assert_eq!(report["page_size"]["width"], 612.0);
    assert_eq!(report["metadata"]["title"], "Secreto");
    assert!(report["metadata"]["author"].is_null());
    assert_eq!(report["metadata"]["xmp"], false);
    assert_eq!(report["encryption"]["cipher"], "RC4 128-bit");
    assert_eq!(report["encryption"]["revision"], 3);
    assert_eq!(report["encryption"]["status"], "user password");
    assert_eq!(report["encryption"]["permissions"]["print"], true);
    assert_eq!(report["encryption"]["permissions"]["modify"], false);
}

#[test]
fn info_json_includes_dates_and_custom_entries() {
    let output = pdfu(&[
        "info".as_ref(),
        fixture("metadata.pdf").as_os_str(),
        "--json".as_ref(),
    ]);

    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let metadata = &report["metadata"];
    assert_eq!(metadata["created"], "2026-12-17T10:30:00-05:00");
    assert_eq!(metadata["trapped"], "False");
    assert_eq!(
        metadata["custom"],
        serde_json::json!({ "Proyecto": "pdfu" })
    );
    assert_eq!(metadata["xmp"], true);
    assert!(report["encryption"].is_null());
}

#[test]
fn info_notes_invalid_xmp_and_keeps_going() {
    let output = pdfu(&["info".as_ref(), fixture("broken-xmp.pdf").as_os_str()]);

    assert!(output.status.success());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.starts_with("note: XMP metadata ignored: invalid XMP: "),
        "stderr: {stderr}"
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        stdout.contains("title:     Con XMP roto\n"),
        "stdout: {stdout}"
    );
}

#[test]
fn outline_prints_the_tree_with_targets() {
    let output = pdfu(&["outline".as_ref(), fixture("outline.pdf").as_os_str()]);

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "Capítulo 1 → page 1, fit page\n\
         \x20 Sección 1.1 → page 2, at (72, 700)\n\
         \x20 Sección 1.2 → page 3, fit width at y 500\n\
         Capítulo 2 → page 4, fit (10, 20)-(300, 400)\n\
         \x20 Sitio web → https://example.org/pdfu\n\
         \x20 Otro documento → anexo.pdf, page 1, fit page\n\
         Destino roto → broken destination\n\
         Siguiente página → viewer action NextPage\n"
    );
}

#[test]
fn outline_json_nests_items_and_counts_pages_from_one() {
    let output = pdfu(&[
        "outline".as_ref(),
        "--json".as_ref(),
        fixture("outline.pdf").as_os_str(),
    ]);

    assert!(output.status.success());
    let outline: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let first = &outline[0];
    assert_eq!(first["title"], "Capítulo 1");
    assert_eq!(first["open"], true);
    assert_eq!(first["bold"], true);
    assert_eq!(first["color"], serde_json::json!([1.0, 0.0, 0.0]));
    assert_eq!(first["target"]["page"], 1);
    assert_eq!(first["target"]["view"]["type"], "Fit");
    let section = &first["children"][0];
    assert_eq!(section["target"]["view"]["left"], 72.0);
    assert!(section["target"]["view"]["zoom"].is_null());
    let remote = &outline[1]["children"][1]["target"];
    assert_eq!(remote["type"], "remote");
    assert_eq!(remote["file"], "anexo.pdf");
    assert_eq!(remote["page"], 1);
    assert_eq!(remote["new_window"], true);
    assert_eq!(outline[2]["target"]["type"], "broken");
    assert_eq!(outline[3]["target"]["action"], "NextPage");
}

#[test]
fn outline_notes_documents_without_one() {
    let output = pdfu(&["outline".as_ref(), fixture("minimal.pdf").as_os_str()]);

    assert!(output.status.success());
    assert_eq!(output.stdout, b"");
    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        "note: the document has no outline\n"
    );
}

#[test]
fn info_counts_outline_items_and_named_destinations() {
    let path = fixture("outline.pdf");
    let output = pdfu(&["info".as_ref(), path.as_os_str()]);

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        stdout.contains("page size: 612 x 792 (Letter)\noutline:   8 items\ndests:     4 named\n"),
        "stdout: {stdout}"
    );

    let output = pdfu(&["info".as_ref(), "--json".as_ref(), path.as_os_str()]);
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["named_destinations"], 4);
    assert_eq!(report["outline"][1]["title"], "Capítulo 2");
    assert_eq!(report["outline"][1]["italic"], true);
}

#[test]
fn dests_lists_named_destinations_by_name() {
    let output = pdfu(&["dests".as_ref(), fixture("outline.pdf").as_os_str()]);

    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "page  view                            name\n\
         \x20  4  fit content                     cap2\n\
         \x20  1  -                               inicio\n\
         \x20  2  at (72, 700)                    sec11\n\
         \x20  3  fit width at y 500              viejo\n"
    );
    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        "note: 1 named destination leading nowhere ignored\n"
    );

    let output = pdfu(&[
        "dests".as_ref(),
        "--json".as_ref(),
        fixture("outline.pdf").as_os_str(),
    ]);
    let dests: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(dests[2]["name"], "sec11");
    assert_eq!(dests[2]["page"], 2);
    assert_eq!(dests[2]["view"]["top"], 700.0);
}

#[test]
fn pages_shows_labels_when_the_document_has_them() {
    let output = pdfu(&["pages".as_ref(), fixture("page-labels.pdf").as_os_str()]);

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 37);
    assert_eq!(lines[0], "page  label       object    rotate  size (pt)");
    assert_eq!(
        lines[1],
        "   1  i           10 0 R        0°  595 x 842 (A4)"
    );
    assert_eq!(
        lines[3],
        "   3  Cap. 5      12 0 R        0°  595 x 842 (A4)"
    );
    assert_eq!(
        lines[32],
        "  32  Anexo ñ-bb  41 0 R        0°  595 x 842 (A4)"
    );
    assert_eq!(
        lines[34],
        "  34  MCMXCIX     43 0 R        0°  595 x 842 (A4)"
    );
}

#[test]
fn pages_json_lists_label_object_and_size() {
    let output = pdfu(&[
        "pages".as_ref(),
        "--json".as_ref(),
        fixture("page-labels.pdf").as_os_str(),
    ]);

    assert!(output.status.success());
    let pages: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(pages.as_array().unwrap().len(), 36);
    assert_eq!(
        pages[2],
        serde_json::json!({
            "page": 3,
            "label": "Cap. 5",
            "object": "12 0 R",
            "rotation": 0,
            "width": 595.0,
            "height": 842.0,
            "name": "A4",
        })
    );

    // Sin etiquetas, `label` es null.
    let output = pdfu(&[
        "pages".as_ref(),
        "--json".as_ref(),
        fixture("page-tree.pdf").as_os_str(),
    ]);
    let pages: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(pages[0]["label"].is_null());
    assert_eq!(pages[0]["rotation"], 90);
}

#[test]
fn info_summarizes_page_label_ranges() {
    let output = pdfu(&["info".as_ref(), fixture("page-labels.pdf").as_os_str()]);

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        stdout.contains("\nlabels:    i–ii, Cap. 5–Cap. 6, Anexo ñ-a–Anexo ñ-bb, … (7 ranges)\n"),
        "{stdout}"
    );

    let output = pdfu(&["info".as_ref(), fixture("outline.pdf").as_os_str()]);
    assert!(
        !String::from_utf8(output.stdout)
            .unwrap()
            .contains("labels:")
    );
}

#[test]
fn info_json_lists_page_label_ranges() {
    let output = pdfu(&[
        "info".as_ref(),
        "--json".as_ref(),
        fixture("page-labels.pdf").as_os_str(),
    ]);

    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let ranges = report["page_labels"].as_array().unwrap();
    assert_eq!(ranges.len(), 7);
    assert_eq!(
        ranges[1],
        serde_json::json!({ "page": 3, "style": "D", "prefix": "Cap. ", "first_number": 5 })
    );
    assert!(ranges[3]["style"].is_null(), "«Portada» is only a prefix");
}

/// Ancho y alto de un PNG, leídos de su cabecera IHDR.
fn png_size(path: &std::path::Path) -> (u32, u32) {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    assert!(
        bytes.len() >= 24 && bytes.starts_with(b"\x89PNG\r\n\x1a\n") && &bytes[12..16] == b"IHDR",
        "{} is not a PNG",
        path.display()
    );
    let field =
        |at: usize| u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    (field(16), field(20))
}

/// Ruta de salida nueva (y borrada) para una prueba.
fn output_png(name: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("cli-{name}.png"));
    let _ = std::fs::remove_file(&path);
    path
}

#[test]
fn render_writes_the_page_as_png() {
    let path = fixture("render.pdf");
    let png = output_png("render-page-2");

    // Página 2: 100 × 200 pt (girada) a 144 ppp.
    let output = pdfu(&[
        "render".as_ref(),
        path.as_os_str(),
        "--page".as_ref(),
        "2".as_ref(),
        "--dpi".as_ref(),
        "144".as_ref(),
        "-o".as_ref(),
        png.as_os_str(),
    ]);

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        format!("page 2: 200 x 400 px at 144 dpi -> {}\n", png.display())
    );
    assert_eq!(png_size(&png), (200, 400));
}

#[test]
fn render_defaults_to_the_first_page_at_150_dpi() {
    let path = fixture("minimal.pdf");
    let png = output_png("render-defaults");

    let output = pdfu(&[
        "render".as_ref(),
        path.as_os_str(),
        "-o".as_ref(),
        png.as_os_str(),
    ]);

    assert!(output.status.success());
    assert_eq!(png_size(&png), (1275, 1650));
}

#[test]
fn render_uses_the_password() {
    let path = fixture("encrypted-rc4-128.pdf");
    let png = output_png("render-password");
    let args = [
        "render".as_ref(),
        path.as_os_str(),
        "--dpi".as_ref(),
        "36".as_ref(),
        "-o".as_ref(),
        png.as_os_str(),
    ];

    let output = pdfu_with_env(&args, Some("usuario"));
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(png_size(&png), (306, 396));

    let output = pdfu(&args);
    assert!(!output.status.success());
}

#[test]
fn render_rejects_bad_requests_without_writing() {
    let path = fixture("render.pdf");
    let cases: [(&[&str], &str); 5] = [
        (
            &["--page", "0"],
            "page 0 does not exist (the document has 5 pages)",
        ),
        (
            &["--page", "6"],
            "page 6 does not exist (the document has 5 pages)",
        ),
        (&["--dpi", "0"], "invalid resolution 0 dpi"),
        (&["--dpi=-72"], "invalid resolution -72 dpi"),
        // 200 pt a 100 000 ppp no cabe en una imagen.
        (&["--dpi", "100000"], "invalid pixmap size"),
    ];
    for (index, (extra, message)) in cases.iter().enumerate() {
        let png = output_png(&format!("render-bad-{index}"));
        let mut args: Vec<&std::ffi::OsStr> = vec!["render".as_ref(), path.as_os_str()];
        args.extend(extra.iter().map(std::ffi::OsStr::new));
        args.extend(["-o".as_ref(), png.as_os_str()]);

        let output = pdfu(&args);

        assert!(!output.status.success(), "{extra:?}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.contains(message), "{extra:?}: {stderr}");
        assert!(!png.exists(), "{extra:?}: wrote {}", png.display());
    }
}

#[test]
fn render_reports_pages_the_engine_cannot_draw() {
    let path = fixture("render.pdf");
    let png = output_png("render-empty-box");

    let output = pdfu(&[
        "render".as_ref(),
        path.as_os_str(),
        "-p".as_ref(),
        "5".as_ref(),
        "-o".as_ref(),
        png.as_os_str(),
    ]);

    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.contains("cannot render page 5") && stderr.contains("empty box"),
        "{stderr}"
    );
    assert!(!png.exists());
}
