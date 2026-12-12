// SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
// SPDX-License-Identifier: GPL-3.0-or-later

//! `.settei.xml` / `.settei.override` parsing, validation, localisation and
//! the compiled `settei-schemas.compiled` representation.
//!
//! This module is also compiled into `build.rs`.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use quick_xml::events::Event;
use serde::{Deserialize, Serialize};

use crate::value::{Value, ValueType, is_color};

/// Header of a compiled schema file.
pub const MAGIC: &[u8; 8] = b"SETTEI01";
pub const SCHEMA_SUFFIX: &str = ".settei.xml";
pub const OVERRIDE_SUFFIX: &str = ".settei.override";
pub const COMPILED_FILE_NAME: &str = "settei-schemas.compiled";

/// Upper bound on the memory a compiled file may ask the decoder to allocate.
const DECODE_LIMIT: usize = 64 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum SchemaError {
    #[error("{}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
    #[error("{}: {message}", path.display())]
    Invalid { path: PathBuf, message: String },
    #[error("not a compiled schema file (missing SETTEI01 header)")]
    BadMagic,
    #[error("corrupt compiled schema data: {0}")]
    Decode(String),
    #[error("failed to encode schemas: {0}")]
    Encode(String),
    #[error(
        "refusing to overwrite {}: it was not written by settei-compile-schemas",
        .0.display()
    )]
    ForeignFile(PathBuf),
}

fn io_error(path: &Path) -> impl FnOnce(io::Error) -> SchemaError + '_ {
    move |source| SchemaError::Io {
        path: path.to_owned(),
        source,
    }
}

/// Lower-cases a locale and uses `-` as separator, dropping the encoding:
/// `it_IT.UTF-8` becomes `it-it`. `C`, `POSIX` and empty mean "no locale".
pub fn normalize_locale(locale: &str) -> Option<String> {
    let locale = locale.trim();
    let (head, modifier) = match locale.split_once('@') {
        Some((head, modifier)) => (head, Some(modifier)),
        None => (locale, None),
    };
    let head = head.split('.').next().unwrap_or_default();
    if head.is_empty() || head.eq_ignore_ascii_case("c") || head.eq_ignore_ascii_case("posix") {
        return None;
    }
    let mut out = head.replace('_', "-").to_lowercase();
    if let Some(modifier) = modifier.filter(|m| !m.is_empty()) {
        out.push('@');
        out.push_str(&modifier.to_lowercase());
    }
    Some(out)
}

/// Tags to try for a locale, most specific first: exact, then base language.
/// A locale with an `@modifier` tries the modified forms before the plain ones.
fn locale_candidates(locale: &str) -> Vec<String> {
    let Some(normalized) = normalize_locale(locale) else {
        return Vec::new();
    };
    let (head, modifier) = match normalized.split_once('@') {
        Some((head, modifier)) => (head, Some(modifier)),
        None => (normalized.as_str(), None),
    };
    let base = head.split('-').next().unwrap_or(head);
    let mut candidates = Vec::new();
    if let Some(modifier) = modifier {
        candidates.push(format!("{head}@{modifier}"));
        candidates.push(format!("{base}@{modifier}"));
    }
    candidates.push(head.to_owned());
    candidates.push(base.to_owned());
    candidates.dedup();
    candidates
}

fn lookup_locale<'a, T>(map: &'a BTreeMap<String, T>, locale: Option<&str>) -> Option<&'a T> {
    locale_candidates(locale?)
        .iter()
        .find_map(|tag| map.get(tag))
}

/// The QML name of an enum key's type or of an enum value: `fill-mode` becomes
/// `FillMode`.
pub fn pascal_name(name: &str) -> String {
    let mut out = qml_name_for_key(name);
    if let Some(first) = out.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    out
}

/// The QML property name for a key: `color-scheme` becomes `colorScheme`.
pub fn qml_name_for_key(key: &str) -> String {
    let mut out = String::with_capacity(key.len());
    let mut upper = false;
    for c in key.chars() {
        if c == '-' {
            upper = true;
        } else if upper {
            out.extend(c.to_uppercase());
            upper = false;
        } else {
            out.push(c);
        }
    }
    out
}

/// A string with optional translations keyed by normalised `xml:lang`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LocalizedText {
    pub untagged: Option<String>,
    pub translations: BTreeMap<String, String>,
}

impl LocalizedText {
    pub fn resolve(&self, locale: Option<&str>) -> Option<&str> {
        lookup_locale(&self.translations, locale)
            .or(self.untagged.as_ref())
            .map(String::as_str)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Key {
    pub name: String,
    pub value_type: ValueType,
    pub default: Value,
    pub localized_defaults: BTreeMap<String, Value>,
    pub summary: LocalizedText,
    pub description: LocalizedText,
    pub minimum: Option<Value>,
    pub maximum: Option<Value>,
    /// Allowed strings, from `<choices>` or the key's `<enum>`.
    pub choices: Option<Vec<String>>,
    pub enum_id: Option<String>,
    /// The numbers of an enum key's nicks, in the order of `choices`.
    pub enum_values: Vec<i32>,
}

impl Key {
    pub fn default_for(&self, locale: Option<&str>) -> &Value {
        lookup_locale(&self.localized_defaults, locale).unwrap_or(&self.default)
    }

    /// The `(nick, number)` pairs of an enum key; none for other keys.
    pub fn enum_members(&self) -> impl Iterator<Item = (&str, i32)> {
        self.choices
            .iter()
            .flatten()
            .map(String::as_str)
            .zip(self.enum_values.iter().copied())
    }

    /// Checks type, `<range>` and `<choices>`.
    pub fn validate(&self, value: &Value) -> Result<(), String> {
        use std::cmp::Ordering;

        if value.value_type() != self.value_type {
            return Err(format!(
                "expected type '{}', got '{}'",
                self.value_type.name(),
                value.value_type().name()
            ));
        }
        match value {
            Value::Double(d) if !d.is_finite() => return Err("number is not finite".into()),
            Value::String(s) if s.contains('\0') => return Err("string contains NUL".into()),
            Value::StringArray(a) if a.iter().any(|s| s.contains('\0')) => {
                return Err("string contains NUL".into());
            }
            Value::Color(c) if !is_color(c) => {
                return Err(format!(
                    "'{c}' is not a color: use '#rgb', '#rrggbb' or '#aarrggbb'"
                ));
            }
            _ => {}
        }
        if let Some(min) = &self.minimum {
            if value.compare_numbers(min) == Some(Ordering::Less) {
                return Err(format!("{value} is below the minimum {min}"));
            }
        }
        if let Some(max) = &self.maximum {
            if value.compare_numbers(max) == Some(Ordering::Greater) {
                return Err(format!("{value} is above the maximum {max}"));
            }
        }
        if let Some(choices) = &self.choices {
            let items: &[String] = match value {
                Value::String(s) => std::slice::from_ref(s),
                Value::StringArray(a) => a,
                _ => &[],
            };
            if let Some(bad) = items.iter().find(|item| !choices.contains(item)) {
                return Err(format!(
                    "'{bad}' is not one of the allowed choices: {}",
                    choices.join(", ")
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Schema {
    pub id: String,
    pub path: String,
    pub keys: BTreeMap<String, Key>,
}

impl Schema {
    /// Finds a key by its schema name or its QML (camelCase) name.
    pub fn find_key(&self, name: &str) -> Option<&Key> {
        self.keys.get(name).or_else(|| {
            self.keys
                .values()
                .find(|key| qml_name_for_key(&key.name) == name)
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CompiledSchemas {
    pub schemas: BTreeMap<String, Schema>,
    /// Problems skipped over by a non-strict compilation.
    #[serde(skip)]
    pub warnings: Vec<String>,
}

impl CompiledSchemas {
    /// Compiles every `*.settei.xml` in `dir`, then applies every
    /// `*.settei.override` in file name order. In strict mode the first
    /// problem is an error; otherwise the offending file or override entry is
    /// skipped and reported in [`CompiledSchemas::warnings`].
    pub fn compile_dir(dir: impl AsRef<Path>, strict: bool) -> Result<Self, SchemaError> {
        let dir = dir.as_ref();
        let mut schema_files = Vec::new();
        let mut override_files = Vec::new();
        for entry in fs::read_dir(dir).map_err(io_error(dir))? {
            let path = entry.map_err(io_error(dir))?.path();
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if name.ends_with(SCHEMA_SUFFIX) {
                schema_files.push(path);
            } else if name.ends_with(OVERRIDE_SUFFIX) {
                override_files.push(path);
            }
        }
        schema_files.sort();
        override_files.sort();

        let mut sources = Vec::new();
        for path in schema_files {
            let text = fs::read_to_string(&path).map_err(io_error(&path))?;
            sources.push((path, text));
        }
        let mut compiled = Self::from_xml_sources(&sources, strict)?;

        for path in override_files {
            let text = fs::read_to_string(&path).map_err(io_error(&path))?;
            compiled.apply_override(&path, &text, strict)?;
        }
        Ok(compiled)
    }

    /// Compiles XML documents given as `(path for messages, contents)`.
    pub fn from_xml_sources(
        sources: &[(PathBuf, String)],
        strict: bool,
    ) -> Result<Self, SchemaError> {
        let mut compiled = Self::default();
        let invalid = |path: &Path, message: String| SchemaError::Invalid {
            path: path.to_owned(),
            message,
        };

        // Enums are visible across files, so collect them all first.
        let mut documents = Vec::new();
        let mut enums = Enums::new();
        for (path, text) in sources {
            let parsed = parse_xml(text).and_then(|document| {
                let new_enums = collect_enums(&document, &enums)?;
                Ok((document, new_enums))
            });
            match parsed {
                Ok((document, new_enums)) => {
                    enums.extend(new_enums);
                    documents.push((path, document));
                }
                Err(message) if strict => return Err(invalid(path, message)),
                Err(message) => compiled
                    .warnings
                    .push(format!("{}: {message}; file ignored", path.display())),
            }
        }

        for (path, document) in documents {
            match build_schemas(document, &enums, &compiled.schemas) {
                Ok(schemas) => {
                    for message in shared_paths(&schemas, &compiled.schemas) {
                        if strict {
                            return Err(invalid(path, message));
                        }
                        compiled
                            .warnings
                            .push(format!("{}: {message}", path.display()));
                    }
                    compiled.schemas.extend(schemas);
                }
                Err(message) if strict => return Err(invalid(path, message)),
                Err(message) => compiled
                    .warnings
                    .push(format!("{}: {message}; file ignored", path.display())),
            }
        }
        Ok(compiled)
    }

    /// Applies one override file (INI: `[schema.id]` then `key=value`).
    pub fn apply_override(
        &mut self,
        path: &Path,
        text: &str,
        strict: bool,
    ) -> Result<(), SchemaError> {
        let mut group: Option<&str> = None;
        let mut seen = BTreeSet::new();
        for (index, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            let result = if let Some(header) = line.strip_prefix('[') {
                match header.strip_suffix(']') {
                    Some(id) if self.schemas.contains_key(id) => {
                        group = Some(id);
                        Ok(())
                    }
                    Some(id) => {
                        group = None;
                        Err(format!("override for unknown schema '{id}'"))
                    }
                    None => {
                        group = None;
                        Err(format!("malformed section header '{line}'"))
                    }
                }
            } else {
                self.apply_override_entry(group, line, &mut seen)
            };

            if let Err(message) = result {
                let message = format!("line {}: {message}", index + 1);
                if strict {
                    return Err(SchemaError::Invalid {
                        path: path.to_owned(),
                        message,
                    });
                }
                self.warnings
                    .push(format!("{}: {message}; ignored", path.display()));
            }
        }
        Ok(())
    }

    fn apply_override_entry(
        &mut self,
        group: Option<&str>,
        line: &str,
        seen: &mut BTreeSet<(String, String)>,
    ) -> Result<(), String> {
        let (name, text) = line
            .split_once('=')
            .ok_or_else(|| format!("expected 'key=value', found '{line}'"))?;
        let name = name.trim();
        let id = group.ok_or_else(|| format!("'{name}' is not inside a known schema section"))?;
        let key = self
            .schemas
            .get_mut(id)
            .and_then(|schema| schema.keys.get_mut(name))
            .ok_or_else(|| format!("schema '{id}' has no key '{name}'"))?;
        if !seen.insert((id.to_owned(), name.to_owned())) {
            return Err(format!("'{name}' is overridden twice in this file"));
        }
        let value = Value::parse(key.value_type, text.trim())
            .and_then(|value| key.validate(&value).map(|()| value))
            .map_err(|e| format!("{id} {name}: {e}"))?;
        // A vendor override replaces the default for every locale.
        key.default = value;
        key.localized_defaults.clear();
        Ok(())
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>, SchemaError> {
        let body = bincode::serde::encode_to_vec(self, bincode::config::standard())
            .map_err(|e| SchemaError::Encode(e.to_string()))?;
        let mut out = MAGIC.to_vec();
        out.extend(body);
        Ok(out)
    }

    pub fn from_bytes(data: &[u8]) -> Result<Self, SchemaError> {
        let body = data
            .strip_prefix(MAGIC.as_slice())
            .ok_or(SchemaError::BadMagic)?;
        let config = bincode::config::standard().with_limit::<DECODE_LIMIT>();
        let (compiled, used): (Self, usize) = bincode::serde::decode_from_slice(body, config)
            .map_err(|e| SchemaError::Decode(e.to_string()))?;
        if used != body.len() {
            return Err(SchemaError::Decode("trailing data".into()));
        }
        // Backends build file and registry paths out of these, so do not trust
        // the file to have been produced by our validator.
        for (id, schema) in &compiled.schemas {
            if *id != schema.id {
                return Err(SchemaError::Decode(format!("mismatched schema id '{id}'")));
            }
            check_schema_id(id)
                .and_then(|()| check_path(&schema.path))
                .map_err(SchemaError::Decode)?;
        }
        Ok(compiled)
    }

    /// Atomically writes `settei-schemas.compiled` into `dir`. Refuses to replace a
    /// file that does not carry our header.
    pub fn write_to_dir(&self, dir: &Path) -> Result<PathBuf, SchemaError> {
        fs::create_dir_all(dir).map_err(io_error(dir))?;
        let target = dir.join(COMPILED_FILE_NAME);
        if target.exists() && !is_compiled_file(&target) {
            return Err(SchemaError::ForeignFile(target));
        }
        let data = self.to_bytes()?;
        let temporary = dir.join(format!(".{COMPILED_FILE_NAME}.{}", std::process::id()));
        let written = fs::File::create(&temporary)
            .and_then(|mut file| file.write_all(&data).and_then(|()| file.sync_all()))
            .and_then(|()| fs::rename(&temporary, &target));
        if let Err(error) = written {
            let _ = fs::remove_file(&temporary);
            return Err(io_error(&target)(error));
        }
        Ok(target)
    }
}

/// Whether `path` starts with our header.
pub fn is_compiled_file(path: &Path) -> bool {
    let mut header = [0u8; MAGIC.len()];
    fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut header))
        .is_ok_and(|()| &header == MAGIC)
}

// ---------------------------------------------------------------------------
// XML document model
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct XmlSchemaList {
    #[serde(rename = "@gettext-domain")]
    _gettext_domain: Option<String>,
    #[serde(rename = "enum", default)]
    enums: Vec<XmlEnum>,
    #[serde(rename = "schema", default)]
    schemas: Vec<XmlSchema>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct XmlEnum {
    #[serde(rename = "@id")]
    id: String,
    #[serde(rename = "value", default)]
    values: Vec<XmlEnumValue>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct XmlEnumValue {
    #[serde(rename = "@nick")]
    nick: String,
    #[serde(rename = "@value")]
    value: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct XmlSchema {
    #[serde(rename = "@id")]
    id: String,
    #[serde(rename = "@path")]
    path: Option<String>,
    #[serde(rename = "@gettext-domain")]
    _gettext_domain: Option<String>,
    #[serde(rename = "key", default)]
    keys: Vec<XmlKey>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct XmlKey {
    #[serde(rename = "@name")]
    name: String,
    #[serde(rename = "@type")]
    type_name: Option<String>,
    #[serde(rename = "@enum")]
    enum_id: Option<String>,
    #[serde(rename = "default", default)]
    defaults: Vec<XmlDefault>,
    #[serde(rename = "summary", default)]
    summaries: Vec<XmlText>,
    #[serde(rename = "description", default)]
    descriptions: Vec<XmlText>,
    range: Option<XmlRange>,
    choices: Option<XmlChoices>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct XmlText {
    #[serde(rename = "@xml:lang")]
    lang: Option<String>,
    #[serde(rename = "@l10n")]
    _l10n: Option<String>,
    #[serde(rename = "@context")]
    _context: Option<String>,
    #[serde(rename = "$text", default)]
    text: String,
}

/// A scalar default is text; a string list is a sequence of `<item>`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct XmlDefault {
    #[serde(rename = "@xml:lang")]
    lang: Option<String>,
    #[serde(rename = "@l10n")]
    _l10n: Option<String>,
    #[serde(rename = "@context")]
    _context: Option<String>,
    #[serde(rename = "$text", default)]
    text: String,
    #[serde(rename = "item", default)]
    items: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct XmlRange {
    #[serde(rename = "@min")]
    min: Option<String>,
    #[serde(rename = "@max")]
    max: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct XmlChoices {
    #[serde(rename = "choice", default)]
    choices: Vec<XmlChoice>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct XmlChoice {
    #[serde(rename = "@value")]
    value: String,
}

/// Serde ignores the root element's name and anything after it; check both.
fn check_root(text: &str) -> Result<(), String> {
    let mut reader = quick_xml::Reader::from_str(text);
    let mut depth = 0usize;
    let mut roots = 0usize;
    loop {
        let event = reader.read_event().map_err(|e| e.to_string())?;
        match &event {
            Event::Start(e) | Event::Empty(e) => {
                if depth == 0 {
                    roots += 1;
                    if e.name().as_ref() != "schemalist" || roots > 1 {
                        return Err("the document must have a single <schemalist> root".into());
                    }
                }
                if matches!(event, Event::Start(_)) {
                    depth += 1;
                }
            }
            Event::End(_) => depth = depth.saturating_sub(1),
            Event::Text(t) if depth == 0 => {
                let outside: &str = t;
                if !outside.trim_start_matches('\u{feff}').trim().is_empty() {
                    return Err("unexpected text outside <schemalist>".into());
                }
            }
            Event::Eof if depth > 0 => return Err("unexpected end of document".into()),
            Event::Eof if roots == 0 => return Err("missing <schemalist> element".into()),
            Event::Eof => return Ok(()),
            _ => {}
        }
    }
}

fn parse_xml(text: &str) -> Result<XmlSchemaList, String> {
    check_root(text)?;
    quick_xml::de::from_str(text).map_err(|e| e.to_string())
}

/// The `(nick, number)` pairs of each `<enum>`, by id.
type Enums = BTreeMap<String, Vec<(String, i32)>>;

fn collect_enums(document: &XmlSchemaList, known: &Enums) -> Result<Enums, String> {
    let mut enums = Enums::new();
    for definition in &document.enums {
        let id = &definition.id;
        if known.contains_key(id) || enums.contains_key(id) {
            return Err(format!("enum '{id}' is defined twice"));
        }
        let mut members: Vec<(String, i32)> = Vec::new();
        let mut names = BTreeSet::new();
        let mut numbers = BTreeSet::new();
        for entry in &definition.values {
            let nick = &entry.nick;
            // Each nick must make a QML identifier.
            if !nick.starts_with(|c: char| c.is_ascii_alphabetic())
                || !nick.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            {
                return Err(format!(
                    "enum '{id}': invalid nick '{nick}': use letters, digits and hyphens, starting with a letter"
                ));
            }
            let number: i32 = entry
                .value
                .parse()
                .map_err(|_| format!("enum '{id}': value '{}' is not an integer", entry.value))?;
            if !names.insert(pascal_name(nick)) || !numbers.insert(number) {
                return Err(format!("enum '{id}': duplicate entry '{nick}'"));
            }
            members.push((nick.clone(), number));
        }
        if members.is_empty() {
            return Err(format!("enum '{id}' has no values"));
        }
        enums.insert(id.clone(), members);
    }
    Ok(enums)
}

fn check_schema_id(id: &str) -> Result<(), String> {
    let valid = !id.is_empty()
        && !id.starts_with('.')
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
    if valid {
        Ok(())
    } else {
        Err(format!("invalid schema id '{id}'"))
    }
}

fn check_path(path: &str) -> Result<(), String> {
    let valid = path.starts_with('/')
        && path.ends_with('/')
        && !path.contains("//")
        && !path.contains(['\\', '\0'])
        && !path.split('/').any(|part| part == "." || part == "..");
    if valid {
        Ok(())
    } else {
        Err(format!(
            "invalid path '{path}': it must start and end with '/' and contain no empty, '.' or '..' parts"
        ))
    }
}

fn check_key_name(name: &str) -> Result<(), String> {
    let valid = name.len() <= 1024
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && !name.ends_with('-')
        && !name.contains("--")
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if valid {
        Ok(())
    } else {
        Err(format!(
            "invalid key name '{name}': use lower case letters, digits and single hyphens, starting with a letter"
        ))
    }
}

fn build_schemas(
    document: XmlSchemaList,
    enums: &Enums,
    existing: &BTreeMap<String, Schema>,
) -> Result<BTreeMap<String, Schema>, String> {
    let mut schemas = BTreeMap::new();
    for xml in document.schemas {
        let id = xml.id;
        check_schema_id(&id)?;
        if existing.contains_key(&id) || schemas.contains_key(&id) {
            return Err(format!("schema '{id}' is defined twice"));
        }
        let path = xml.path.ok_or_else(|| {
            format!("schema '{id}' has no path (relocatable schemas are not supported)")
        })?;
        check_path(&path).map_err(|e| format!("schema '{id}': {e}"))?;

        let mut keys = BTreeMap::new();
        let mut qml_names = BTreeSet::new();
        for xml_key in xml.keys {
            let name = xml_key.name.clone();
            let context = |e: String| format!("schema '{id}', key '{name}': {e}");
            let key = build_key(xml_key, enums).map_err(context)?;
            if !qml_names.insert(qml_name_for_key(&name)) {
                return Err(context(
                    "duplicate key (or same QML name as another)".into(),
                ));
            }
            keys.insert(name, key);
        }
        schemas.insert(id.clone(), Schema { id, path, keys });
    }
    Ok(schemas)
}

/// Describes each new schema whose path is already used by another one.
/// GLib allows this (a renamed schema keeps its users' values), but the
/// schemas then share every stored value of the same key name.
fn shared_paths(
    new: &BTreeMap<String, Schema>,
    existing: &BTreeMap<String, Schema>,
) -> Vec<String> {
    let mut owners = BTreeMap::new();
    for schema in existing.values() {
        owners.entry(&schema.path).or_insert(&schema.id);
    }
    let mut messages = Vec::new();
    for schema in new.values() {
        match owners.entry(&schema.path) {
            Entry::Occupied(owner) => messages.push(format!(
                "schemas '{}' and '{}' share the path '{}'; they share every stored value of the same key name",
                owner.get(),
                schema.id,
                schema.path
            )),
            Entry::Vacant(slot) => {
                slot.insert(&schema.id);
            }
        }
    }
    messages
}

/// Summaries and descriptions: XML indentation is not part of
/// the text, but blank lines still separate paragraphs.
fn normalize_whitespace(text: &str) -> String {
    let mut paragraphs = vec![Vec::new()];
    for line in text.lines() {
        if line.trim().is_empty() {
            paragraphs.push(Vec::new());
        } else if let Some(paragraph) = paragraphs.last_mut() {
            paragraph.extend(line.split_whitespace());
        }
    }
    paragraphs
        .iter()
        .filter(|words| !words.is_empty())
        .map(|words| words.join(" "))
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Splits repeated elements into the untagged one and the per-language ones.
fn by_language<T>(
    tag: &str,
    elements: impl IntoIterator<Item = (Option<String>, T)>,
) -> Result<(Option<T>, BTreeMap<String, T>), String> {
    let mut untagged = None;
    let mut translations = BTreeMap::new();
    for (lang, element) in elements {
        let lang = lang
            .map(|l| l.trim().replace('_', "-").to_lowercase())
            .filter(|l| !l.is_empty());
        match lang {
            Some(lang) => {
                if translations.insert(lang.clone(), element).is_some() {
                    return Err(format!("duplicate <{tag} xml:lang=\"{lang}\">"));
                }
            }
            None => {
                if untagged.replace(element).is_some() {
                    return Err(format!("duplicate <{tag}> without xml:lang"));
                }
            }
        }
    }
    Ok((untagged, translations))
}

/// Summaries and descriptions.
fn localized(tag: &str, elements: Vec<XmlText>) -> Result<LocalizedText, String> {
    let elements = elements
        .into_iter()
        .map(|e| (e.lang, normalize_whitespace(&e.text)));
    let (untagged, translations) = by_language(tag, elements)?;
    Ok(LocalizedText {
        untagged,
        translations,
    })
}

/// The value of a `<default>`, checked against the key's constraints.
fn parse_default(key: &Key, xml: XmlDefault) -> Result<Value, String> {
    let value = if key.value_type == ValueType::StringArray {
        if !xml.text.trim().is_empty() {
            return Err("write each string of the list in an <item>".into());
        }
        Value::StringArray(xml.items)
    } else {
        if !xml.items.is_empty() {
            return Err("<item> is only allowed for type 'stringlist'".into());
        }
        Value::parse(key.value_type, &xml.text)?
    };
    key.validate(&value)?;
    Ok(value)
}

fn build_key(xml: XmlKey, enums: &Enums) -> Result<Key, String> {
    check_key_name(&xml.name)?;

    let mut enum_values = Vec::new();
    let (value_type, mut choices) = match (&xml.type_name, &xml.enum_id) {
        (Some(name), None) => (
            ValueType::from_name(name).ok_or_else(|| format!("unsupported type '{name}'"))?,
            None,
        ),
        // Stored as the nick; the number is what QML sees.
        (None, Some(enum_id)) => {
            let members = enums
                .get(enum_id)
                .ok_or_else(|| format!("unknown enum '{enum_id}'"))?;
            enum_values = members.iter().map(|(_, number)| *number).collect();
            let nicks = members.iter().map(|(nick, _)| nick.clone()).collect();
            (ValueType::String, Some(nicks))
        }
        _ => return Err("exactly one of 'type' and 'enum' is required".into()),
    };

    let (mut minimum, mut maximum) = (None, None);
    if let Some(range) = xml.range {
        if !value_type.is_numeric() {
            return Err(format!(
                "<range> is not allowed for type '{}'",
                value_type.name()
            ));
        }
        let bound = |text: Option<String>| {
            text.map(|t| Value::parse(value_type, &t))
                .transpose()
                .map_err(|e| format!("<range>: {e}"))
        };
        minimum = bound(range.min)?;
        maximum = bound(range.max)?;
        match (&minimum, &maximum) {
            (None, None) => return Err("<range> needs 'min' or 'max'".into()),
            (Some(min), Some(max))
                if min.compare_numbers(max) == Some(std::cmp::Ordering::Greater) =>
            {
                return Err(format!("<range> min {min} is greater than max {max}"));
            }
            _ => {}
        }
    }

    if let Some(xml_choices) = xml.choices {
        if xml.enum_id.is_some() {
            return Err("<choices> cannot be combined with 'enum'".into());
        }
        if !matches!(value_type, ValueType::String | ValueType::StringArray) {
            return Err(format!(
                "<choices> is not allowed for type '{}'",
                value_type.name()
            ));
        }
        let mut list = Vec::new();
        for choice in xml_choices.choices {
            if list.contains(&choice.value) {
                return Err(format!("duplicate choice '{}'", choice.value));
            }
            list.push(choice.value);
        }
        if list.is_empty() {
            return Err("<choices> is empty".into());
        }
        choices = Some(list);
    }

    let summary = localized("summary", xml.summaries)?;
    let description = localized("description", xml.descriptions)?;
    let defaults = xml.defaults.into_iter().map(|d| (d.lang.clone(), d));
    let (untagged, translations) = by_language("default", defaults)?;
    let untagged = untagged.ok_or("a <default> without xml:lang is required")?;

    let mut key = Key {
        name: xml.name,
        value_type,
        default: Value::Bool(false),
        localized_defaults: BTreeMap::new(),
        summary,
        description,
        minimum,
        maximum,
        choices,
        enum_id: xml.enum_id,
        enum_values,
    };

    key.default = parse_default(&key, untagged).map_err(|e| format!("<default>: {e}"))?;
    for (lang, xml) in translations {
        let value =
            parse_default(&key, xml).map_err(|e| format!("<default xml:lang=\"{lang}\">: {e}"))?;
        key.localized_defaults.insert(lang, value);
    }
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!-- test schema -->
<schemalist gettext-domain="test">
  <enum id="org.test.Mode">
    <value nick="off" value="0"/>
    <value nick="on" value="1"/>
  </enum>
  <schema id="org.test" path="/org/test/">
    <key name="greeting" type="string">
      <summary>Greeting &amp; salute</summary>
      <default>Hello</default>
      <summary xml:lang="it">Saluto</summary>
      <default xml:lang="it">Ciao</default>
      <summary xml:lang="it_CH">Saluto svizzero</summary>
      <default xml:lang="fr-FR">Salut</default>
      <description>Shown at login</description>
    </key>
    <key name="mode" enum="org.test.Mode"><default>off</default></key>
    <key name="size" type="int"><default>24</default><range min="16" max="96"/></key>
    <key name="accent-color" type="string">
      <default>blue</default>
      <choices><choice value="blue"/><choice value="green"/></choices>
    </key>
    <key name="apps" type="stringlist"><default><item>a</item></default></key>
    <key name="big" type="uint64"><default>18446744073709551615</default></key>
    <key name="ratio" type="double"><default>1.5</default><range min="0.5"/></key>
    <key name="tint" type="color"><default>#336688</default></key>
  </schema>
</schemalist>"#;

    fn compile(xml: &str, strict: bool) -> Result<CompiledSchemas, SchemaError> {
        CompiledSchemas::from_xml_sources(
            &[(PathBuf::from("test.settei.xml"), xml.to_owned())],
            strict,
        )
    }

    fn key<'a>(compiled: &'a CompiledSchemas, name: &str) -> &'a Key {
        &compiled.schemas["org.test"].keys[name]
    }

    fn schema_with(key: &str) -> String {
        format!(
            r#"<schemalist><schema id="org.test" path="/org/test/">{key}</schema></schemalist>"#
        )
    }

    fn error_of(key: &str) -> String {
        compile(&schema_with(key), true).unwrap_err().to_string()
    }

    #[test]
    fn parses_schema_document() {
        let compiled = compile(XML, true).unwrap();
        let schema = &compiled.schemas["org.test"];
        assert_eq!(schema.path, "/org/test/");
        assert_eq!(schema.keys.len(), 8);
        assert_eq!(
            key(&compiled, "tint").default,
            Value::Color("#336688".into())
        );
        assert_eq!(key(&compiled, "size").default, Value::Int32(24));
        assert_eq!(key(&compiled, "size").maximum, Some(Value::Int32(96)));
        assert_eq!(
            key(&compiled, "mode").choices,
            Some(vec!["off".into(), "on".into()])
        );
        assert_eq!(key(&compiled, "big").default, Value::Uint64(u64::MAX));
        assert_eq!(
            key(&compiled, "greeting").summary.untagged.as_deref(),
            Some("Greeting & salute")
        );
        assert_eq!(schema.find_key("accentColor").unwrap().name, "accent-color");
        assert_eq!(
            schema.find_key("accent-color").unwrap().name,
            "accent-color"
        );
        assert!(schema.find_key("accent_color").is_none());
    }

    #[test]
    fn resolves_xml_lang_exact_then_base_then_untagged() {
        let compiled = compile(XML, true).unwrap();
        let greeting = key(&compiled, "greeting");
        let summary = |locale| greeting.summary.resolve(locale);
        assert_eq!(summary(Some("it_CH.UTF-8")), Some("Saluto svizzero"));
        assert_eq!(summary(Some("it-IT")), Some("Saluto"));
        assert_eq!(summary(Some("de_DE")), Some("Greeting & salute"));
        assert_eq!(summary(Some("C.UTF-8")), Some("Greeting & salute"));
        assert_eq!(summary(None), Some("Greeting & salute"));

        let default = |locale| greeting.default_for(locale).clone();
        assert_eq!(default(Some("it_IT")), Value::String("Ciao".into()));
        assert_eq!(default(Some("fr_FR")), Value::String("Salut".into()));
        // "fr-fr" is region specific: plain French falls through to untagged.
        assert_eq!(default(Some("fr_CA")), Value::String("Hello".into()));
        assert_eq!(
            greeting.description.resolve(Some("it")),
            Some("Shown at login")
        );
    }

    #[test]
    fn strips_indentation_from_descriptions_only() {
        let compiled = compile(
            &schema_with(
                "<key name=\"k\" type=\"string\"><default>a   b</default><description>\n\
                 \t  One\n      sentence.\n\n      Another.\n    </description></key>",
            ),
            true,
        )
        .unwrap();
        let key = key(&compiled, "k");
        assert_eq!(
            key.description.untagged.as_deref(),
            Some("One sentence.\n\nAnother.")
        );
        assert_eq!(key.default, Value::String("a   b".into()));
    }

    #[test]
    fn takes_string_defaults_verbatim() {
        for (xml, expected) in [
            ("<default></default>", ""),
            ("<default/>", ""),
            ("<default>  padded  </default>", "  padded  "),
            // The XML reader drops text that is only whitespace.
            ("<default>   </default>", ""),
            ("<default>'quoted'</default>", "'quoted'"),
            ("<default> a &amp; &lt;b&gt; </default>", " a & <b> "),
            ("<default><![CDATA[ <c> ]]></default>", " <c> "),
        ] {
            let compiled = compile(
                &schema_with(&format!(r#"<key name="k" type="string">{xml}</key>"#)),
                true,
            )
            .unwrap();
            let default = &key(&compiled, "k").default;
            assert_eq!(*default, Value::String(expected.into()), "{xml}");
        }
    }

    #[test]
    fn reads_string_lists_from_items() {
        for (xml, expected) in [
            ("<default/>", vec![]),
            ("<default>\n  </default>", vec![]),
            (
                "<default>\n  <item>a, b</item>\n  <item/>\n  <item> c </item>\n  <item> </item>\n</default>",
                vec!["a, b", "", " c ", " "],
            ),
        ] {
            let compiled = compile(
                &schema_with(&format!(r#"<key name="k" type="stringlist">{xml}</key>"#)),
                true,
            )
            .unwrap();
            let expected = expected.into_iter().map(String::from).collect();
            let default = &key(&compiled, "k").default;
            assert_eq!(*default, Value::StringArray(expected), "{xml:?}");
        }

        let message = error_of(r#"<key name="k" type="stringlist"><default>a</default></key>"#);
        assert!(message.contains("<item>"), "{message}");
        let message =
            error_of(r#"<key name="k" type="string"><default><item>a</item></default></key>"#);
        assert!(message.contains("only allowed"), "{message}");
    }

    #[test]
    fn rejects_gvariant_type_names() {
        let message = error_of(r#"<key name="k" type="s"><default>a</default></key>"#);
        assert!(message.contains("unsupported type 's'"), "{message}");
    }

    #[test]
    fn normalizes_locales() {
        assert_eq!(normalize_locale("it_IT.UTF-8").as_deref(), Some("it-it"));
        assert_eq!(
            normalize_locale("sr_RS@latin").as_deref(),
            Some("sr-rs@latin")
        );
        assert_eq!(normalize_locale("POSIX"), None);
        assert_eq!(normalize_locale(""), None);
        assert_eq!(
            locale_candidates("sr_RS@latin"),
            ["sr-rs@latin", "sr@latin", "sr-rs", "sr"]
        );
    }

    #[test]
    fn rejects_duplicate_languages() {
        for tag in ["summary", "description", "default"] {
            let value = "a";
            let message = error_of(&format!(
                r#"<key name="k" type="string"><default>a</default>
                   <{tag} xml:lang="it-IT">{value}</{tag}>
                   <{tag} xml:lang="it_it">{value}</{tag}></key>"#
            ));
            assert!(message.contains("duplicate"), "{tag}: {message}");
        }
        let message = error_of(
            r#"<key name="k" type="string"><default>a</default><default>b</default></key>"#,
        );
        assert!(message.contains("duplicate <default>"), "{message}");
    }

    #[test]
    fn validates_ranges_and_choices() {
        for (xml, expected) in [
            (
                r#"<key name="k" type="int"><default>5</default><range min="10"/></key>"#,
                "below the minimum",
            ),
            (
                r#"<key name="k" type="uint"><default>50</default><range max="10"/></key>"#,
                "above the maximum",
            ),
            (
                r#"<key name="k" type="int"><default>5</default><range min="9" max="1"/></key>"#,
                "greater than max",
            ),
            (
                r#"<key name="k" type="string"><default>a</default><range min="1"/></key>"#,
                "not allowed",
            ),
            (
                r#"<key name="k" type="string"><default>z</default><choices><choice value="a"/></choices></key>"#,
                "allowed choices",
            ),
            (
                r#"<key name="k" type="stringlist"><default><item>a</item><item>z</item></default><choices><choice value="a"/></choices></key>"#,
                "allowed choices",
            ),
            (
                r#"<key name="k" type="int"><default>1</default><range min="0"/><default xml:lang="it">-1</default></key>"#,
                "xml:lang=\"it\"",
            ),
            (
                r#"<key name="k" type="color"><default>red</default></key>"#,
                "not a color",
            ),
            (
                r#"<key name="k" type="color"><default>#12345</default></key>"#,
                "not a color",
            ),
            (r#"<key name="k" type="int"></key>"#, "is required"),
            (
                r#"<key name="k" type="a{ss}"><default>{}</default></key>"#,
                "unsupported type",
            ),
            (r#"<key name="k"><default>1</default></key>"#, "exactly one"),
            (
                r#"<key name="k" enum="nope"><default>a</default></key>"#,
                "unknown enum",
            ),
            (
                r#"<key name="Bad_Name" type="int"><default>1</default></key>"#,
                "invalid key name",
            ),
            (
                r#"<key name="k" type="int"><default>1</default><rnage min="0"/></key>"#,
                "unknown field",
            ),
        ] {
            let message = error_of(xml);
            assert!(message.contains(expected), "{xml}\n -> {message}");
        }
    }

    #[test]
    fn rejects_bad_documents() {
        for xml in [
            "<other/>",
            "<schemalist></schemalist><schemalist/>",
            "<schemalist>",
            "",
            r#"<schemalist><schema id="../x" path="/a/"/></schemalist>"#,
            r#"<schemalist><schema id="a" path="/a/../b/"/></schemalist>"#,
            r#"<schemalist><schema id="a" path="a"/></schemalist>"#,
            r#"<schemalist><schema id="a"/></schemalist>"#,
        ] {
            assert!(compile(xml, true).is_err(), "{xml}");
        }
    }

    #[test]
    fn non_strict_mode_skips_invalid_files() {
        let sources = [
            (PathBuf::from("good.settei.xml"), XML.to_owned()),
            (PathBuf::from("bad.settei.xml"), "<schemalist>".to_owned()),
        ];
        let compiled = CompiledSchemas::from_xml_sources(&sources, false).unwrap();
        assert!(compiled.schemas.contains_key("org.test"));
        assert_eq!(compiled.warnings.len(), 1);
        assert!(CompiledSchemas::from_xml_sources(&sources, true).is_err());
    }

    fn two_schemas(path_a: &str, path_b: &str) -> [(PathBuf, String); 2] {
        let schema = |id: &str, path: &str| {
            format!(r#"<schemalist><schema id="{id}" path="{path}"/></schemalist>"#)
        };
        [
            (PathBuf::from("a.settei.xml"), schema("org.a", path_a)),
            (PathBuf::from("b.settei.xml"), schema("org.b", path_b)),
        ]
    }

    #[test]
    fn warns_when_schemas_share_a_path() {
        let sources = two_schemas("/org/shared/", "/org/shared/");
        let compiled = CompiledSchemas::from_xml_sources(&sources, false).unwrap();
        assert!(compiled.schemas.contains_key("org.a"));
        assert!(compiled.schemas.contains_key("org.b"));
        assert_eq!(compiled.warnings.len(), 1);
        let warning = &compiled.warnings[0];
        for part in ["org.a", "org.b", "/org/shared/"] {
            assert!(warning.contains(part), "{warning}");
        }
    }

    #[test]
    fn rejects_shared_paths_in_strict_mode() {
        let sources = two_schemas("/org/shared/", "/org/shared/");
        let error = CompiledSchemas::from_xml_sources(&sources, true).unwrap_err();
        assert!(error.to_string().contains("/org/shared/"), "{error}");
    }

    #[test]
    fn warns_about_a_shared_path_within_one_file() {
        let xml = r#"<schemalist>
  <schema id="org.a" path="/org/shared/"/>
  <schema id="org.b" path="/org/shared/"/>
</schemalist>"#;
        assert_eq!(compile(xml, false).unwrap().warnings.len(), 1);
        assert!(compile(xml, true).is_err());
    }

    #[test]
    fn distinct_paths_do_not_warn() {
        let sources = two_schemas("/org/a/", "/org/b/");
        let compiled = CompiledSchemas::from_xml_sources(&sources, true).unwrap();
        assert_eq!(compiled.schemas.len(), 2);
        assert!(compiled.warnings.is_empty());
    }

    #[test]
    fn applies_overrides_in_file_name_order() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("test.settei.xml"), XML).unwrap();
        fs::write(
            dir.path().join("20_last.settei.override"),
            "[org.test]\nsize=48\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("10_first.settei.override"),
            "# vendor\n[org.test]\nsize = 32\ngreeting=Hey\n",
        )
        .unwrap();
        let compiled = CompiledSchemas::compile_dir(dir.path(), true).unwrap();
        assert_eq!(key(&compiled, "size").default, Value::Int32(48));
        assert_eq!(
            *key(&compiled, "greeting").default_for(Some("it_IT")),
            Value::String("Hey".into())
        );
    }

    #[test]
    fn validates_overrides() {
        for (text, expected) in [
            ("[org.test]\nsize=200\n", "above the maximum"),
            ("[org.test]\naccent-color=red\n", "allowed choices"),
            ("[org.test]\nsize='big'\n", "not a valid"),
            ("[org.test]\nnope=1\n", "has no key"),
            ("[org.nope]\nsize=20\n", "unknown schema"),
            ("size=20\n", "not inside"),
            ("[org.test]\nsize=20\nsize=21\n", "twice"),
        ] {
            let mut compiled = compile(XML, true).unwrap();
            let path = Path::new("x.settei.override");
            let message = compiled
                .apply_override(path, text, true)
                .unwrap_err()
                .to_string();
            assert!(message.contains(expected), "{text:?} -> {message}");

            let mut lenient = compile(XML, true).unwrap();
            lenient.apply_override(path, text, false).unwrap();
            assert!(!lenient.warnings.is_empty());
        }
    }

    #[test]
    fn compiled_data_round_trips() {
        let compiled = compile(XML, true).unwrap();
        let bytes = compiled.to_bytes().unwrap();
        assert!(bytes.starts_with(b"SETTEI01"));
        assert_eq!(CompiledSchemas::from_bytes(&bytes).unwrap(), compiled);
        assert!(matches!(
            CompiledSchemas::from_bytes(b"GVariant...."),
            Err(SchemaError::BadMagic)
        ));
        assert!(CompiledSchemas::from_bytes(&bytes[..bytes.len() - 3]).is_err());
    }

    #[test]
    fn keeps_enum_numbers() {
        let xml = r#"<schemalist>
          <enum id="e"><value nick="top-left" value="-1"/><value nick="bottom" value="7"/></enum>
          <schema id="org.test" path="/org/test/">
            <key name="k" enum="e"><default>bottom</default></key>
          </schema></schemalist>"#;
        let compiled = compile(xml, true).unwrap();
        let members: Vec<_> = key(&compiled, "k").enum_members().collect();
        assert_eq!(members, [("top-left", -1), ("bottom", 7)]);
        assert_eq!(pascal_name("top-left"), "TopLeft");

        for (values, expected) in [
            (r#"<value nick="a b" value="0"/>"#, "invalid nick"),
            (r#"<value nick="1st" value="0"/>"#, "invalid nick"),
            (r#"<value nick="a" value="3000000000"/>"#, "not an integer"),
            (
                r#"<value nick="a-b" value="0"/><value nick="aB" value="1"/>"#,
                "duplicate entry",
            ),
        ] {
            let xml = format!(r#"<schemalist><enum id="e">{values}</enum></schemalist>"#);
            let message = compile(&xml, true).unwrap_err().to_string();
            assert!(message.contains(expected), "{values} -> {message}");
        }
    }

    #[test]
    fn never_overwrites_a_foreign_compiled_file() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join(COMPILED_FILE_NAME);
        fs::write(&target, b"GVariant\0\0\0\0").unwrap();
        let compiled = compile(XML, true).unwrap();
        assert!(matches!(
            compiled.write_to_dir(dir.path()),
            Err(SchemaError::ForeignFile(_))
        ));
        assert_eq!(fs::read(&target).unwrap(), b"GVariant\0\0\0\0");

        fs::remove_file(&target).unwrap();
        compiled.write_to_dir(dir.path()).unwrap();
        compiled.write_to_dir(dir.path()).unwrap();
        assert!(is_compiled_file(&target));
    }
}
