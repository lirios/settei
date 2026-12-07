// SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
// SPDX-License-Identifier: GPL-3.0-or-later

//! Linux backend on top of dconf.
//!
//! `ca.desrt.dconf.Writer` has no read method: it only offers `Change` and the
//! `Notify` signal. Like libdconf, reads go straight to the GVDB database in
//! `$XDG_CONFIG_HOME/dconf/user`. Only that user database is consulted;
//! `DCONF_PROFILE`, system databases and locks are not.
//!
//! `Notify` only reaches the bus of the writer that made the change, while the
//! database may be shared with writers on other buses (`dbus-run-session`,
//! nested sessions). So the database file is watched as well.

use std::collections::HashMap;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use zbus::MatchRule;
use zbus::blocking::{Connection, MessageIterator, connection};
use zbus::message::Type;

use super::{
    BackendError, ChangeCallback, ChangeTracker, SettingsBackend, Subscribers, Watch, lock,
};
use crate::schema::{Key, Schema};
use crate::value::{Value, ValueType};

const BUS_NAME: &str = "ca.desrt.dconf";
const WRITER_PATH: &str = "/ca/desrt/dconf/Writer/user";
const WRITER_INTERFACE: &str = "ca.desrt.dconf.Writer";
const CALL_TIMEOUT: Duration = Duration::from_secs(5);

pub struct DconfBackend {
    database: PathBuf,
    /// `None` means the session bus.
    address: Option<String>,
    connection: Mutex<Option<Connection>>,
    subscribers: Subscribers,
    listening: Arc<AtomicBool>,
    /// Shared by all subscriptions: inotify instances are limited per user.
    file_watcher: Mutex<Option<RecommendedWatcher>>,
    /// Serialises listener start-up.
    startup: Mutex<()>,
}

impl Default for DconfBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl DconfBackend {
    pub fn new() -> Self {
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .unwrap_or_else(|| {
                PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")
            });
        Self::with_bus(None, config.join("dconf/user"))
    }

    /// Talks to the writer on the bus at `address` and reads `database`.
    pub fn with_bus(address: Option<String>, database: PathBuf) -> Self {
        Self {
            database,
            address,
            connection: Mutex::new(None),
            subscribers: Subscribers::default(),
            listening: Arc::new(AtomicBool::new(false)),
            file_watcher: Mutex::new(None),
            startup: Mutex::new(()),
        }
    }

    fn connection(&self) -> Result<Connection, BackendError> {
        let mut cached = lock(&self.connection);
        if let Some(connection) = cached.as_ref() {
            return Ok(connection.clone());
        }
        let builder = match &self.address {
            Some(address) => {
                connection::Builder::address(address.as_str()).map_err(BackendError::new)?
            }
            None => connection::Builder::session().map_err(BackendError::new)?,
        };
        let connection = builder
            .method_timeout(CALL_TIMEOUT)
            .build()
            .map_err(BackendError::new)?;
        *cached = Some(connection.clone());
        Ok(connection)
    }

    /// Sends a changeset (`a{smv}` in GVariant serialisation) with one entry;
    /// nothing as the value resets the key.
    fn change(&self, path: &str, value: Option<zvariant::Value<'_>>) -> Result<(), BackendError> {
        let changes: HashMap<&str, Option<zvariant::Value<'_>>> = [(path, value)].into();
        // Deprecated in favour of the `zgvariant` crate, but gone only in
        // zvariant 6, and `gvdb` is built on this same support.
        #[allow(deprecated)]
        let context = zvariant::serialized::Context::new_gvariant(zvariant::NATIVE_ENDIAN, 0);
        let blob = zvariant::to_bytes(context, &changes).map_err(BackendError::new)?;
        let result = self.connection()?.call_method(
            Some(BUS_NAME),
            WRITER_PATH,
            Some(WRITER_INTERFACE),
            "Change",
            &(blob.bytes(),),
        );
        if let Err(error) = result {
            // Reconnect next time, in case the bus went away.
            *lock(&self.connection) = None;
            return Err(BackendError::new(error));
        }
        Ok(())
    }

    /// Starts the thread that forwards `Notify` signals, once.
    fn listen(&self) -> Result<(), BackendError> {
        let _startup = lock(&self.startup);
        if self.listening.load(Ordering::SeqCst) {
            return Ok(());
        }
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .path(WRITER_PATH)
            .and_then(|rule| rule.interface(WRITER_INTERFACE))
            .and_then(|rule| rule.member("Notify"))
            .map_err(BackendError::new)?
            .build();
        // Subscribed before returning, so that no later change is missed.
        let messages = MessageIterator::for_match_rule(rule, &self.connection()?, Some(256))
            .map_err(BackendError::new)?;

        let subscribers = self.subscribers.clone();
        let listening = self.listening.clone();
        std::thread::Builder::new()
            .name("dconf-notify".into())
            .spawn(move || {
                for message in messages {
                    let Ok(message) = message else { break };
                    let body = message.body();
                    let Ok((prefix, changes, _tag)) =
                        body.deserialize::<(String, Vec<String>, String)>()
                    else {
                        continue;
                    };
                    for change in changes {
                        subscribers.dispatch(&format!("{prefix}{change}"));
                    }
                }
                listening.store(false, Ordering::SeqCst);
            })
            .map_err(BackendError::new)?;
        self.listening.store(true, Ordering::SeqCst);
        Ok(())
    }

    /// Starts watching the database file, once.
    fn watch_file(&self) -> Result<(), BackendError> {
        let mut watcher = lock(&self.file_watcher);
        if watcher.is_some() {
            return Ok(());
        }
        let (Some(directory), Some(name)) = (self.database.parent(), self.database.file_name())
        else {
            return Err(BackendError("the database path names no file".into()));
        };
        // Before the first write there may be nothing to watch yet.
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(directory)
            .map_err(BackendError::new)?;

        let subscribers = self.subscribers.clone();
        let name = name.to_owned();
        let mut new = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            let Ok(event) = event else { return };
            // Our own reads are access events.
            if !event.kind.is_access() && event.paths.iter().any(|p| p.file_name() == Some(&name)) {
                subscribers.dispatch("/");
            }
        })
        .map_err(BackendError::new)?;
        // The directory, because the file is replaced rather than rewritten.
        new.watch(directory, RecursiveMode::NonRecursive)
            .map_err(BackendError::new)?;
        *watcher = Some(new);
        Ok(())
    }
}

fn read_key(database: &Path, path: &str, key: &Key) -> Result<Option<Value>, BackendError> {
    // The writer replaces the file atomically, so reopening it is enough.
    let file = match gvdb::read::File::from_file(database) {
        Ok(file) => file,
        Err(gvdb::read::Error::Io(error, _)) if error.kind() == ErrorKind::NotFound => {
            return Ok(None);
        }
        Err(error) => return Err(BackendError::new(error)),
    };
    let table = file.hash_table().map_err(BackendError::new)?;
    match table.get_value(&format!("{path}{}", key.name)) {
        Ok(value) => Ok(from_variant(key.value_type, &value)),
        Err(gvdb::read::Error::KeyNotFound(_)) => Ok(None),
        Err(error) => Err(BackendError::new(error)),
    }
}

impl SettingsBackend for DconfBackend {
    fn read(&self, schema: &Schema, key: &Key) -> Result<Option<Value>, BackendError> {
        read_key(&self.database, &schema.path, key)
    }

    fn write(&self, schema: &Schema, key: &Key, value: &Value) -> Result<(), BackendError> {
        let path = format!("{}{}", schema.path, key.name);
        self.change(&path, Some(to_variant(value)))
    }

    fn reset(&self, schema: &Schema, key: &Key) -> Result<(), BackendError> {
        self.change(&format!("{}{}", schema.path, key.name), None)
    }

    fn watch(&self, schema: &Schema, callback: ChangeCallback) -> Result<Watch, BackendError> {
        // Either source is enough, e.g. there may be no bus at all.
        let signals = self.listen();
        let file = self.watch_file();
        if let (Err(error), Err(_)) = (signals, file) {
            return Err(error);
        }

        let read = {
            let database = self.database.clone();
            let path = schema.path.clone();
            move |key: &Key| read_key(&database, &path, key).ok().flatten()
        };
        // Held until the first snapshot exists, so early events wait for it.
        // Both sources report a change; the tracker passes it on once.
        let tracker: Arc<Mutex<Option<ChangeTracker>>> = Arc::new(Mutex::new(None));
        let mut first = lock(&tracker);
        let shared = tracker.clone();
        let reread = read.clone();
        let watch = self.subscribers.add(
            schema,
            Arc::new(move |name: &str| {
                if let Some(tracker) = lock(&shared).as_mut() {
                    tracker.refresh_key(name, &reread);
                }
            }),
        );
        *first = Some(ChangeTracker::new(schema, callback, &read));
        Ok(watch)
    }
}

fn to_variant(value: &Value) -> zvariant::Value<'static> {
    match value {
        Value::Bool(v) => (*v).into(),
        Value::Int32(v) => (*v).into(),
        Value::Uint32(v) => (*v).into(),
        Value::Int64(v) => (*v).into(),
        Value::Uint64(v) => (*v).into(),
        Value::Double(v) => (*v).into(),
        Value::String(v) | Value::Color(v) => v.clone().into(),
        Value::StringArray(v) => v.clone().into(),
    }
}

fn from_variant(ty: ValueType, variant: &zvariant::Value<'_>) -> Option<Value> {
    use zvariant::Value as V;

    Some(match (ty, variant) {
        (ValueType::Bool, V::Bool(v)) => Value::Bool(*v),
        (ValueType::Int32, V::I32(v)) => Value::Int32(*v),
        (ValueType::Uint32, V::U32(v)) => Value::Uint32(*v),
        (ValueType::Int64, V::I64(v)) => Value::Int64(*v),
        (ValueType::Uint64, V::U64(v)) => Value::Uint64(*v),
        (ValueType::Double, V::F64(v)) => Value::Double(*v),
        (ValueType::String, V::Str(v)) => Value::String(v.as_str().to_owned()),
        (ValueType::Color, V::Str(v)) => Value::Color(v.as_str().to_owned()),
        (ValueType::StringArray, V::Array(array)) => Value::StringArray(
            array
                .iter()
                .map(|item| match item {
                    V::Str(v) => Some(v.as_str().to_owned()),
                    _ => None,
                })
                .collect::<Option<_>>()?,
        ),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backends::testing::samples;

    #[test]
    fn variant_conversion_round_trips() {
        for (_, value) in samples() {
            let variant = to_variant(&value);
            assert_eq!(from_variant(value.value_type(), &variant), Some(value));
        }
        assert_eq!(from_variant(ValueType::Int32, &true.into()), None);
    }

    #[test]
    fn missing_database_reads_as_unset() {
        let dir = tempfile::tempdir().unwrap();
        let backend = DconfBackend::with_bus(None, dir.path().join("user"));
        let schema = crate::backends::testing::all_types();
        assert_eq!(backend.read(&schema, &schema.keys["k-b"]).unwrap(), None);
    }

    #[test]
    fn every_type_keeps_its_gvariant_type() {
        for (name, value) in samples() {
            let expected = match name {
                "k-color" => "s",
                _ => name.trim_start_matches("k-"),
            };
            let variant = to_variant(&value);
            assert_eq!(variant.value_signature().to_string(), expected, "{name}");
        }
    }
}
