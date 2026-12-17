//! Pruebas de extremo a extremo del binario `pdfu`.

use std::path::PathBuf;
use std::process::{Command, Output};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn pdfu(args: &[&std::ffi::OsStr]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pdfu"))
        .args(args)
        .output()
        .expect("the pdfu binary should run")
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
