// SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
// SPDX-License-Identifier: GPL-3.0-or-later

//! The QML type `Liri.Settei/Settings`.

use core::pin::Pin;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use super::variant::{from_variant, to_variant};
use crate::backends::{self, Watch};
use crate::engine::{self, SettingsEngine};
use crate::schema;
use crate::value::{Value, ValueType};
use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QMap, QMapPair_QString_QVariant, QString, QVariant};

/// How many rejected assignments of a key are reverted in one event loop turn
const MAX_REJECTIONS: u32 = 8;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qvariant.h");
        type QVariant = cxx_qt_lib::QVariant;
    }

    unsafe extern "C++" {
        include!("settei/settei_qt.h");

        type SettingsBase;

        #[namespace = "settei_qt"]
        #[rust_name = "system_locale_name"]
        fn systemLocaleName() -> QString;

        #[namespace = "settei_qt"]
        #[rust_name = "organization_name"]
        fn organizationName() -> QString;

        #[namespace = "settei_qt"]
        #[rust_name = "application_name"]
        fn applicationName() -> QString;

        #[namespace = "settei_qt"]
        #[rust_name = "plain_variant"]
        fn plainVariant(value: &QVariant) -> QVariant;
    }

    unsafe extern "RustQt" {
        /// Every key of `schema` becomes a property of the Settings element,
        /// named in camelCase (color-scheme -> colorScheme) and holding the
        /// stored value or the localised default. Assignments are validated and
        /// stored.
        ///
        /// An enum key holds a number. Its values are in a read-only property
        /// named after the key: fill-mode has FillMode.PreserveAspectFit and so
        /// on.
        ///
        /// QML cannot declare further properties on such a type. Assignments are
        /// also reported by valueChanged(key, value), inherited from
        /// QQmlPropertyMap.
        #[qobject]
        #[qml_element]
        #[base = SettingsBase]
        #[qproperty(QString, schema, READ, WRITE = set_schema, NOTIFY)]
        // Language of summaries, descriptions and defaults, e.g. "it_IT".
        // An empty string selects the system's.
        #[qproperty(QString, locale, READ, WRITE = set_locale, NOTIFY)]
        type Settings = super::SettingsRust;

        #[cxx_name = "setSchema"]
        fn set_schema(self: Pin<&mut Settings>, schema: QString);

        #[cxx_name = "setLocale"]
        fn set_locale(self: Pin<&mut Settings>, locale: QString);

        /// The summary of a key, by key or property name. Bindings do not
        /// notice a locale change by themselves: read `locale` in them too.
        #[qinvokable]
        fn summary(self: Pin<&mut Settings>, key: &QString) -> QString;

        /// The description of a key, as `summary`
        #[qinvokable]
        fn description(self: Pin<&mut Settings>, key: &QString) -> QString;

        /// Remove the user value of a key
        #[qinvokable]
        fn reset(self: Pin<&mut Settings>, key: &QString);

        /// A value changed other than by assignment: another program, or
        /// reset().
        #[qsignal]
        #[cxx_name = "settingsChanged"]
        fn settings_changed(self: Pin<&mut Settings>);

        /// Called for assignments only; returns what the property will hold
        #[cxx_override]
        #[cxx_name = "updateValue"]
        fn update_value(self: Pin<&mut Settings>, name: &QString, input: &QVariant) -> QVariant;

        #[cxx_override]
        #[cxx_name = "componentComplete"]
        fn component_complete(self: Pin<&mut Settings>);
    }

    unsafe extern "RustQt" {
        /// Unlike an assignment, this does not call `updateValue`
        #[inherit]
        #[cxx_name = "insert"]
        fn insert_property(self: Pin<&mut Settings>, name: &QString, value: &QVariant);

        #[inherit]
        #[cxx_name = "value"]
        fn property_value(self: &Settings, name: &QString) -> QVariant;

        #[inherit]
        #[cxx_name = "hasMember"]
        fn has_member(self: &Settings, name: &QString) -> bool;

        #[inherit]
        fn warn(self: &Settings, message: &QString);
    }

    impl cxx_qt::Threading for Settings {}
}

/// The property of a key
#[derive(Clone)]
struct Property {
    name: QString,
    value_type: ValueType,
    /// A string key with an `<enum>`, which QML sees as its number
    is_enum: bool,
}

pub struct SettingsRust {
    schema: QString,
    locale: QString,
    /// Dropped before the engine, which unsubscribes
    watch: Option<Watch>,
    /// Created on demand, as summary() may be called before the schema is bound
    engine: Option<SettingsEngine>,
    engine_failed: bool,
    /// By key name
    properties: HashMap<String, Property>,
    /// Names of the properties holding the values of an enum
    enums: HashSet<String>,
    /// By key name, in this event loop turn
    rejections: HashMap<String, u32>,
}

impl Default for SettingsRust {
    fn default() -> Self {
        Self {
            schema: QString::default(),
            locale: system_locale(),
            watch: None,
            engine: None,
            engine_failed: false,
            properties: HashMap::new(),
            enums: HashSet::new(),
            rejections: HashMap::new(),
        }
    }
}

/// The locale the environment asks for, or else Qt's
fn system_locale() -> QString {
    engine::system_locale()
        .map_or_else(qobject::system_locale_name, |locale| QString::from(&locale))
}

impl qobject::Settings {
    fn set_schema(mut self: Pin<&mut Self>, schema: QString) {
        if self.rust().schema == schema {
            return;
        }
        // Properties cannot be removed from a QQmlPropertyMap
        if !self.rust().schema.is_empty() {
            self.warning("schema can only be set once");
            return;
        }
        self.as_mut().rust_mut().schema = schema;

        // Now rather than on completion, so that bindings find the properties
        self.as_mut().create_properties();
        self.schema_changed();
    }

    fn set_locale(mut self: Pin<&mut Self>, locale: QString) {
        let effective = if locale.is_empty() {
            system_locale()
        } else {
            locale
        };
        if self.rust().locale == effective {
            return;
        }
        let name = effective.to_string();
        self.as_mut().rust_mut().locale = effective;

        if let Some(engine) = &mut self.as_mut().rust_mut().engine {
            engine.set_locale(Some(&name));
        }
        // Keys without a user value now have a different default
        let keys: Vec<String> = self.rust().properties.keys().cloned().collect();
        for key in keys {
            self.as_mut().refresh(&key);
        }
        self.locale_changed();
    }

    fn summary(mut self: Pin<&mut Self>, key: &QString) -> QString {
        let Some(key) = self.as_mut().resolve_key(key) else {
            return QString::default();
        };
        let engine = self.rust().engine.as_ref();
        let text = engine.and_then(|engine| engine.summary(&key).ok().flatten());
        QString::from(text.unwrap_or_default())
    }

    fn description(mut self: Pin<&mut Self>, key: &QString) -> QString {
        let Some(key) = self.as_mut().resolve_key(key) else {
            return QString::default();
        };
        let engine = self.rust().engine.as_ref();
        let text = engine.and_then(|engine| engine.description(&key).ok().flatten());
        QString::from(text.unwrap_or_default())
    }

    fn reset(mut self: Pin<&mut Self>, key: &QString) {
        let Some(key) = self.as_mut().resolve_key(key) else {
            return;
        };
        match self.rust().engine.as_ref().map(|engine| engine.reset(&key)) {
            Some(Err(error)) => self.warning(&format!("could not reset {key}: {error}")),
            // Do not wait for the backend's notification
            _ => self.apply_external_change(&key),
        }
    }

    fn component_complete(self: Pin<&mut Self>) {
        if self.rust().schema.is_empty() {
            self.warning("no schema set");
        }
    }

    fn update_value(mut self: Pin<&mut Self>, name: &QString, input: &QVariant) -> QVariant {
        let property_name = name.to_string();
        if self.rust().enums.contains(&property_name) {
            self.warning(&format!("{property_name} is read-only"));
            return self.property_value(name);
        }
        let Some((key, property)) = self.property_of(&property_name) else {
            return input.clone();
        };

        match self.store(&key, &property, input) {
            Ok(()) => return self.read(&key).unwrap_or_default(),
            Err(problem) => {
                self.warning(&format!("could not save {property_name}: {problem}"));
            }
        }

        // Reverting notifies a change. A handler that answers it with another
        // invalid value would recurse for ever, so eventually let it have its
        // way: assigning what the property already holds notifies nothing.
        if !self.rust().rejections.contains_key(&key) {
            let key = key.clone();
            let thread = self.qt_thread();
            // It only fails if the object is gone, and its counts with it
            let _ = thread.queue(move |mut settings| {
                settings.as_mut().rust_mut().rejections.remove(&key);
            });
        }
        let rejections = {
            let mut rust = self.as_mut().rust_mut();
            let count = rust.rejections.entry(key.clone()).or_default();
            *count += 1;
            *count
        };
        if rejections > MAX_REJECTIONS {
            input.clone()
        } else {
            self.read(&key).unwrap_or_default()
        }
    }

    fn warning(&self, message: &str) {
        self.warn(&QString::from(message));
    }

    /// Opens the schema, if it is known by now
    fn ensure_engine(mut self: Pin<&mut Self>) -> bool {
        if self.rust().engine.is_some() {
            return true;
        }
        if self.rust().schema.is_empty() || self.rust().engine_failed {
            return false;
        }

        // The Windows registry is organised by these
        backends::set_application(
            &qobject::organization_name().to_string(),
            &qobject::application_name().to_string(),
        );
        let schema = self.rust().schema.to_string();
        let locale = self.rust().locale.to_string();
        match SettingsEngine::new(&schema, Some(&locale)) {
            Ok(engine) => {
                self.as_mut().rust_mut().engine = Some(engine);
                true
            }
            Err(error) => {
                self.as_mut().rust_mut().engine_failed = true;
                self.warning(&error.to_string());
                false
            }
        }
    }

    /// The key for a key or property name; warns if there is none
    fn resolve_key(mut self: Pin<&mut Self>, name: &QString) -> Option<String> {
        if !self.as_mut().ensure_engine() {
            return None;
        }
        let name = name.to_string();
        let engine = self.rust().engine.as_ref()?;
        let key = engine.schema().find_key(&name).map(|key| key.name.clone());
        if key.is_none() {
            let schema = self.rust().schema.to_string();
            self.warning(&format!("schema {schema} has no key {name}"));
        }
        key
    }

    fn property_of(&self, name: &str) -> Option<(String, Property)> {
        let engine = self.rust().engine.as_ref()?;
        let key = &engine.schema().find_key(name)?.name;
        let property = self.rust().properties.get(key)?;
        Some((key.clone(), property.clone()))
    }

    fn create_properties(mut self: Pin<&mut Self>) {
        if !self.as_mut().ensure_engine() {
            return;
        }

        // Listen before loading, so that no change can slip in between
        self.as_mut().watch();

        let Some(engine) = &self.rust().engine else {
            return;
        };
        let keys: Vec<schema::Key> = engine.schema().keys.values().cloned().collect();
        for key in keys {
            let name = schema::qml_name_for_key(&key.name);
            let property = Property {
                name: QString::from(&name),
                value_type: key.value_type,
                is_enum: key.enum_id.is_some(),
            };

            // A key must not hide a member of this type
            if self.has_member(&property.name) {
                self.warning(&format!(
                    "key {} is not available: Settings already has a member {name}",
                    key.name
                ));
                continue;
            }

            self.as_mut()
                .rust_mut()
                .properties
                .insert(key.name.clone(), property.clone());

            // Before the key's own property, so that its bindings find them
            if property.is_enum {
                let type_name = schema::pascal_name(&key.name);
                let mut values = QMap::<QMapPair_QString_QVariant>::default();
                for (nick, number) in key.enum_members() {
                    values.insert(
                        QString::from(&schema::pascal_name(nick)),
                        QVariant::from(&number),
                    );
                }
                self.as_mut().rust_mut().enums.insert(type_name.clone());
                self.as_mut()
                    .insert_property(&QString::from(&type_name), &QVariant::from(&values));
            }

            let value = self.read(&key.name).unwrap_or_default();
            self.as_mut().insert_property(&property.name, &value);
        }
    }

    /// Follows changes of the stored values, which backends report from their
    /// own threads
    fn watch(mut self: Pin<&mut Self>) {
        let thread = Mutex::new(self.qt_thread());
        let Some(engine) = &self.rust().engine else {
            return;
        };
        let watch = engine.watch(Arc::new(move |key: &str| {
            let key = key.to_owned();
            let thread = thread.lock().unwrap_or_else(PoisonError::into_inner);
            // It only fails if the object is gone
            let _ = thread.queue(move |settings| settings.apply_external_change(&key));
        }));
        match watch {
            Ok(watch) => self.as_mut().rust_mut().watch = Some(watch),
            Err(error) => self.warning(&format!("external changes will not be seen: {error}")),
        }
    }

    /// The stored value or default, as QML will hold it
    fn read(&self, key: &str) -> Option<QVariant> {
        let engine = self.rust().engine.as_ref()?;
        let value = engine.get(key).and_then(|value| {
            let number = match &value {
                Value::String(nick) => engine
                    .key(key)?
                    .enum_members()
                    .find(|(member, _)| member == nick)
                    .map(|(_, number)| number),
                _ => None,
            };
            Ok(number.map_or(value, Value::Int32))
        });
        match value {
            Ok(value) => Some(to_variant(&value)),
            Err(error) => {
                self.warning(&format!("could not read {key}: {error}"));
                None
            }
        }
    }

    /// Validates an assigned value and stores it
    fn store(&self, key: &str, property: &Property, input: &QVariant) -> Result<(), String> {
        let Some(engine) = &self.rust().engine else {
            return Err("no schema set".to_owned());
        };
        let value = if property.is_enum {
            let number = from_variant(ValueType::Int32, "enum", input)?;
            let definition = engine.key(key).map_err(|error| error.to_string())?;
            definition
                .enum_members()
                .find(|(_, member)| number == Value::Int32(*member))
                .map(|(nick, _)| Value::String(nick.to_owned()))
                .ok_or_else(|| format!("{number} is not a value of {}", schema::pascal_name(key)))?
        } else {
            from_variant(property.value_type, property.value_type.name(), input)?
        };
        engine.set(key, &value).map_err(|error| error.to_string())
    }

    /// Updates the property from the store; true if it changed
    fn refresh(mut self: Pin<&mut Self>, key: &str) -> bool {
        let Some(property) = self.rust().properties.get(key) else {
            return false;
        };
        let name = property.name.clone();
        let Some(next) = self.read(key) else {
            return false;
        };
        if self.property_value(&name) == next {
            return false;
        }
        self.as_mut().insert_property(&name, &next);
        true
    }

    fn apply_external_change(mut self: Pin<&mut Self>, key: &str) {
        if self.as_mut().refresh(key) {
            self.settings_changed();
        }
    }
}
