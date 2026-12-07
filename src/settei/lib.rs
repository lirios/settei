// SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
// SPDX-License-Identifier: GPL-3.0-or-later

//! A Settings replacement, and the bridge that exposes it to Qt.
//!
//! The C++ side is `src/imports/settei.{h,cpp}`. Values cross the bridge as an opaque
//! [`Value`], which C++ turns into and builds from a `QVariant` through the
//! typed functions below.

pub mod backends;
pub mod engine;
pub mod qml_lint;
pub mod schema;
pub mod value;

use std::sync::Arc;

use backends::Watch;
use cxx::UniquePtr;
use engine::{EngineError, SettingsEngine};
use value::{Value, ValueType};

#[cxx::bridge(namespace = "settei_bridge")]
mod ffi {
    /// A key's type, which decides the `QVariant` type C++ uses.
    enum ValueKind {
        Bool,
        Int32,
        Uint32,
        Int64,
        Uint64,
        Double,
        String,
        StringList,
        Color,
        /// A string key with an `<enum>`, which C++ sees as its number.
        Enum,
    }

    unsafe extern "C++" {
        include!("settei.h");

        /// Receives backend changes; `notify` is safe to call from any thread.
        type ChangeListener;
        fn notify(self: &ChangeListener, key: &str);
    }

    extern "Rust" {
        type Engine;
        type Value;

        // Each accessor is for the kinds its name says, and returns a zero
        // value for any other.
        fn value_kind(value: &Value) -> ValueKind;
        fn value_bool(value: &Value) -> bool;
        fn value_int(value: &Value) -> i64;
        fn value_uint(value: &Value) -> u64;
        fn value_double(value: &Value) -> f64;
        /// For strings and colors.
        fn value_string(value: &Value) -> &str;
        fn value_strings(value: &Value) -> Vec<String>;

        fn new_bool(v: bool) -> Box<Value>;
        /// Fails if `v` does not fit the integer `kind`.
        fn new_int(kind: ValueKind, v: i64) -> Result<Box<Value>>;
        fn new_uint(kind: ValueKind, v: u64) -> Result<Box<Value>>;
        fn new_double(v: f64) -> Box<Value>;
        fn new_string(v: &str) -> Box<Value>;
        fn new_color(v: &str) -> Box<Value>;
        fn new_strings(v: Vec<String>) -> Box<Value>;
        fn kind_name(kind: ValueKind) -> String;

        fn set_application(organization: &str, name: &str);
        fn engine_default_locale() -> String;
        fn engine_new(schema: &str, locale: &str) -> Result<Box<Engine>>;
        fn engine_set_locale(engine: &mut Engine, locale: &str);
        fn engine_resolve_key(engine: &Engine, name: &str) -> String;
        fn engine_keys(engine: &Engine) -> Vec<String>;
        fn engine_property_name(engine: &Engine, key: &str) -> String;
        fn engine_key_type(engine: &Engine, key: &str) -> Result<ValueKind>;
        // An enum key's type and members, named as QML sees them. The two
        // lists are in the same order.
        fn engine_enum_name(engine: &Engine, key: &str) -> String;
        fn engine_enum_names(engine: &Engine, key: &str) -> Result<Vec<String>>;
        fn engine_enum_values(engine: &Engine, key: &str) -> Result<Vec<i32>>;
        fn engine_get(engine: &Engine, key: &str) -> Result<Box<Value>>;
        fn engine_set(engine: &Engine, key: &str, value: &Value) -> Result<()>;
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

fn kind_of(ty: ValueType) -> ffi::ValueKind {
    use ffi::ValueKind as Kind;

    match ty {
        ValueType::Bool => Kind::Bool,
        ValueType::Int32 => Kind::Int32,
        ValueType::Uint32 => Kind::Uint32,
        ValueType::Int64 => Kind::Int64,
        ValueType::Uint64 => Kind::Uint64,
        ValueType::Double => Kind::Double,
        ValueType::String => Kind::String,
        ValueType::StringArray => Kind::StringList,
        ValueType::Color => Kind::Color,
    }
}

fn type_of(kind: ffi::ValueKind) -> Option<ValueType> {
    if kind == ffi::ValueKind::Enum {
        return Some(ValueType::Int32);
    }
    [
        ValueType::Bool,
        ValueType::Int32,
        ValueType::Uint32,
        ValueType::Int64,
        ValueType::Uint64,
        ValueType::Double,
        ValueType::String,
        ValueType::StringArray,
        ValueType::Color,
    ]
    .into_iter()
    .find(|&ty| kind_of(ty) == kind)
}

fn kind_name(kind: ffi::ValueKind) -> String {
    if kind == ffi::ValueKind::Enum {
        return "enum".to_owned();
    }
    type_of(kind).map_or("unknown", ValueType::name).to_owned()
}

fn value_kind(value: &Value) -> ffi::ValueKind {
    kind_of(value.value_type())
}

fn value_bool(value: &Value) -> bool {
    matches!(value, Value::Bool(true))
}

fn value_int(value: &Value) -> i64 {
    match value {
        Value::Int32(v) => i64::from(*v),
        Value::Int64(v) => *v,
        _ => 0,
    }
}

fn value_uint(value: &Value) -> u64 {
    match value {
        Value::Uint32(v) => u64::from(*v),
        Value::Uint64(v) => *v,
        _ => 0,
    }
}

fn value_double(value: &Value) -> f64 {
    match value {
        Value::Double(v) => *v,
        _ => 0.0,
    }
}

fn value_string(value: &Value) -> &str {
    match value {
        Value::String(v) | Value::Color(v) => v,
        _ => "",
    }
}

fn value_strings(value: &Value) -> Vec<String> {
    match value {
        Value::StringArray(v) => v.clone(),
        _ => Vec::new(),
    }
}

fn new_bool(v: bool) -> Box<Value> {
    Box::new(Value::Bool(v))
}

fn new_integer(kind: ffi::ValueKind, n: i128) -> Result<Box<Value>, String> {
    type_of(kind)
        .and_then(|ty| Value::from_integer(ty, n))
        .map(Box::new)
        .ok_or_else(|| format!("{n} is not a valid {}", kind_name(kind)))
}

fn new_int(kind: ffi::ValueKind, v: i64) -> Result<Box<Value>, String> {
    new_integer(kind, v.into())
}

fn new_uint(kind: ffi::ValueKind, v: u64) -> Result<Box<Value>, String> {
    new_integer(kind, v.into())
}

fn new_double(v: f64) -> Box<Value> {
    Box::new(Value::Double(v))
}

fn new_string(v: &str) -> Box<Value> {
    Box::new(Value::String(v.to_owned()))
}

fn new_color(v: &str) -> Box<Value> {
    Box::new(Value::Color(v.to_owned()))
}

fn new_strings(v: Vec<String>) -> Box<Value> {
    Box::new(Value::StringArray(v))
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

fn engine_key_type(engine: &Engine, key: &str) -> Result<ffi::ValueKind, EngineError> {
    let key = engine.settings.key(key)?;
    Ok(match key.enum_id {
        Some(_) => ffi::ValueKind::Enum,
        None => kind_of(key.value_type),
    })
}

fn engine_enum_names(engine: &Engine, key: &str) -> Result<Vec<String>, EngineError> {
    let members = engine.settings.key(key)?.enum_members();
    Ok(members.map(|(nick, _)| schema::pascal_name(nick)).collect())
}

fn engine_enum_values(engine: &Engine, key: &str) -> Result<Vec<i32>, EngineError> {
    let members = engine.settings.key(key)?.enum_members();
    Ok(members.map(|(_, value)| value).collect())
}

fn engine_enum_name(_engine: &Engine, key: &str) -> String {
    schema::pascal_name(key)
}

fn engine_get(engine: &Engine, key: &str) -> Result<Box<Value>, EngineError> {
    let value = engine.settings.get(key)?;
    let number = match &value {
        Value::String(nick) => engine
            .settings
            .key(key)?
            .enum_members()
            .find(|(member, _)| member == nick)
            .map(|(_, number)| number),
        _ => None,
    };
    Ok(Box::new(number.map_or(value, Value::Int32)))
}

fn engine_set(engine: &Engine, key: &str, value: &Value) -> Result<(), EngineError> {
    let definition = engine.settings.key(key)?;
    if definition.enum_id.is_none() {
        return engine.settings.set(key, value);
    }
    let nick = definition
        .enum_members()
        .find(|(_, number)| *value == Value::Int32(*number))
        .map(|(nick, _)| Value::String(nick.to_owned()))
        .ok_or_else(|| EngineError::InvalidValue {
            key: key.to_owned(),
            message: format!("{value} is not a value of {}", schema::pascal_name(key)),
        })?;
    engine.settings.set(key, &nick)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integers_are_range_checked_for_their_kind() {
        let uint = new_int(ffi::ValueKind::Uint32, 7).unwrap();
        assert_eq!(*uint, Value::Uint32(7));
        assert!(new_int(ffi::ValueKind::Uint32, -1).is_err());
        assert!(new_int(ffi::ValueKind::Int32, i64::MAX).is_err());
        assert!(new_uint(ffi::ValueKind::Int64, u64::MAX).is_err());
        assert!(new_int(ffi::ValueKind::String, 1).is_err());
    }
}
