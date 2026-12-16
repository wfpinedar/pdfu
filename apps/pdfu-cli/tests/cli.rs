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
    assert!(stdout.contains("version: 1.7"), "stdout: {stdout}");
    assert!(
        stdout.contains(&format!("size:    {size} bytes")),
        "stdout: {stdout}"
    );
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
