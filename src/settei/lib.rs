// SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
// SPDX-License-Identifier: GPL-3.0-or-later

//! A Settings replacement, and the bridge that exposes it to Qt.
//!
//! The C++ side is `src/imports/settei.{h,cpp}`. Values cross the bridge as JSON
//! text, with the key's type signature telling C++ how to interpret them.

pub mod backends;
pub mod engine;
pub mod qml_lint;
pub mod schema;
pub mod value;

use std::sync::Arc;

use backends::Watch;
use cxx::UniquePtr;
use engine::{EngineError, SettingsEngine};
use value::Value;

#[cxx::bridge(namespace = "settei_bridge")]
mod ffi {
    unsafe extern "C++" {
        include!("settei.h");

        /// Receives backend changes; `notify` is safe to call from any thread.
        type ChangeListener;
        fn notify(self: &ChangeListener, key: &str);
    }

    extern "Rust" {
        type Engine;

        fn set_application(organization: &str, name: &str);
        fn engine_default_locale() -> String;
        fn engine_new(schema: &str, locale: &str) -> Result<Box<Engine>>;
        fn engine_set_locale(engine: &mut Engine, locale: &str);
        fn engine_resolve_key(engine: &Engine, name: &str) -> String;
        fn engine_keys(engine: &Engine) -> Vec<String>;
        fn engine_property_name(engine: &Engine, key: &str) -> String;
        fn engine_key_type(engine: &Engine, key: &str) -> Result<String>;
        fn engine_get_json(engine: &Engine, key: &str) -> Result<String>;
        fn engine_set_json(engine: &Engine, key: &str, json: &str) -> Result<()>;
        fn engine_reset(engine: &Engine, key: &str) -> Result<()>;
        fn engine_summary(engine: &Engine, key: &str) -> String;
        fn engine_description(engine: &Engine, key: &str) -> String;
        fn engine_watch(engine: &mut Engine, listener: UniquePtr<ChangeListener>) -> Result<()>;
    }
}

// SAFETY: `ChangeListener` only holds a shared pointer to a mutex protected
// receiver, so it may be used and destroyed on any thread.
unsafe impl Send for ffi::ChangeListener {}
// SAFETY: as above; `notify` takes the mutex.
unsafe impl Sync for ffi::ChangeListener {}

/// A [`SettingsEngine`] plus its change subscription, owned by C++.
pub struct Engine {
    settings: SettingsEngine,
    watch: Option<Watch>,
}

fn set_application(organization: &str, name: &str) {
    backends::set_application(organization, name);
}

/// Empty if the environment does not say, so that C++ can ask Qt.
fn engine_default_locale() -> String {
    engine::system_locale().unwrap_or_default()
}

fn engine_new(schema: &str, locale: &str) -> Result<Box<Engine>, EngineError> {
    Ok(Box::new(Engine {
        settings: SettingsEngine::new(schema, Some(locale))?,
        watch: None,
    }))
}

fn engine_set_locale(engine: &mut Engine, locale: &str) {
    engine.settings.set_locale(Some(locale));
}

/// The key for a key name or QML property name, or empty if there is none.
fn engine_resolve_key(engine: &Engine, name: &str) -> String {
    engine
        .settings
        .schema()
        .find_key(name)
        .map(|key| key.name.clone())
        .unwrap_or_default()
}

fn engine_keys(engine: &Engine) -> Vec<String> {
    engine.settings.schema().keys.keys().cloned().collect()
}

fn engine_property_name(_engine: &Engine, key: &str) -> String {
    schema::qml_name_for_key(key)
}

fn engine_key_type(engine: &Engine, key: &str) -> Result<String, EngineError> {
    Ok(engine.settings.key(key)?.value_type.signature().to_owned())
}

fn engine_get_json(engine: &Engine, key: &str) -> Result<String, EngineError> {
    Ok(engine.settings.get(key)?.to_json())
}

fn engine_set_json(engine: &Engine, key: &str, json: &str) -> Result<(), EngineError> {
    let ty = engine.settings.key(key)?.value_type;
    let value = Value::from_json(ty, json).map_err(|message| EngineError::InvalidValue {
        key: key.to_owned(),
        message,
    })?;
    engine.settings.set(key, &value)
}

fn engine_reset(engine: &Engine, key: &str) -> Result<(), EngineError> {
    engine.settings.reset(key)
}

fn engine_summary(engine: &Engine, key: &str) -> String {
    let text = engine.settings.summary(key).ok().flatten();
    text.unwrap_or_default().to_owned()
}

fn engine_description(engine: &Engine, key: &str) -> String {
    let text = engine.settings.description(key).ok().flatten();
    text.unwrap_or_default().to_owned()
}

fn engine_watch(
    engine: &mut Engine,
    listener: UniquePtr<ffi::ChangeListener>,
) -> Result<(), EngineError> {
    if listener.is_null() {
        engine.watch = None;
        return Ok(());
    }
    engine.watch = Some(engine.settings.watch(Arc::new(move |key: &str| {
        if let Some(listener) = listener.as_ref() {
            listener.notify(key);
        }
    }))?);
    Ok(())
}
