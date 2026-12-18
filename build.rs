// SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
// SPDX-License-Identifier: GPL-3.0-or-later

//! Validates `examples/qmlapp/schemas` and `examples/qmlapp/qml`, writes the
//! embedded `settei-schemas.compiled` and, with the `qml` feature, builds the
//! C++ side of the QML module.
//!
//! Environment:
//! - `QMAKE`: the Qt 6 qmake to use (default: `qmake6`, then `qmake`).

// These modules are shared with the library; not all of each is used here.
#[allow(dead_code)]
#[path = "src/settei/qml_lint.rs"]
mod qml_lint;
#[allow(dead_code)]
#[path = "src/settei/schema.rs"]
mod schema;
#[allow(dead_code)]
#[path = "src/settei/value.rs"]
mod value;

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    emit_rerun_directives();
    if let Err(message) = run() {
        // `cargo::error` (two colons) fails the build; the single-colon form
        // would be silently taken as metadata. It is one directive per line.
        for line in message.lines() {
            println!("cargo::error={line}");
        }
    }
}

fn run() -> Result<(), String> {
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").ok_or("OUT_DIR is not set")?);

    let compiled = schema::CompiledSchemas::compile_dir("examples/qmlapp/schemas", true)
        .map_err(|e| format!("invalid schema: {e}"))?;

    qml_lint::validate_qml_dir("examples/qmlapp/qml", &compiled).map_err(|errors| {
        errors
            .iter()
            .map(|e| format!("QML does not match the schemas: {e}"))
            .collect::<Vec<_>>()
            .join("\n")
    })?;

    let data = compiled.to_bytes().map_err(|e| e.to_string())?;
    fs::write(out_dir.join(schema::COMPILED_FILE_NAME), data).map_err(|e| e.to_string())?;

    #[cfg(feature = "qml")]
    build_qml_module();
    Ok(())
}

fn emit_rerun_directives() {
    println!("cargo::rerun-if-changed=build.rs");
    // Directories are listed too, so that added files are noticed.
    for dir in [
        "src/settei",
        "examples/qmlapp/schemas",
        "examples/qmlapp/qml",
    ] {
        emit_tree(Path::new(dir));
    }
}

fn emit_tree(dir: &Path) {
    println!("cargo::rerun-if-changed={}", dir.display());
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            emit_tree(&path);
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let relevant = [
            ".rs",
            ".qml",
            schema::SCHEMA_SUFFIX,
            schema::OVERRIDE_SUFFIX,
        ];
        if relevant.iter().any(|suffix| name.ends_with(suffix)) {
            println!("cargo::rerun-if-changed={}", path.display());
        }
    }
}

#[cfg(feature = "qml")]
fn build_qml_module() {
    use cxx_qt_build::{CxxQtBuilder, PluginType, QmlModule};

    // SAFETY: the closure only adds a compiler flag
    unsafe {
        CxxQtBuilder::new_qml_module(
            QmlModule::new("Liri.Settei")
                .version(1, 0)
                .depend("QtQml")
                .plugin_type(PluginType::Dynamic),
        )
        // Where the headers that the module includes are
        .crate_include_root(Some("src/imports".to_owned()))
        .qt_module("Gui")
        .qt_module("Qml")
        // QtQml needs it on macOS
        .qt_module("Network")
        .file("src/imports/settings.rs")
        .cc_builder(|cc| {
            // GCC 16 flags a pattern in Qt's own headers, which we can't fix
            cc.flag_if_supported("-Wno-sfinae-incomplete");
            // src/plugin exports these under their own names
            cc.define("qt_plugin_instance", "settei_qt_plugin_instance");
            cc.define(
                "qt_plugin_query_metadata_v2",
                "settei_qt_plugin_query_metadata_v2",
            );
        })
        .build();
    }
}
