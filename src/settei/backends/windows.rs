// SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
// SPDX-License-Identifier: GPL-3.0-or-later

//! Windows backend: values under the keys `QSettings` uses on Windows, with the
//! schema path as a subkey. For organization `O` and application `A`, in order:
//!
//! 1. `HKCU\Software\O\A`
//! 2. `HKCU\Software\O\OrganizationDefaults`
//! 3. `HKLM\Software\O\A`
//! 4. `HKLM\Software\O\OrganizationDefaults`
//!
//! Reads take the first value found; writes, resets and change notifications
//! use the first key only. Without an organization (name or domain) nothing can
//! be stored, as with `QSettings`. Without an application name, keys 1 and 3
//! are skipped.
//!
//! `bool`, `int` and `uint` are `REG_DWORD`; `string` and `color` are `REG_SZ`;
//! `stringlist` is `REG_MULTI_SZ`; `int64`, `uint64` and `double` are decimal
//! `REG_SZ`. `REG_MULTI_SZ` cannot represent an empty string inside a list, so
//! writing one is an error.
//!
//! The value mapping is platform independent so that it is tested everywhere;
//! only the registry access is Windows specific.

use crate::backends::Application;
use crate::schema::Schema;
use crate::value::{Value, ValueType};

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RegData {
    Dword(u32),
    Sz(String),
    MultiSz(Vec<String>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Hive {
    CurrentUser,
    LocalMachine,
}

/// The registry keys that hold a schema's values, highest priority first.
/// Empty if there is no organization.
pub(crate) fn registry_locations(app: &Application, schema: &Schema) -> Vec<(Hive, String)> {
    if app.organization.is_empty() {
        return Vec::new();
    }
    let prefix = format!(r"Software\{}", app.organization);
    let mut bases = Vec::new();
    if !app.name.is_empty() {
        bases.push(format!(r"{prefix}\{}", app.name));
    }
    bases.push(format!(r"{prefix}\OrganizationDefaults"));

    let relative = schema.path.trim_matches('/').replace('/', "\\");
    let mut locations = Vec::new();
    for hive in [Hive::CurrentUser, Hive::LocalMachine] {
        for base in &bases {
            let path = if relative.is_empty() {
                base.clone()
            } else {
                format!(r"{base}\{relative}")
            };
            locations.push((hive, path));
        }
    }
    locations
}

pub(crate) fn encode(value: &Value) -> Result<RegData, String> {
    Ok(match value {
        Value::Bool(v) => RegData::Dword(u32::from(*v)),
        Value::Int32(v) => RegData::Dword(u32::from_ne_bytes(v.to_ne_bytes())),
        Value::Uint32(v) => RegData::Dword(*v),
        Value::Int64(v) => RegData::Sz(v.to_string()),
        Value::Uint64(v) => RegData::Sz(v.to_string()),
        Value::Double(v) => RegData::Sz(v.to_string()),
        Value::String(v) | Value::Color(v) => RegData::Sz(v.clone()),
        Value::StringArray(v) => {
            if v.iter().any(String::is_empty) {
                return Err("the registry cannot store empty strings in a list".into());
            }
            RegData::MultiSz(v.clone())
        }
    })
}

pub(crate) fn decode(ty: ValueType, data: RegData) -> Option<Value> {
    Some(match (ty, data) {
        (ValueType::Bool, RegData::Dword(v)) => Value::Bool(v != 0),
        (ValueType::Int32, RegData::Dword(v)) => Value::Int32(i32::from_ne_bytes(v.to_ne_bytes())),
        (ValueType::Uint32, RegData::Dword(v)) => Value::Uint32(v),
        (ValueType::Int64, RegData::Sz(v)) => Value::Int64(v.parse().ok()?),
        (ValueType::Uint64, RegData::Sz(v)) => Value::Uint64(v.parse().ok()?),
        (ValueType::Double, RegData::Sz(v)) => {
            Value::Double(v.parse().ok().filter(|d: &f64| d.is_finite())?)
        }
        (ValueType::String, RegData::Sz(v)) => Value::String(v),
        (ValueType::Color, RegData::Sz(v)) => Value::Color(v),
        (ValueType::StringArray, RegData::MultiSz(v)) => Value::StringArray(v),
        _ => return None,
    })
}

/// Splits `REG_MULTI_SZ` data: NUL terminated strings ending with an empty one.
pub(crate) fn split_multi_sz(words: &[u16]) -> Vec<String> {
    words
        .split(|&w| w == 0)
        .take_while(|part| !part.is_empty())
        .map(String::from_utf16_lossy)
        .collect()
}

#[cfg(windows)]
pub use registry::WindowsBackend;

#[cfg(windows)]
mod registry {
    use std::io;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::sync::Arc;
    use std::sync::mpsc;

    use windows_sys::Win32::Foundation::{ERROR_SUCCESS, HANDLE, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Registry::{
        REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_CHANGE_NAME, RegNotifyChangeKeyValue,
    };
    use windows_sys::Win32::System::Threading::{
        CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects,
    };
    use winreg::RegKey;
    use winreg::enums::{
        HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_NOTIFY, KEY_QUERY_VALUE, KEY_SET_VALUE, RegType,
    };
    use winreg::types::ToRegValue;

    use super::{Hive, RegData, decode, encode, registry_locations, split_multi_sz};
    use crate::backends::{
        Application, BackendError, ChangeCallback, ChangeTracker, SettingsBackend, Watch,
    };
    use crate::schema::{Key, Schema};
    use crate::value::Value;

    type Locations = Vec<(Hive, String)>;

    pub struct WindowsBackend {
        application: Application,
    }

    impl WindowsBackend {
        pub fn new(application: Application) -> Self {
            Self { application }
        }

        fn locations(&self, schema: &Schema) -> Locations {
            registry_locations(&self.application, schema)
        }

        /// The key that is written, which is always below `HKEY_CURRENT_USER`.
        fn writable(&self, schema: &Schema) -> Result<String, BackendError> {
            self.locations(schema)
                .into_iter()
                .next()
                .map(|(_, path)| path)
                .ok_or_else(|| {
                    BackendError::new(
                        "no organization name: set QCoreApplication::organizationName() \
                         or organizationDomain()",
                    )
                })
        }
    }

    fn root(hive: Hive) -> RegKey {
        RegKey::predef(match hive {
            Hive::CurrentUser => HKEY_CURRENT_USER,
            Hive::LocalMachine => HKEY_LOCAL_MACHINE,
        })
    }

    /// The first value found in `locations`, as `QSettings` does.
    fn read_value(locations: &Locations, key: &Key) -> io::Result<Option<Value>> {
        for (hive, path) in locations {
            if let Some(value) = read_one(*hive, path, key)? {
                return Ok(Some(value));
            }
        }
        Ok(None)
    }

    fn read_one(hive: Hive, path: &str, key: &Key) -> io::Result<Option<Value>> {
        let root = root(hive);
        let raw = root
            .open_subkey_with_flags(path, KEY_QUERY_VALUE)
            .and_then(|k| k.get_raw_value(&key.name));
        let raw = match raw {
            Ok(raw) => raw,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let words: Vec<u16> = raw
            .bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        let data = match raw.vtype {
            RegType::REG_DWORD => match <[u8; 4]>::try_from(&raw.bytes[..]) {
                Ok(bytes) => RegData::Dword(u32::from_le_bytes(bytes)),
                Err(_) => return Ok(None),
            },
            RegType::REG_SZ => {
                let end = words.iter().position(|&w| w == 0).unwrap_or(words.len());
                RegData::Sz(String::from_utf16_lossy(&words[..end]))
            }
            RegType::REG_MULTI_SZ => RegData::MultiSz(split_multi_sz(&words)),
            _ => return Ok(None),
        };
        Ok(decode(key.value_type, data))
    }

    impl SettingsBackend for WindowsBackend {
        fn read(&self, schema: &Schema, key: &Key) -> Result<Option<Value>, BackendError> {
            read_value(&self.locations(schema), key).map_err(BackendError::new)
        }

        fn write(&self, schema: &Schema, key: &Key, value: &Value) -> Result<(), BackendError> {
            let data = encode(value).map_err(BackendError::new)?;
            let (subkey, _) = RegKey::predef(HKEY_CURRENT_USER)
                .create_subkey(self.writable(schema)?)
                .map_err(BackendError::new)?;
            let raw = match &data {
                RegData::Dword(v) => v.to_reg_value(),
                RegData::Sz(v) => v.to_reg_value(),
                RegData::MultiSz(v) => v.to_reg_value(),
            };
            subkey
                .set_raw_value(&key.name, &raw)
                .map_err(BackendError::new)
        }

        fn reset(&self, schema: &Schema, key: &Key) -> Result<(), BackendError> {
            let result = RegKey::predef(HKEY_CURRENT_USER)
                .open_subkey_with_flags(self.writable(schema)?, KEY_SET_VALUE)
                .and_then(|k| k.delete_value(&key.name));
            match result {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(BackendError::new(e)),
                _ => Ok(()),
            }
        }

        fn watch(&self, schema: &Schema, callback: ChangeCallback) -> Result<Watch, BackendError> {
            let path = self.writable(schema)?;
            let locations = self.locations(schema);
            // Notifications need an existing key.
            RegKey::predef(HKEY_CURRENT_USER)
                .create_subkey(&path)
                .map_err(BackendError::new)?;
            let key = RegKey::predef(HKEY_CURRENT_USER)
                .open_subkey_with_flags(&path, KEY_NOTIFY)
                .map_err(BackendError::new)?;

            let stop = Arc::new(event(true)?);
            let changed = event(false)?;
            let stop_waiter = stop.clone();
            let schema = schema.clone();
            let (ready_sender, ready) = mpsc::channel();

            // The registration belongs to the thread that makes it, so the
            // watching thread arms it itself.
            std::thread::Builder::new()
                .name("registry-notify".into())
                .spawn(move || {
                    if let Err(error) = arm(&key, &changed) {
                        let _ = ready_sender.send(Err(error));
                        return;
                    }
                    let read = |k: &Key| read_value(&locations, k).ok().flatten();
                    let mut tracker = ChangeTracker::new(&schema, callback, read);
                    let _ = ready_sender.send(Ok(()));
                    let handles: [HANDLE; 2] = [
                        stop_waiter.as_raw_handle() as HANDLE,
                        changed.as_raw_handle() as HANDLE,
                    ];
                    loop {
                        // SAFETY: both handles are owned and open for the loop.
                        let signalled =
                            unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) };
                        if signalled != WAIT_OBJECT_0 + 1 {
                            break; // stop requested, or the wait failed
                        }
                        // Re-arm before reading so that nothing is missed.
                        if arm(&key, &changed).is_err() {
                            break;
                        }
                        tracker.refresh(read);
                    }
                })
                .map_err(BackendError::new)?;

            ready.recv().map_err(BackendError::new)??;
            Ok(Watch::new(StopOnDrop(stop)))
        }
    }

    struct StopOnDrop(Arc<OwnedHandle>);

    impl Drop for StopOnDrop {
        fn drop(&mut self) {
            // SAFETY: the event handle is open while the Arc is alive.
            unsafe { SetEvent(self.0.as_raw_handle() as HANDLE) };
        }
    }

    fn event(manual_reset: bool) -> Result<OwnedHandle, BackendError> {
        // SAFETY: no attributes and no name; the result is checked.
        let handle = unsafe {
            CreateEventW(
                std::ptr::null(),
                i32::from(manual_reset),
                0,
                std::ptr::null(),
            )
        };
        if handle.is_null() {
            return Err(BackendError::new(io::Error::last_os_error()));
        }
        // SAFETY: a freshly created handle that nothing else owns.
        Ok(unsafe { OwnedHandle::from_raw_handle(handle as _) })
    }

    fn arm(key: &RegKey, changed: &OwnedHandle) -> Result<(), BackendError> {
        // SAFETY: both handles are open; asynchronous mode signals the event.
        let status = unsafe {
            RegNotifyChangeKeyValue(
                key.raw_handle(),
                0,
                REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_CHANGE_NAME,
                changed.as_raw_handle() as HANDLE,
                1,
            )
        };
        if status == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(BackendError::new(io::Error::from_raw_os_error(
                status as i32,
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backends::testing::{all_types, samples};

    #[test]
    fn values_round_trip_through_registry_types() {
        for (_, value) in samples() {
            let data = encode(&value).unwrap();
            assert_eq!(decode(value.value_type(), data), Some(value));
        }
        assert_eq!(encode(&Value::Int32(-1)), Ok(RegData::Dword(u32::MAX)));
        assert!(encode(&Value::StringArray(vec![String::new()])).is_err());
        assert_eq!(decode(ValueType::Bool, RegData::Sz("1".into())), None);
    }

    #[test]
    fn maps_schema_paths_to_registry_keys() {
        let app = |organization: &str, name: &str| Application {
            organization: organization.into(),
            name: name.into(),
        };
        let locations = |app: &Application| {
            registry_locations(app, &all_types())
                .into_iter()
                .map(|(hive, path)| (hive == Hive::CurrentUser, path))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            locations(&app("Liri", "Files")),
            [
                (true, r"Software\Liri\Files\org\test\types".to_owned()),
                (
                    true,
                    r"Software\Liri\OrganizationDefaults\org\test\types".to_owned()
                ),
                (false, r"Software\Liri\Files\org\test\types".to_owned()),
                (
                    false,
                    r"Software\Liri\OrganizationDefaults\org\test\types".to_owned()
                ),
            ]
        );
        // No application name: only the organization's defaults.
        assert_eq!(locations(&app("Liri", "")).len(), 2);
        // No organization: nowhere to store anything.
        assert!(locations(&app("", "Files")).is_empty());
    }

    #[test]
    fn splits_multi_strings() {
        let words = |s: &str| s.encode_utf16().collect::<Vec<_>>();
        assert_eq!(split_multi_sz(&words("a\0bc\0\0")), ["a", "bc"]);
        assert!(split_multi_sz(&words("\0\0")).is_empty());
        assert!(split_multi_sz(&words("\0")).is_empty());
        assert!(split_multi_sz(&[]).is_empty());
    }

    #[test]
    fn every_type_keeps_its_registry_type() {
        for (name, value) in samples() {
            let data = encode(&value).unwrap();
            let native = match name {
                "k-b" | "k-i" | "k-u" => matches!(data, RegData::Dword(_)),
                "k-as" => matches!(data, RegData::MultiSz(_)),
                _ => matches!(data, RegData::Sz(_)),
            };
            assert!(native, "{name}: {data:?}");
        }
    }
}
