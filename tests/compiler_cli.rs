// SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
// SPDX-License-Identifier: GPL-3.0-or-later

//! Runs the `settei-compile-schemas` binary.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use settei::schema::{COMPILED_FILE_NAME, CompiledSchemas};
use settei::value::Value;

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_settei-compile-schemas"))
        .args(args)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("could not run settei-compile-schemas")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}

const GOOD: &str = r#"<schemalist><schema id="org.good" path="/org/good/">
  <key name="n" type="int"><default>1</default></key></schema></schemalist>"#;

#[test]
fn compiles_the_sample_schemas_with_overrides() {
    let target = tempfile::tempdir().unwrap();
    let output = run(&[
        "--strict",
        "--qml-dir",
        "examples/qmlapp/qml",
        "--targetdir",
        text(target.path()),
        "examples/qmlapp/schemas",
    ]);
    assert!(output.status.success(), "{}", stderr(&output));

    let data = fs::read(target.path().join(COMPILED_FILE_NAME)).unwrap();
    assert!(data.starts_with(b"SETTEI01"));
    let compiled = CompiledSchemas::from_bytes(&data).unwrap();
    let schema = &compiled.schemas["org.example.desktop.interface"];
    assert_eq!(schema.keys["cursor-size"].default, Value::Int32(32));
}

#[test]
fn dry_run_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a.settei.xml"), GOOD).unwrap();
    let output = run(&["--dry-run", text(dir.path())]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(!dir.path().join(COMPILED_FILE_NAME).exists());
}

#[test]
fn strict_fails_where_lenient_skips() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a.settei.xml"), GOOD).unwrap();
    fs::write(dir.path().join("b.settei.xml"), "<schemalist>").unwrap();

    let strict = run(&["--strict", text(dir.path())]);
    assert!(!strict.status.success());
    assert!(stderr(&strict).contains("b.settei.xml"));
    assert!(!dir.path().join(COMPILED_FILE_NAME).exists());

    let lenient = run(&[text(dir.path())]);
    assert!(lenient.status.success(), "{}", stderr(&lenient));
    assert!(stderr(&lenient).contains("warning:"));
    assert!(dir.path().join(COMPILED_FILE_NAME).exists());
}

#[test]
fn qml_errors_fail_the_run() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a.settei.xml"), GOOD).unwrap();
    fs::write(
        dir.path().join("Bad.qml"),
        "Settings {\n  schema: \"org.good\"\n  property string n\n}\n",
    )
    .unwrap();
    let output = run(&["--qml-dir", text(dir.path()), text(dir.path())]);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("Bad.qml:3:3:"),
        "{}",
        stderr(&output)
    );
    assert!(!dir.path().join(COMPILED_FILE_NAME).exists());
}

#[test]
fn leaves_a_foreign_compiled_file_alone() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a.settei.xml"), GOOD).unwrap();
    let target = dir.path().join(COMPILED_FILE_NAME);
    fs::write(&target, b"not-a-settei-file").unwrap();
    let output = run(&[text(dir.path())]);
    assert!(!output.status.success());
    assert!(stderr(&output).contains("refusing to overwrite"));
    assert_eq!(fs::read(&target).unwrap(), b"not-a-settei-file");
}
