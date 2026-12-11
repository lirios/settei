// SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
// SPDX-License-Identifier: GPL-3.0-or-later

//! Validates `examples/qmlapp/schemas` and `examples/qmlapp/qml`, writes the embedded `settei-schemas.compiled`,
//! and, with the `qml` feature, builds the C++ side of the bridge.
//!
//! Environment:
//! - `QMAKE`: the Qt 6 qmake to use (default: `qmake6`, then `qmake`).
//! - `SETTEI_EXTERNAL_CPP=1`: build only the cxx glue, because the
//!   caller (CMake) compiles `src/imports/settei.cpp`, runs moc and links Qt.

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
#[cfg(feature = "qml")]
use std::process::Command;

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
    build_bridge(&out_dir)?;
    Ok(())
}

fn emit_rerun_directives() {
    println!("cargo::rerun-if-env-changed=QMAKE");
    println!("cargo::rerun-if-env-changed=SETTEI_EXTERNAL_CPP");
    println!("cargo::rerun-if-changed=build.rs");
    // Directories are listed too, so that added files are noticed.
    for dir in ["src", "examples/qmlapp/schemas", "examples/qmlapp/qml"] {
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
            ".cpp",
            ".h",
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
struct Qt {
    headers: PathBuf,
    libs: PathBuf,
    tool_dirs: Vec<PathBuf>,
}

#[cfg(feature = "qml")]
impl Qt {
    fn find() -> Result<Self, String> {
        let candidates = match env::var("QMAKE") {
            Ok(qmake) => vec![qmake],
            Err(_) => vec!["qmake6".into(), "qmake".into()],
        };
        for qmake in &candidates {
            let query = |name: &str| -> Option<String> {
                let output = Command::new(qmake).args(["-query", name]).output().ok()?;
                let text = String::from_utf8(output.stdout).ok()?.trim().to_owned();
                (output.status.success() && !text.is_empty()).then_some(text)
            };
            let Some(version) = query("QT_VERSION") else {
                continue;
            };
            if !version.starts_with("6.") {
                continue;
            }
            let path = |name: &str| {
                query(name)
                    .map(PathBuf::from)
                    .ok_or_else(|| format!("'{qmake} -query {name}' failed"))
            };
            return Ok(Self {
                headers: path("QT_INSTALL_HEADERS")?,
                libs: path("QT_INSTALL_LIBS")?,
                tool_dirs: ["QT_HOST_LIBEXECS", "QT_HOST_BINS"]
                    .into_iter()
                    .filter_map(|name| query(name).map(PathBuf::from))
                    .collect(),
            });
        }
        Err(format!(
            "Qt 6 not found (tried {}); set QMAKE to the Qt 6 qmake",
            candidates.join(", ")
        ))
    }

    fn moc(&self) -> Result<PathBuf, String> {
        let name = format!("moc{}", env::consts::EXE_SUFFIX);
        self.tool_dirs
            .iter()
            .map(|dir| dir.join(&name))
            .find(|path| path.is_file())
            .ok_or_else(|| "Qt's moc was not found".to_owned())
    }

    /// Qt on macOS is usually installed as frameworks.
    fn is_framework(&self) -> bool {
        self.libs.join("QtCore.framework").exists()
    }
}

#[cfg(feature = "qml")]
fn build_bridge(out_dir: &Path) -> Result<(), String> {
    let external = env::var("SETTEI_EXTERNAL_CPP").is_ok_and(|v| v == "1");
    let qt = Qt::find()?;
    let modules = ["QtCore", "QtGui", "QtQml", "QtQmlIntegration"];

    let mut build = cxx_build::bridge("src/settei/bridge.rs");
    build
        .std("c++17")
        .include("src/imports")
        .include(&qt.headers)
        .flag_if_supported("/Zc:__cplusplus")
        .flag_if_supported("/permissive-")
        .flag_if_supported("/EHsc");
    for module in modules {
        build.include(qt.headers.join(module));
        if qt.is_framework() {
            build.include(qt.libs.join(format!("{module}.framework/Headers")));
        }
    }
    if qt.is_framework() {
        build.flag(format!("-F{}", qt.libs.display()));
    }

    if !external {
        let moc_output = out_dir.join("moc_settei.cpp");
        let mut moc = Command::new(qt.moc()?);
        // moc must see the headers to resolve Q_INTERFACES(QQmlParserStatus).
        for module in modules {
            moc.arg("-I").arg(qt.headers.join(module));
        }
        moc.arg("-I").arg(&qt.headers);
        if qt.is_framework() {
            moc.arg("-F").arg(&qt.libs);
        }
        let status = moc
            .arg("src/imports/settei.h")
            .arg("-o")
            .arg(&moc_output)
            .status()
            .map_err(|e| format!("could not run moc: {e}"))?;
        if !status.success() {
            return Err("moc failed on src/imports/settei.h".into());
        }
        build.file("src/imports/settei.cpp").file(moc_output);
    }

    build
        .try_compile("settei_bridge")
        .map_err(|e| format!("C++ compilation failed: {e}"))?;

    // After the static library, so that it can resolve its Qt symbols.
    if !external {
        let libs = qt.libs.display();
        for module in ["Qml", "Gui", "Core"] {
            if qt.is_framework() {
                println!("cargo::rustc-link-search=framework={libs}");
                println!("cargo::rustc-link-lib=framework=Qt{module}");
            } else {
                println!("cargo::rustc-link-search=native={libs}");
                println!("cargo::rustc-link-lib=dylib=Qt6{module}");
            }
        }
    }
    Ok(())
}
