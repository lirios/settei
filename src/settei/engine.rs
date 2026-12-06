// SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
// SPDX-License-Identifier: GPL-3.0-or-later

//! The runtime: finds compiled schemas and gives typed, validated, localised
//! access to their keys through a storage backend.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use crate::backends::{BackendError, ChangeCallback, SettingsBackend, Watch, default_backend};
use crate::schema::{COMPILED_FILE_NAME, CompiledSchemas, Key, MAGIC, Schema, normalize_locale};
use crate::value::Value;

/// Schemas from `examples/qmlapp/schemas` at build time: the lowest priority fallback.
const EMBEDDED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/settei-schemas.compiled"));

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("unknown schema '{0}'")]
    UnknownSchema(String),
    #[error("schema '{schema}' has no key '{key}'")]
    UnknownKey { schema: String, key: String },
    #[error("invalid value for key '{key}': {message}")]
    InvalidValue { key: String, message: String },
    #[error(transparent)]
    Backend(#[from] BackendError),
}

pub fn embedded_schemas() -> CompiledSchemas {
    CompiledSchemas::from_bytes(EMBEDDED).expect("build.rs wrote the embedded schemas")
}

/// Directories searched for `settei-schemas.compiled`, highest priority first:
/// `SETTEI_SCHEMA_DIR`, then the user's and the system's data directories.
pub fn schema_search_dirs() -> Vec<PathBuf> {
    let paths = |name: &str| -> Vec<PathBuf> {
        std::env::var_os(name)
            .map(|v| {
                std::env::split_paths(&v)
                    .filter(|p| !p.as_os_str().is_empty())
                    .collect()
            })
            .unwrap_or_default()
    };
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from);

    let mut data_dirs: Vec<PathBuf> = Vec::new();
    if cfg!(windows) {
        data_dirs.extend(var("LOCALAPPDATA"));
        data_dirs.extend(var("PROGRAMDATA"));
        data_dirs.extend(std::env::current_exe().ok().and_then(|exe| {
            exe.parent()
                .and_then(|bin| bin.parent())
                .map(|prefix| prefix.join("share"))
        }));
    } else if cfg!(target_os = "macos") {
        data_dirs.extend(var("HOME").map(|home| home.join("Library/Application Support")));
        data_dirs.extend(
            [
                "/Library/Application Support",
                "/opt/homebrew/share",
                "/usr/local/share",
            ]
            .map(PathBuf::from),
        );
    } else {
        data_dirs.extend(
            var("XDG_DATA_HOME")
                .filter(|p| p.is_absolute())
                .or_else(|| var("HOME").map(|home| home.join(".local/share"))),
        );
        let system = paths("XDG_DATA_DIRS");
        if system.is_empty() {
            data_dirs.extend(["/usr/local/share", "/usr/share"].map(PathBuf::from));
        } else {
            data_dirs.extend(system);
        }
    }

    let mut dirs = paths("SETTEI_SCHEMA_DIR");
    dirs.extend(
        data_dirs
            .into_iter()
            .map(|dir| dir.join("settei").join("schemas")),
    );
    dirs
}

/// The embedded schemas overlaid with every compiled file in `dirs` (highest
/// priority first). Files without our header are ignored.
pub fn load_schemas_from(dirs: &[PathBuf]) -> CompiledSchemas {
    let mut all = embedded_schemas();
    for dir in dirs.iter().rev() {
        let file = dir.join(COMPILED_FILE_NAME);
        let Ok(data) = std::fs::read(&file) else {
            continue;
        };
        if !data.starts_with(MAGIC) {
            continue;
        }
        match CompiledSchemas::from_bytes(&data) {
            Ok(compiled) => all.schemas.extend(compiled.schemas),
            Err(error) => eprintln!("settei: ignoring {}: {error}", file.display()),
        }
    }
    all
}

/// The process-wide schema set, loaded on first use.
pub fn global_schemas() -> &'static CompiledSchemas {
    static SCHEMAS: OnceLock<CompiledSchemas> = OnceLock::new();
    SCHEMAS.get_or_init(|| load_schemas_from(&schema_search_dirs()))
}

/// The message locale from `LC_ALL`, `LC_MESSAGES` or `LANG`.
pub fn system_locale() -> Option<String> {
    let value = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|name| std::env::var(name).ok().filter(|v| !v.is_empty()))?;
    // "C" is an explicit choice of no translation, not a missing setting.
    Some(normalize_locale(&value).unwrap_or_else(|| "C".to_owned()))
}

/// Access to one schema.
pub struct SettingsEngine {
    schema: Schema,
    locale: Option<String>,
    backend: Arc<dyn SettingsBackend>,
}

impl SettingsEngine {
    /// Opens `schema_id` with the platform backend.
    pub fn new(schema_id: &str, locale: Option<&str>) -> Result<Self, EngineError> {
        Self::with_backend(global_schemas(), schema_id, locale, default_backend())
    }

    pub fn with_backend(
        schemas: &CompiledSchemas,
        schema_id: &str,
        locale: Option<&str>,
        backend: Arc<dyn SettingsBackend>,
    ) -> Result<Self, EngineError> {
        let schema = schemas
            .schemas
            .get(schema_id)
            .ok_or_else(|| EngineError::UnknownSchema(schema_id.to_owned()))?
            .clone();
        Ok(Self {
            schema,
            locale: locale.and_then(normalize_locale),
            backend,
        })
    }

    pub fn schema(&self) -> &Schema {
        &self.schema
    }

    pub fn locale(&self) -> Option<&str> {
        self.locale.as_deref()
    }

    pub fn set_locale(&mut self, locale: Option<&str>) {
        self.locale = locale.and_then(normalize_locale);
    }

    /// Looks up a key by its exact name.
    pub fn key(&self, name: &str) -> Result<&Key, EngineError> {
        self.schema
            .keys
            .get(name)
            .ok_or_else(|| EngineError::UnknownKey {
                schema: self.schema.id.clone(),
                key: name.to_owned(),
            })
    }

    /// The user's value if there is a valid one.
    pub fn user_value(&self, name: &str) -> Result<Option<Value>, EngineError> {
        let key = self.key(name)?;
        Ok(self
            .backend
            .read(&self.schema, key)?
            .filter(|value| key.validate(value).is_ok()))
    }

    /// The user's value, or the default for the current locale. An
    /// unreadable or invalid stored value falls back to the default.
    pub fn get(&self, name: &str) -> Result<Value, EngineError> {
        let stored = match self.user_value(name) {
            Err(EngineError::Backend(error)) => {
                eprintln!("settei: {error}; using the default of '{name}'");
                None
            }
            other => other?,
        };
        match stored {
            Some(value) => Ok(value),
            None => Ok(self.key(name)?.default_for(self.locale()).clone()),
        }
    }

    /// Validates against type, range and choices, then stores.
    pub fn set(&self, name: &str, value: &Value) -> Result<(), EngineError> {
        let key = self.key(name)?;
        key.validate(value)
            .map_err(|message| EngineError::InvalidValue {
                key: name.to_owned(),
                message,
            })?;
        self.backend.write(&self.schema, key, value)?;
        Ok(())
    }

    pub fn reset(&self, name: &str) -> Result<(), EngineError> {
        self.backend.reset(&self.schema, self.key(name)?)?;
        Ok(())
    }

    pub fn summary(&self, name: &str) -> Result<Option<&str>, EngineError> {
        Ok(self.key(name)?.summary.resolve(self.locale()))
    }

    pub fn description(&self, name: &str) -> Result<Option<&str>, EngineError> {
        Ok(self.key(name)?.description.resolve(self.locale()))
    }

    /// Reports changes to stored values until the returned guard is dropped.
    pub fn watch(&self, callback: ChangeCallback) -> Result<Watch, EngineError> {
        Ok(self.backend.watch(&self.schema, callback)?)
    }
}
