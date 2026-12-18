// SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
// SPDX-License-Identifier: GPL-3.0-or-later

use cxx_qt_build::CxxQtBuilder;

fn main() {
    println!("cargo::rerun-if-changed=cpp/harness.h");

    // SAFETY: the closure only adds a compiler flag
    unsafe {
        CxxQtBuilder::new()
            .qt_module("Gui")
            .qt_module("Qml")
            // QtQml needs it on macOS
            .qt_module("Network")
            .file("src/lib.rs")
            // GCC 16 flags a pattern in Qt's own headers, which we can't fix
            .cc_builder(|cc| {
                cc.flag_if_supported("-Wno-sfinae-incomplete");
            })
            .build();
    }
}
