// SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
// SPDX-License-Identifier: GPL-3.0-or-later

//! The example application must load without a single warning.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use cxx_qt_lib::{QString, QUrl};
use settei_qml_tests::{application, engine, module_dir, run_for, take_warnings};

fn main() {
    let Some(modules) = module_dir() else {
        return;
    };
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/qmlapp/qml/Main.qml");
    let example = example.canonicalize().expect("the example exists");
    let _app = application();

    let mut engine = engine(&[&modules]);
    let loaded = Arc::new(AtomicBool::new(false));
    let created = Arc::clone(&loaded);
    let _connection = engine.pin_mut().on_object_created(move |_, object, _| {
        created.store(!object.is_null(), Ordering::SeqCst);
    });
    engine.pin_mut().load(&QUrl::from_local_file(&QString::from(
        &*example.to_string_lossy(),
    )));
    assert!(
        loaded.load(Ordering::SeqCst),
        "the example cannot be loaded"
    );
    run_for(Duration::from_millis(500));

    // Fontconfig and the offscreen platform are not our concern
    let warnings: Vec<String> = take_warnings()
        .into_iter()
        .filter(|message| {
            !message.starts_with("QFontDatabase") && !message.contains("propagateSizeHints")
        })
        .collect();
    assert!(warnings.is_empty(), "{warnings:#?}");
}
