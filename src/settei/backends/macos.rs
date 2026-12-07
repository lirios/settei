// SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
// SPDX-License-Identifier: GPL-3.0-or-later

//! macOS backend: one property list per schema in
//! `~/Library/Preferences/<schema.id>.plist`, watched with `notify`.
//!
//! The files are read and written directly, not through `CFPreferences`, so
//! `cfprefsd` may serve stale data to anything that uses `defaults` for the
//! same domain.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use notify::{RecursiveMode, Watcher};
use plist::{Dictionary, Value as Plist};

use super::{BackendError, ChangeCallback, ChangeTracker, SettingsBackend, Watch, lock};
use crate::schema::{Key, Schema};
use crate::value::{Value, ValueType};

pub struct PlistBackend {
    dir: PathBuf,
    /// Serialises read-modify-write cycles within this process.
    writing: Mutex<()>,
}

impl Default for PlistBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl PlistBackend {
    pub fn new() -> Self {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        Self::with_dir(home.join("Library/Preferences"))
    }

    pub fn with_dir(dir: PathBuf) -> Self {
        Self {
            dir,
            writing: Mutex::new(()),
        }
    }

    fn file(&self, schema: &Schema) -> PathBuf {
        self.dir.join(format!("{}.plist", schema.id))
    }

    fn modify(
        &self,
        schema: &Schema,
        change: impl FnOnce(&mut Dictionary),
    ) -> Result<(), BackendError> {
        let _writing = lock(&self.writing);
        let file = self.file(schema);
        // An unreadable file is an error: overwriting it would lose settings.
        let mut dictionary = load(&file)?;
        change(&mut dictionary);

        fs::create_dir_all(&self.dir).map_err(BackendError::new)?;
        let temporary = self
            .dir
            .join(format!(".{}.plist.{}", schema.id, std::process::id()));
        Plist::Dictionary(dictionary)
            .to_file_binary(&temporary)
            .map_err(BackendError::new)?;
        fs::rename(&temporary, &file).map_err(|error| {
            let _ = fs::remove_file(&temporary);
            BackendError::new(error)
        })
    }
}

fn load(file: &Path) -> Result<Dictionary, BackendError> {
    match Plist::from_file(file) {
        Ok(value) => value
            .into_dictionary()
            .ok_or_else(|| BackendError(format!("{} is not a dictionary", file.display()))),
        Err(error) if error.as_io().map(io::Error::kind) == Some(io::ErrorKind::NotFound) => {
            Ok(Dictionary::new())
        }
        Err(error) => Err(BackendError(format!("{}: {error}", file.display()))),
    }
}

fn to_plist(value: &Value) -> Plist {
    match value {
        Value::Bool(v) => Plist::Boolean(*v),
        Value::Int32(v) => Plist::Integer(i64::from(*v).into()),
        Value::Uint32(v) => Plist::Integer(u64::from(*v).into()),
        Value::Int64(v) => Plist::Integer((*v).into()),
        Value::Uint64(v) => Plist::Integer((*v).into()),
        Value::Double(v) => Plist::Real(*v),
        Value::String(v) | Value::Color(v) => Plist::String(v.clone()),
        Value::StringArray(v) => Plist::Array(v.iter().cloned().map(Plist::String).collect()),
    }
}

fn from_plist(ty: ValueType, value: &Plist) -> Option<Value> {
    let integer = || {
        value
            .as_signed_integer()
            .map(i128::from)
            .or_else(|| value.as_unsigned_integer().map(i128::from))
    };
    match ty {
        ValueType::Bool => value.as_boolean().map(Value::Bool),
        ValueType::Int32 | ValueType::Uint32 | ValueType::Int64 | ValueType::Uint64 => {
            Value::from_integer(ty, integer()?)
        }
        ValueType::Double => value
            .as_real()
            .or_else(|| integer().map(|n| n as f64))
            .filter(|d| d.is_finite())
            .map(Value::Double),
        ValueType::String => value.as_string().map(|s| Value::String(s.to_owned())),
        ValueType::Color => value.as_string().map(|s| Value::Color(s.to_owned())),
        ValueType::StringArray => value
            .as_array()?
            .iter()
            .map(|item| item.as_string().map(str::to_owned))
            .collect::<Option<_>>()
            .map(Value::StringArray),
    }
}

fn read_key(file: &Path, key: &Key) -> Result<Option<Value>, BackendError> {
    Ok(load(file)?
        .get(&key.name)
        .and_then(|value| from_plist(key.value_type, value)))
}

impl SettingsBackend for PlistBackend {
    fn read(&self, schema: &Schema, key: &Key) -> Result<Option<Value>, BackendError> {
        read_key(&self.file(schema), key)
    }

    fn write(&self, schema: &Schema, key: &Key, value: &Value) -> Result<(), BackendError> {
        self.modify(schema, |dictionary| {
            dictionary.insert(key.name.clone(), to_plist(value));
        })
    }

    fn reset(&self, schema: &Schema, key: &Key) -> Result<(), BackendError> {
        self.modify(schema, |dictionary| {
            dictionary.remove(&key.name);
        })
    }

    fn watch(&self, schema: &Schema, callback: ChangeCallback) -> Result<Watch, BackendError> {
        fs::create_dir_all(&self.dir).map_err(BackendError::new)?;
        let file = self.file(schema);
        let name = file.file_name().map(ToOwned::to_owned);
        let read = {
            let file = file.clone();
            move |key: &Key| read_key(&file, key).ok().flatten()
        };

        // Held until the first snapshot exists, so early events wait for it.
        let tracker: Arc<Mutex<Option<ChangeTracker>>> = Arc::new(Mutex::new(None));
        let mut first = lock(&tracker);

        let shared = tracker.clone();
        let reread = read.clone();
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                let Ok(event) = event else { return };
                // Match by name: macOS reports canonicalised directory paths.
                if event.kind.is_access()
                    || !event.paths.iter().any(|p| p.file_name() == name.as_deref())
                {
                    return;
                }
                if let Some(tracker) = lock(&shared).as_mut() {
                    tracker.refresh(&reread);
                }
            })
            .map_err(BackendError::new)?;
        // The directory, because the file is replaced rather than rewritten.
        watcher
            .watch(&self.dir, RecursiveMode::NonRecursive)
            .map_err(BackendError::new)?;
        *first = Some(ChangeTracker::new(schema, callback, &read));
        drop(first);

        Ok(Watch::new(watcher))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;
    use crate::backends::testing::{all_types, samples};

    #[test]
    fn values_round_trip_through_the_plist() {
        let dir = tempfile::tempdir().unwrap();
        let backend = PlistBackend::with_dir(dir.path().join("Preferences"));
        let schema = all_types();
        for (name, value) in samples() {
            let key = &schema.keys[name];
            assert_eq!(
                backend.write(&schema, key, &value).map_err(|e| e.0),
                Ok(()),
                "{name}"
            );
            assert_eq!(backend.read(&schema, key).unwrap(), Some(value));
            backend.reset(&schema, key).unwrap();
            assert_eq!(backend.read(&schema, key).unwrap(), None);
        }
        assert!(backend.file(&schema).ends_with("org.test.types.plist"));
    }

    #[test]
    fn does_not_clobber_a_corrupt_file() {
        let dir = tempfile::tempdir().unwrap();
        let backend = PlistBackend::with_dir(dir.path().to_owned());
        let schema = all_types();
        fs::write(backend.file(&schema), "garbage").unwrap();
        let key = &schema.keys["k-b"];
        assert!(backend.write(&schema, key, &Value::Bool(true)).is_err());
        assert_eq!(fs::read(backend.file(&schema)).unwrap(), b"garbage");
    }

    #[test]
    fn reports_external_changes() {
        let dir = tempfile::tempdir().unwrap();
        let backend = PlistBackend::with_dir(dir.path().to_owned());
        let schema = all_types();
        let (sender, changes) = mpsc::channel();
        let _watch = backend
            .watch(
                &schema,
                Arc::new(move |key: &str| {
                    let _ = sender.send(key.to_owned());
                }),
            )
            .unwrap();

        // A second backend stands in for another process.
        let other = PlistBackend::with_dir(dir.path().to_owned());
        other
            .write(&schema, &schema.keys["k-s"], &Value::String("new".into()))
            .unwrap();
        assert_eq!(
            changes.recv_timeout(Duration::from_secs(10)).as_deref(),
            Ok("k-s")
        );
        assert!(changes.recv_timeout(Duration::from_millis(200)).is_err());
    }

    #[test]
    fn every_type_keeps_its_plist_type() {
        for (name, value) in samples() {
            let data = to_plist(&value);
            let native = match name {
                "k-b" => data.as_boolean().is_some(),
                "k-i" | "k-x" => data.as_signed_integer().is_some(),
                "k-u" | "k-t" => data.as_unsigned_integer().is_some(),
                "k-d" => data.as_real().is_some(),
                "k-s" | "k-color" => data.as_string().is_some(),
                "k-as" => data.as_array().is_some(),
                _ => false,
            };
            assert!(native, "{name}: {data:?}");
        }
    }
}
