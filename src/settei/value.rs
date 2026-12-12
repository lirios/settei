// SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
// SPDX-License-Identifier: GPL-3.0-or-later

//! Setting types and values, and the plain text form they take in schemas.
//!
//! This is the Qt-free model of what QML sees as a `QVariant`.

use std::cmp::Ordering;
use std::fmt;

use serde::{Deserialize, Serialize};

/// Supported types. `color` is stored as a string. Compiled schemas record the
/// variant index, so append new ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ValueType {
    Bool,
    Int32,
    Uint32,
    Int64,
    Uint64,
    Double,
    String,
    StringArray,
    Color,
}

impl ValueType {
    /// The type named by a key's `type` attribute.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "bool" => Self::Bool,
            "int" => Self::Int32,
            "uint" => Self::Uint32,
            "int64" => Self::Int64,
            "uint64" => Self::Uint64,
            "double" => Self::Double,
            "string" => Self::String,
            "stringlist" => Self::StringArray,
            "color" => Self::Color,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Bool => "bool",
            Self::Int32 => "int",
            Self::Uint32 => "uint",
            Self::Int64 => "int64",
            Self::Uint64 => "uint64",
            Self::Double => "double",
            Self::String => "string",
            Self::StringArray => "stringlist",
            Self::Color => "color",
        }
    }

    pub fn is_numeric(self) -> bool {
        matches!(
            self,
            Self::Int32 | Self::Uint32 | Self::Int64 | Self::Uint64 | Self::Double
        )
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Value {
    Bool(bool),
    Int32(i32),
    Uint32(u32),
    Int64(i64),
    Uint64(u64),
    Double(f64),
    String(String),
    StringArray(Vec<String>),
    /// `#rgb`, `#rrggbb` or `#aarrggbb`.
    Color(String),
}

impl Value {
    pub fn value_type(&self) -> ValueType {
        match self {
            Self::Bool(_) => ValueType::Bool,
            Self::Int32(_) => ValueType::Int32,
            Self::Uint32(_) => ValueType::Uint32,
            Self::Int64(_) => ValueType::Int64,
            Self::Uint64(_) => ValueType::Uint64,
            Self::Double(_) => ValueType::Double,
            Self::String(_) => ValueType::String,
            Self::StringArray(_) => ValueType::StringArray,
            Self::Color(_) => ValueType::Color,
        }
    }

    /// Orders two numbers of the same type. `None` for anything else.
    pub fn compare_numbers(&self, other: &Value) -> Option<Ordering> {
        match (self, other) {
            (Self::Int32(a), Self::Int32(b)) => Some(a.cmp(b)),
            (Self::Uint32(a), Self::Uint32(b)) => Some(a.cmp(b)),
            (Self::Int64(a), Self::Int64(b)) => Some(a.cmp(b)),
            (Self::Uint64(a), Self::Uint64(b)) => Some(a.cmp(b)),
            (Self::Double(a), Self::Double(b)) => a.partial_cmp(b),
            _ => None,
        }
    }

    /// Builds an integer value of type `ty`, checking that `n` fits.
    pub fn from_integer(ty: ValueType, n: i128) -> Option<Value> {
        match ty {
            ValueType::Int32 => i32::try_from(n).ok().map(Value::Int32),
            ValueType::Uint32 => u32::try_from(n).ok().map(Value::Uint32),
            ValueType::Int64 => i64::try_from(n).ok().map(Value::Int64),
            ValueType::Uint64 => u64::try_from(n).ok().map(Value::Uint64),
            ValueType::Double => Some(Value::Double(n as f64)),
            _ => None,
        }
    }

    /// Parses the text of a scalar `<default>`, a `<range>` bound or an
    /// override. Strings are taken as they are; anything else is trimmed. A
    /// string list is comma separated, as overrides write it.
    pub fn parse(ty: ValueType, text: &str) -> Result<Value, String> {
        let word = text.trim();
        let value = match ty {
            ValueType::Bool => word.parse().ok().map(Value::Bool),
            ValueType::Int32 | ValueType::Uint32 | ValueType::Int64 | ValueType::Uint64 => {
                word.parse().ok().and_then(|n| Value::from_integer(ty, n))
            }
            ValueType::Double => word
                .parse()
                .ok()
                .filter(|d: &f64| d.is_finite())
                .map(Value::Double),
            ValueType::String => Some(Value::String(text.to_owned())),
            ValueType::StringArray => return parse_list(word).map(Value::StringArray),
            ValueType::Color => Some(Value::Color(word.to_owned())),
        };
        value.ok_or_else(|| format!("'{word}' is not a valid {}", ty.name()))
    }
}

/// For messages.
impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bool(v) => write!(f, "{v}"),
            Self::Int32(v) => write!(f, "{v}"),
            Self::Uint32(v) => write!(f, "{v}"),
            Self::Int64(v) => write!(f, "{v}"),
            Self::Uint64(v) => write!(f, "{v}"),
            Self::Double(v) => write!(f, "{v}"),
            Self::String(v) | Self::Color(v) => f.write_str(v),
            Self::StringArray(v) => f.write_str(&v.join(", ")),
        }
    }
}

/// Comma separated strings, each trimmed; `\,` and `\\` stand for a comma and a
/// backslash. Empty text is an empty list.
fn parse_list(text: &str) -> Result<Vec<String>, String> {
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let mut items = Vec::new();
    let mut item = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            ',' => items.push(std::mem::take(&mut item).trim().to_owned()),
            '\\' => match chars.next() {
                Some(escaped @ (',' | '\\')) => item.push(escaped),
                _ => return Err("a '\\' in a list must be followed by ',' or '\\'".into()),
            },
            c => item.push(c),
        }
    }
    items.push(item.trim().to_owned());
    Ok(items)
}

/// Whether `text` is `#rgb`, `#rrggbb` or `#aarrggbb`, as `QColor` reads them.
pub fn is_color(text: &str) -> bool {
    text.strip_prefix('#').is_some_and(|digits| {
        matches!(digits.len(), 3 | 6 | 8) && digits.chars().all(|c| c.is_ascii_hexdigit())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_supported_type() {
        let list =
            |items: &[&str]| Value::StringArray(items.iter().map(|s| s.to_string()).collect());
        let cases = [
            (ValueType::Bool, " true ", Value::Bool(true)),
            (ValueType::Int32, "-16", Value::Int32(-16)),
            (ValueType::Uint32, "7", Value::Uint32(7)),
            (
                ValueType::Int64,
                "-9223372036854775808",
                Value::Int64(i64::MIN),
            ),
            (
                ValueType::Uint64,
                "18446744073709551615",
                Value::Uint64(u64::MAX),
            ),
            (ValueType::Double, "1", Value::Double(1.0)),
            (ValueType::Double, "2.5e1", Value::Double(25.0)),
            // Leading zeros do not mean octal.
            (ValueType::Int32, "017", Value::Int32(17)),
            (
                ValueType::String,
                " a 'b' ",
                Value::String(" a 'b' ".into()),
            ),
            (ValueType::String, "", Value::String(String::new())),
            (ValueType::StringArray, "", list(&[])),
            (ValueType::StringArray, "a, b c ,", list(&["a", "b c", ""])),
            (ValueType::StringArray, r"a\,b,c\\", list(&["a,b", "c\\"])),
            (
                ValueType::Color,
                " #80336688 ",
                Value::Color("#80336688".into()),
            ),
        ];
        for (ty, text, expected) in cases {
            assert_eq!(Value::parse(ty, text), Ok(expected), "{text}");
        }
    }

    #[test]
    fn integers_are_range_checked_for_their_type() {
        assert_eq!(
            Value::from_integer(ValueType::Uint32, 7),
            Some(Value::Uint32(7))
        );
        for (ty, n) in [
            (ValueType::Uint32, -1),
            (ValueType::Int32, i128::from(i64::MAX)),
            (ValueType::Int64, i128::from(u64::MAX)),
            (ValueType::String, 1),
        ] {
            assert_eq!(Value::from_integer(ty, n), None, "{n}");
        }
    }

    #[test]
    fn rejects_malformed_values() {
        for (ty, text) in [
            (ValueType::Bool, "1"),
            (ValueType::Int32, "2147483648"),
            (ValueType::Uint32, "-1"),
            (ValueType::Int32, "1.5"),
            (ValueType::Int32, "0x10"),
            (ValueType::Uint32, "uint32 1"),
            (ValueType::Double, "nan"),
            (ValueType::Double, "inf"),
            (ValueType::StringArray, r"a\b"),
            (ValueType::StringArray, "a\\"),
        ] {
            assert!(Value::parse(ty, text).is_err(), "{text} should fail");
        }
    }

    #[test]
    fn type_names_round_trip() {
        for name in [
            "bool",
            "int",
            "uint",
            "int64",
            "uint64",
            "double",
            "string",
            "stringlist",
            "color",
        ] {
            assert_eq!(ValueType::from_name(name).map(ValueType::name), Some(name));
        }
        // GVariant signatures are no longer type names.
        for name in ["b", "i", "u", "x", "t", "d", "s", "as"] {
            assert_eq!(ValueType::from_name(name), None);
        }
    }
}
