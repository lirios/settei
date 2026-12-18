// SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
// SPDX-License-Identifier: GPL-3.0-or-later

use std::env;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    // A plugin would otherwise link with symbols missing, and fail to load
    if env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "linux") {
        println!("cargo::rustc-cdylib-link-arg=-Wl,-z,defs");
    }
}
