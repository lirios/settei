// SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
// SPDX-License-Identifier: GPL-3.0-or-later

//! Platform storage for user values. Backends store only what the user set;
//! defaults, validation and localisation belong to the engine.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use crate::schema::{Key, Schema};
use crate::value::Value;

#[cfg(target_os = "linux")]
pub mod dconf;
#[cfg(any(target_os = "macos", test))]
pub mod macos;
#[cfg(any(windows, test))]
pub mod windows;

/// Called with the name of a key whose stored value changed. May run on any
/// thread, so it must not block.
pub type ChangeCallback = Arc<dyn Fn(&str) + Send + Sync>;

#[derive(Debug, thiserror::Error)]
#[error("settings backend: {0}")]
pub struct BackendError(pub String);

impl BackendError {
    pub fn new(error: impl std::fmt::Display) -> Self {
        Self(error.to_string())
    }
}

/// Keeps a change subscription alive; dropping it unsubscribes.
pub struct Watch(#[allow(dead_code)] Box<dyn Send>);

impl Watch {
    pub fn new(guard: impl Send + 'static) -> Self {
        Self(Box::new(guard))
    }
}

pub trait SettingsBackend: Send + Sync {
    /// The user's value, or `None` if unset or of an incompatible type.
    fn read(&self, schema: &Schema, key: &Key) -> Result<Option<Value>, BackendError>;
    fn write(&self, schema: &Schema, key: &Key, value: &Value) -> Result<(), BackendError>;
    /// Removes the user's value so that the default applies again.
    fn reset(&self, schema: &Schema, key: &Key) -> Result<(), BackendError>;
    fn watch(&self, schema: &Schema, callback: ChangeCallback) -> Result<Watch, BackendError>;
}

/// Who the settings belong to, as `QSettings` sees it. Platform storage that is
/// not keyed by schema (the Windows registry) is organised by it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Application {
    /// `QCoreApplication::organizationName()`, or the organization domain when
    /// that is empty.
    pub organization: String,
    /// `QCoreApplication::applicationName()`.
    pub name: String,
}

static APPLICATION: OnceLock<Application> = OnceLock::new();

/// Sets the identity used by the platform backend. The first call wins, and it
/// must come before the first backend is created.
pub fn set_application(organization: &str, name: &str) {
    let _ = APPLICATION.set(Application {
        organization: organization.to_owned(),
        name: name.to_owned(),
    });
}

/// The identity given to [`set_application`]. Without one, the organization is
/// empty and the name is the executable's file name.
pub fn application() -> Application {
    APPLICATION.get().cloned().unwrap_or_else(|| Application {
        organization: String::new(),
        name: std::env::current_exe()
            .ok()
            .and_then(|exe| Some(exe.file_stem()?.to_string_lossy().into_owned()))
            .unwrap_or_default(),
    })
}

/// The process-wide backend for this platform. `SETTEI_BACKEND=memory`
/// selects a non-persistent one.
pub fn default_backend() -> Arc<dyn SettingsBackend> {
    static BACKEND: OnceLock<Arc<dyn SettingsBackend>> = OnceLock::new();
    BACKEND.get_or_init(platform_backend).clone()
}

fn platform_backend() -> Arc<dyn SettingsBackend> {
    if std::env::var("SETTEI_BACKEND").is_ok_and(|v| v == "memory") {
        return Arc::new(MemoryBackend::default());
    }
    #[cfg(target_os = "linux")]
    return Arc::new(dconf::DconfBackend::new());
    #[cfg(windows)]
    return Arc::new(windows::WindowsBackend::new(application()));
    #[cfg(target_os = "macos")]
    return Arc::new(macos::PlistBackend::new());
    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    {
        eprintln!("settei: no persistent backend for this platform; settings will be lost");
        Arc::new(MemoryBackend::default())
    }
}

/// A poisoned lock only means a callback panicked; the data is still usable.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Registry of callbacks, shared by backends that dispatch notifications.
#[derive(Clone, Default)]
pub(crate) struct Subscribers(Arc<SubscriberList>);

#[derive(Default)]
struct SubscriberList {
    next: AtomicU64,
    entries: Mutex<HashMap<u64, Subscriber>>,
}

struct Subscriber {
    path: String,
    keys: Vec<String>,
    callback: ChangeCallback,
}

struct Subscription {
    id: u64,
    list: Arc<SubscriberList>,
}

impl Drop for Subscription {
    fn drop(&mut self) {
        let removed = lock(&self.list.entries).remove(&self.id);
        // Dropped outside the lock: a callback may own arbitrary resources.
        drop(removed);
    }
}

impl Subscribers {
    pub(crate) fn add(&self, schema: &Schema, callback: ChangeCallback) -> Watch {
        let id = self.0.next.fetch_add(1, Ordering::Relaxed);
        lock(&self.0.entries).insert(
            id,
            Subscriber {
                path: schema.path.clone(),
                keys: schema.keys.keys().cloned().collect(),
                callback,
            },
        );
        Watch::new(Subscription {
            id,
            list: self.0.clone(),
        })
    }

    /// Notifies subscribers about `changed`, which is a full key path, or a
    /// directory ending in `/` meaning that everything below it changed.
    pub(crate) fn dispatch(&self, changed: &str) {
        let mut calls: Vec<(ChangeCallback, String)> = Vec::new();
        for subscriber in lock(&self.0.entries).values() {
            for key in &subscriber.keys {
                let full = format!("{}{key}", subscriber.path);
                if full == changed || (changed.ends_with('/') && full.starts_with(changed)) {
                    calls.push((subscriber.callback.clone(), key.clone()));
                }
            }
        }
        // Called without the lock so that callbacks may use the backend.
        for (callback, key) in calls {
            callback(&key);
        }
    }
}

/// Non-persistent backend, for tests and `SETTEI_BACKEND=memory`.
#[derive(Default)]
pub struct MemoryBackend {
    values: Mutex<HashMap<String, Value>>,
    subscribers: Subscribers,
}

impl MemoryBackend {
    fn full_key(schema: &Schema, key: &Key) -> String {
        format!("{}{}", schema.path, key.name)
    }
}

impl SettingsBackend for MemoryBackend {
    fn read(&self, schema: &Schema, key: &Key) -> Result<Option<Value>, BackendError> {
        Ok(lock(&self.values)
            .get(&Self::full_key(schema, key))
            .filter(|value| value.value_type() == key.value_type)
            .cloned())
    }

    fn write(&self, schema: &Schema, key: &Key, value: &Value) -> Result<(), BackendError> {
        let full = Self::full_key(schema, key);
        let previous = lock(&self.values).insert(full.clone(), value.clone());
        if previous.as_ref() != Some(value) {
            self.subscribers.dispatch(&full);
        }
        Ok(())
    }

    fn reset(&self, schema: &Schema, key: &Key) -> Result<(), BackendError> {
        let full = Self::full_key(schema, key);
        let removed = lock(&self.values).remove(&full);
        if removed.is_some() {
            self.subscribers.dispatch(&full);
        }
        Ok(())
    }

    fn watch(&self, schema: &Schema, callback: ChangeCallback) -> Result<Watch, BackendError> {
        Ok(self.subscribers.add(schema, callback))
    }
}

/// Turns "something may have changed" notifications (registry, file watcher,
/// D-Bus signal) into per-key ones by comparing with the last values seen.
#[cfg(any(windows, target_os = "linux", target_os = "macos", test))]
pub(crate) struct ChangeTracker {
    schema: Schema,
    last: HashMap<String, Option<Value>>,
    callback: ChangeCallback,
}

#[cfg(any(windows, target_os = "linux", target_os = "macos", test))]
impl ChangeTracker {
    pub(crate) fn new(
        schema: &Schema,
        callback: ChangeCallback,
        read: impl Fn(&Key) -> Option<Value>,
    ) -> Self {
        let last = schema
            .keys
            .values()
            .map(|key| (key.name.clone(), read(key)))
            .collect();
        Self {
            schema: schema.clone(),
            last,
            callback,
        }
    }

    /// Reports every key whose value changed.
    #[cfg(any(windows, target_os = "macos", test))]
    pub(crate) fn refresh(&mut self, read: impl Fn(&Key) -> Option<Value>) {
        let names: Vec<String> = self.schema.keys.keys().cloned().collect();
        for name in names {
            self.refresh_key(&name, &read);
        }
    }

    /// Reports `name` if its value changed.
    pub(crate) fn refresh_key(&mut self, name: &str, read: impl Fn(&Key) -> Option<Value>) {
        let Some(key) = self.schema.keys.get(name) else {
            return;
        };
        let current = read(key);
        if self.last.get(name) != Some(&current) {
            self.last.insert(name.to_owned(), current);
            (self.callback)(name);
        }
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use std::path::PathBuf;

    use crate::schema::{CompiledSchemas, Schema};

    /// A schema with one key of every supported type.
    pub(crate) fn all_types() -> Schema {
        let keys: String = [
            ("b", "bool", "true"),
            ("i", "int", "-1"),
            ("u", "uint", "1"),
            ("x", "int64", "-1"),
            ("t", "uint64", "1"),
            ("d", "double", "1.5"),
            ("s", "string", "a"),
            ("as", "stringlist", "<item>a</item>"),
            ("color", "color", "#000"),
        ]
        .iter()
        .map(|(name, ty, default)| {
            format!(r#"<key name="k-{name}" type="{ty}"><default>{default}</default></key>"#)
        })
        .collect();
        let xml = format!(
            r#"<schemalist><schema id="org.test.types" path="/org/test/types/">{keys}</schema></schemalist>"#
        );
        CompiledSchemas::from_xml_sources(&[(PathBuf::from("t.settei.xml"), xml)], true)
            .unwrap()
            .schemas
            .remove("org.test.types")
            .unwrap()
    }

    /// Values that stress the encodings.
    pub(crate) fn samples() -> Vec<(&'static str, crate::value::Value)> {
        use crate::value::Value;
        vec![
            ("k-b", Value::Bool(false)),
            ("k-i", Value::Int32(i32::MIN)),
            ("k-u", Value::Uint32(u32::MAX)),
            ("k-x", Value::Int64(i64::MIN)),
            ("k-t", Value::Uint64(u64::MAX)),
            ("k-d", Value::Double(0.1 + 0.2)),
            ("k-s", Value::String("héllo 'wörld'\n".into())),
            ("k-as", Value::StringArray(vec!["a".into(), "b c".into()])),
            ("k-as", Value::StringArray(vec![])),
            ("k-color", Value::Color("#80336688".into())),
        ]
    }
}
