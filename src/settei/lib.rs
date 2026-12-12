// SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
// SPDX-License-Identifier: GPL-3.0-or-later

//! A Settings replacement: schema-based settings storage.
//!
//! The `Liri.Settei` QML module, in `src/imports`, is built with the `qml`
//! feature, which is on by default. Rust programs that only read and write
//! settings can turn it off, so that they neither need Qt to build nor link
//! against it.

pub mod backends;
pub mod engine;
pub mod qml_lint;
pub mod schema;
pub mod value;

#[cfg(feature = "qml")]
#[path = "../imports/mod.rs"]
mod imports;
