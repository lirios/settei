// SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
// SPDX-License-Identifier: GPL-3.0-or-later

//! A Settings replacement, and the bridge that exposes it to Qt.
//!
//! The bridge is built with the `qml` feature, which is on by default. Rust
//! programs that only read and write settings can turn it off, so that they
//! neither need Qt to build nor link against it.

pub mod backends;
pub mod engine;
pub mod qml_lint;
pub mod schema;
pub mod value;

#[cfg(feature = "qml")]
mod bridge;

#[cfg(feature = "qml")]
pub use bridge::Engine;
