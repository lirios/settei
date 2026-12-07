// SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
// SPDX-License-Identifier: GPL-3.0-or-later

//! `SettingsEngine` on the embedded schemas with the in-memory backend.

use std::fs;
use std::sync::{Arc, Mutex};

use settei::backends::{MemoryBackend, SettingsBackend};
use settei::engine::{EngineError, SettingsEngine, embedded_schemas, load_schemas_from};
use settei::schema::{COMPILED_FILE_NAME, CompiledSchemas};
use settei::value::Value;

const SCHEMA: &str = "org.example.desktop.interface";

fn engine(locale: Option<&str>, backend: Arc<dyn SettingsBackend>) -> SettingsEngine {
    SettingsEngine::with_backend(&embedded_schemas(), SCHEMA, locale, backend).unwrap()
}

fn string(s: &str) -> Value {
    Value::String(s.into())
}

#[test]
fn defaults_include_overrides_and_follow_the_locale() {
    let mut engine = engine(Some("it_IT.UTF-8"), Arc::new(MemoryBackend::default()));
    assert_eq!(engine.get("cursor-size").unwrap(), Value::Int32(32));
    assert_eq!(engine.get("accent-color").unwrap(), string("purple"));
    assert_eq!(engine.get("greeting").unwrap(), string("Benvenuto"));
    assert_eq!(
        engine.summary("cursor-size").unwrap(),
        Some("Dimensione del puntatore")
    );

    engine.set_locale(Some("fr_CA"));
    assert_eq!(engine.get("greeting").unwrap(), string("Bienvenue"));

    engine.set_locale(Some("de_DE"));
    assert_eq!(engine.get("greeting").unwrap(), string("Welcome"));
    assert_eq!(engine.summary("cursor-size").unwrap(), Some("Cursor size"));
}

#[test]
fn set_validates_and_reset_restores_the_default() {
    let engine = engine(None, Arc::new(MemoryBackend::default()));
    engine.set("cursor-size", &Value::Int32(48)).unwrap();
    assert_eq!(engine.get("cursor-size").unwrap(), Value::Int32(48));

    for (key, value) in [
        ("cursor-size", Value::Int32(1000)),
        ("cursor-size", string("big")),
        ("accent-color", string("pink")),
        ("color-scheme", string("sepia")),
    ] {
        assert!(matches!(
            engine.set(key, &value),
            Err(EngineError::InvalidValue { .. })
        ));
    }
    assert_eq!(engine.get("cursor-size").unwrap(), Value::Int32(48));

    engine.reset("cursor-size").unwrap();
    assert_eq!(engine.get("cursor-size").unwrap(), Value::Int32(32));
    assert_eq!(engine.user_value("cursor-size").unwrap(), None);
    assert!(matches!(
        engine.get("nope"),
        Err(EngineError::UnknownKey { .. })
    ));
}

#[test]
fn invalid_stored_values_fall_back_to_the_default() {
    let backend = Arc::new(MemoryBackend::default());
    let engine = engine(None, backend.clone());
    // As if another program had stored something out of range.
    let key = &engine.schema().keys["cursor-size"];
    backend
        .write(engine.schema(), key, &Value::Int32(5000))
        .unwrap();
    assert_eq!(engine.get("cursor-size").unwrap(), Value::Int32(32));
}

#[test]
fn changes_are_reported_to_other_engines() {
    let backend: Arc<dyn SettingsBackend> = Arc::new(MemoryBackend::default());
    let writer = engine(None, backend.clone());
    let reader = engine(None, backend);

    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    let watch = reader
        .watch(Arc::new(move |key: &str| {
            log.lock().unwrap().push(key.to_owned())
        }))
        .unwrap();

    writer.set("cursor-size", &Value::Int32(48)).unwrap();
    writer.set("cursor-size", &Value::Int32(48)).unwrap(); // unchanged
    writer.reset("cursor-size").unwrap();
    assert_eq!(*seen.lock().unwrap(), ["cursor-size", "cursor-size"]);

    drop(watch);
    writer.set("cursor-size", &Value::Int32(64)).unwrap();
    assert_eq!(seen.lock().unwrap().len(), 2);
}

#[test]
fn schema_directories_override_the_embedded_baseline_in_order() {
    let compile = |default: i32| {
        let xml = format!(
            r#"<schemalist><schema id="{SCHEMA}" path="/x/"><key name="cursor-size" type="int">
               <default>{default}</default></key></schema></schemalist>"#
        );
        CompiledSchemas::from_xml_sources(&[("t.settei.xml".into(), xml)], true).unwrap()
    };
    let high = tempfile::tempdir().unwrap();
    let low = tempfile::tempdir().unwrap();
    let foreign = tempfile::tempdir().unwrap();
    compile(1).write_to_dir(high.path()).unwrap();
    compile(2).write_to_dir(low.path()).unwrap();
    fs::write(
        foreign.path().join(COMPILED_FILE_NAME),
        b"not-a-settei-file",
    )
    .unwrap();

    let default_of =
        |compiled: CompiledSchemas| compiled.schemas[SCHEMA].keys["cursor-size"].default.clone();
    let dirs = [
        foreign.path().to_owned(),
        high.path().to_owned(),
        low.path().to_owned(),
    ];
    assert_eq!(default_of(load_schemas_from(&dirs)), Value::Int32(1));
    assert_eq!(default_of(load_schemas_from(&dirs[2..])), Value::Int32(2));
    assert_eq!(default_of(load_schemas_from(&dirs[..1])), Value::Int32(32));
}
