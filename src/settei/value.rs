// SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
// SPDX-License-Identifier: GPL-3.0-or-later

//! The subset of GVariant used by settings: types, values, the text format and
//! the JSON encoding used across the C++ bridge.

use std::cmp::Ordering;
use std::fmt;

use serde::{Deserialize, Serialize};

/// Supported types: GVariant type signatures, plus `color`, which is stored as
/// a string. Compiled schemas record the variant index, so append new ones.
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
    pub fn from_signature(signature: &str) -> Option<Self> {
        Some(match signature {
            "b" => Self::Bool,
            "i" => Self::Int32,
            "u" => Self::Uint32,
            "x" => Self::Int64,
            "t" => Self::Uint64,
            "d" => Self::Double,
            "s" => Self::String,
            "as" => Self::StringArray,
            "color" => Self::Color,
            _ => return None,
        })
    }

    pub fn signature(self) -> &'static str {
        match self {
            Self::Bool => "b",
            Self::Int32 => "i",
            Self::Uint32 => "u",
            Self::Int64 => "x",
            Self::Uint64 => "t",
            Self::Double => "d",
            Self::String => "s",
            Self::StringArray => "as",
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

    /// The encoding used across the C++ bridge.
    pub fn to_json(&self) -> String {
        use serde_json::Value as Json;

        match self {
            Self::Bool(v) => Json::from(*v),
            Self::Int32(v) => Json::from(*v),
            Self::Uint32(v) => Json::from(*v),
            Self::Int64(v) => Json::from(*v),
            Self::Uint64(v) => Json::from(*v),
            Self::Double(v) => Json::from(*v),
            Self::String(v) | Self::Color(v) => Json::from(v.as_str()),
            Self::StringArray(v) => Json::from(v.clone()),
        }
        .to_string()
    }

    /// Decodes JSON as type `ty`, without coercing between kinds.
    pub fn from_json(ty: ValueType, text: &str) -> Result<Value, String> {
        let json: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let value = match ty {
            ValueType::Bool => json.as_bool().map(Value::Bool),
            ValueType::Int32 | ValueType::Uint32 | ValueType::Int64 | ValueType::Uint64 => json
                .as_i64()
                .map(i128::from)
                .or_else(|| json.as_u64().map(i128::from))
                .and_then(|n| Value::from_integer(ty, n)),
            ValueType::Double => json.as_f64().map(Value::Double),
            ValueType::String => json.as_str().map(|s| Value::String(s.to_owned())),
            ValueType::StringArray => json.as_array().and_then(|items| {
                items
                    .iter()
                    .map(|item| item.as_str().map(str::to_owned))
                    .collect::<Option<_>>()
                    .map(Value::StringArray)
            }),
            ValueType::Color => json.as_str().map(|s| Value::Color(s.to_owned())),
        };
        value.ok_or_else(|| format!("{text} is not a valid '{}'", ty.signature()))
    }

    /// Parses the GVariant text format (`'dark'`, `uint32 5`, `@as []`, ...)
    /// for a value of the expected type.
    pub fn parse(ty: ValueType, text: &str) -> Result<Value, String> {
        let mut parser = TextParser { rest: text.trim() };
        parser.annotation(ty)?;
        let value = parser.value(ty)?;
        parser.skip_space();
        if !parser.rest.is_empty() {
            return Err(format!("unexpected trailing text '{}'", parser.rest));
        }
        Ok(value)
    }
}

/// Formats in the GVariant text format.
impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fn quoted(f: &mut fmt::Formatter<'_>, s: &str) -> fmt::Result {
            f.write_str("'")?;
            for c in s.chars() {
                match c {
                    '\'' | '\\' => write!(f, "\\{c}")?,
                    '\n' => f.write_str("\\n")?,
                    '\r' => f.write_str("\\r")?,
                    '\t' => f.write_str("\\t")?,
                    c => write!(f, "{c}")?,
                }
            }
            f.write_str("'")
        }

        match self {
            Self::Bool(v) => write!(f, "{v}"),
            Self::Int32(v) => write!(f, "{v}"),
            Self::Uint32(v) => write!(f, "{v}"),
            Self::Int64(v) => write!(f, "{v}"),
            Self::Uint64(v) => write!(f, "{v}"),
            Self::Double(v) => write!(f, "{v}"),
            Self::String(v) | Self::Color(v) => quoted(f, v),
            Self::StringArray(v) => {
                f.write_str("[")?;
                for (i, item) in v.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    quoted(f, item)?;
                }
                f.write_str("]")
            }
        }
    }
}

struct TextParser<'a> {
    rest: &'a str,
}

impl<'a> TextParser<'a> {
    fn skip_space(&mut self) {
        self.rest = self.rest.trim_start();
    }

    fn eat(&mut self, c: char) -> bool {
        self.skip_space();
        match self.rest.strip_prefix(c) {
            Some(rest) => {
                self.rest = rest;
                true
            }
            None => false,
        }
    }

    /// A bare word: everything up to whitespace or array punctuation.
    fn word(&mut self) -> &'a str {
        self.skip_space();
        let end = self
            .rest
            .find(|c: char| c.is_whitespace() || matches!(c, ',' | ']' | '['))
            .unwrap_or(self.rest.len());
        let (word, rest) = self.rest.split_at(end);
        self.rest = rest;
        word
    }

    /// Consumes an optional `@sig` or type keyword and checks it matches `ty`.
    fn annotation(&mut self, ty: ValueType) -> Result<(), String> {
        let saved = self.rest;
        let word = self.word();
        let annotated = if let Some(signature) = word.strip_prefix('@') {
            Some(signature)
        } else {
            match word {
                "boolean" => Some("b"),
                "int32" => Some("i"),
                "uint32" => Some("u"),
                "int64" => Some("x"),
                "uint64" => Some("t"),
                "double" => Some("d"),
                "string" => Some("s"),
                "byte" | "int16" | "uint16" | "handle" | "objectpath" | "signature" => Some(word),
                _ => None,
            }
        };
        match annotated {
            Some(signature) if signature != ty.signature() => Err(format!(
                "type annotation '{word}' does not match type '{}'",
                ty.signature()
            )),
            Some(_) => Ok(()),
            None => {
                self.rest = saved;
                Ok(())
            }
        }
    }

    fn value(&mut self, ty: ValueType) -> Result<Value, String> {
        match ty {
            ValueType::Color => self.string().map(Value::Color),
            ValueType::Bool => match self.word() {
                "true" => Ok(Value::Bool(true)),
                "false" => Ok(Value::Bool(false)),
                other => Err(format!("'{other}' is not a boolean")),
            },
            ValueType::Int32 | ValueType::Uint32 | ValueType::Int64 | ValueType::Uint64 => {
                let word = self.word();
                parse_integer(word)
                    .and_then(|n| Value::from_integer(ty, n))
                    .ok_or_else(|| format!("'{word}' is not a valid '{}'", ty.signature()))
            }
            ValueType::Double => {
                let word = self.word();
                // Decimal first ("017" is seventeen), then hexadecimal.
                word.parse::<f64>()
                    .ok()
                    .or_else(|| parse_integer(word).map(|n| n as f64))
                    // Infinities and NaN cannot cross the JSON bridge.
                    .filter(|d| d.is_finite())
                    .map(Value::Double)
                    .ok_or_else(|| format!("'{word}' is not a finite number"))
            }
            ValueType::String => self.string().map(Value::String),
            ValueType::StringArray => {
                if !self.eat('[') {
                    return Err("expected '[' to start an array of strings".into());
                }
                let mut items = Vec::new();
                if self.eat(']') {
                    return Ok(Value::StringArray(items));
                }
                loop {
                    items.push(self.string()?);
                    if self.eat(']') {
                        return Ok(Value::StringArray(items));
                    }
                    if !self.eat(',') {
                        return Err("expected ',' or ']' in array".into());
                    }
                }
            }
        }
    }

    fn string(&mut self) -> Result<String, String> {
        self.skip_space();
        let mut chars = self.rest.char_indices();
        let quote = match chars.next() {
            Some((_, c @ ('\'' | '"'))) => c,
            _ => return Err(format!("expected a quoted string, found '{}'", self.rest)),
        };
        let mut out = String::new();
        while let Some((i, c)) = chars.next() {
            if c == quote {
                self.rest = &self.rest[i + 1..];
                return Ok(out);
            }
            if c != '\\' {
                out.push(c);
                continue;
            }
            let (_, escape) = chars.next().ok_or("unterminated escape")?;
            match escape {
                'a' => out.push('\u{7}'),
                'b' => out.push('\u{8}'),
                'f' => out.push('\u{c}'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'v' => out.push('\u{b}'),
                '\n' => {}
                'u' | 'U' => {
                    let digits = if escape == 'u' { 4 } else { 8 };
                    let hex: String = (0..digits)
                        .filter_map(|_| chars.next().map(|(_, c)| c))
                        .collect();
                    let c = Some(hex.as_str())
                        .filter(|h| h.len() == digits)
                        .and_then(|h| u32::from_str_radix(h, 16).ok())
                        .and_then(char::from_u32)
                        .filter(|&c| c != '\0')
                        .ok_or_else(|| format!("invalid unicode escape '\\{escape}{hex}'"))?;
                    out.push(c);
                }
                other => out.push(other),
            }
        }
        Err("unterminated string".into())
    }
}

/// Whether `text` is `#rgb`, `#rrggbb` or `#aarrggbb`, as `QColor` reads them.
pub fn is_color(text: &str) -> bool {
    text.strip_prefix('#').is_some_and(|digits| {
        matches!(digits.len(), 3 | 6 | 8) && digits.chars().all(|c| c.is_ascii_hexdigit())
    })
}

/// Decimal, `0x` hexadecimal and leading-zero octal integers, with a sign.
fn parse_integer(word: &str) -> Option<i128> {
    let (negative, digits) = match word.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, word.strip_prefix('+').unwrap_or(word)),
    };
    let (radix, digits) = if let Some(hex) = digits
        .strip_prefix("0x")
        .or_else(|| digits.strip_prefix("0X"))
    {
        (16, hex)
    } else if digits.len() > 1 && digits.starts_with('0') {
        (8, &digits[1..])
    } else {
        (10, digits)
    };
    if !digits.chars().all(|c| c.is_digit(radix)) {
        return None;
    }
    let n = i128::from_str_radix(digits, radix).ok()?;
    Some(if negative { -n } else { n })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_supported_type() {
        let cases = [
            (ValueType::Bool, "true", Value::Bool(true)),
            (ValueType::Int32, " -0x10 ", Value::Int32(-16)),
            (ValueType::Uint32, "uint32 7", Value::Uint32(7)),
            (
                ValueType::Int64,
                "int64 -9223372036854775808",
                Value::Int64(i64::MIN),
            ),
            (
                ValueType::Uint64,
                "@t 18446744073709551615",
                Value::Uint64(u64::MAX),
            ),
            (ValueType::Double, "1", Value::Double(1.0)),
            (ValueType::Double, "2.5e1", Value::Double(25.0)),
            (ValueType::Double, "017", Value::Double(17.0)),
            (ValueType::Double, "0x10", Value::Double(16.0)),
            (
                ValueType::String,
                r#""a'bè\n""#,
                Value::String("a'bè\n".into()),
            ),
            (ValueType::StringArray, "@as []", Value::StringArray(vec![])),
            (
                ValueType::StringArray,
                "['a', \"b,]\"]",
                Value::StringArray(vec!["a".into(), "b,]".into()]),
            ),
            (
                ValueType::Color,
                "'#80336688'",
                Value::Color("#80336688".into()),
            ),
        ];
        for (ty, text, expected) in cases {
            assert_eq!(Value::parse(ty, text), Ok(expected), "{text}");
        }
    }

    #[test]
    fn rejects_malformed_values() {
        for (ty, text) in [
            (ValueType::Bool, "1"),
            (ValueType::Int32, "2147483648"),
            (ValueType::Uint32, "-1"),
            (ValueType::Int32, "1.5"),
            (ValueType::Int32, "uint32 1"),
            (ValueType::Double, "nan"),
            (ValueType::String, "unquoted"),
            (ValueType::String, "'open"),
            (ValueType::String, "'a' 'b'"),
            (ValueType::StringArray, "['a',]"),
            (ValueType::StringArray, "['a' 'b']"),
        ] {
            assert!(Value::parse(ty, text).is_err(), "{text} should fail");
        }
    }

    #[test]
    fn display_round_trips() {
        let value = Value::StringArray(vec!["it's".into(), "a\\b\nc".into()]);
        assert_eq!(
            Value::parse(ValueType::StringArray, &value.to_string()),
            Ok(value)
        );
    }

    #[test]
    fn json_is_exact_and_strict() {
        for value in [
            Value::Bool(true),
            Value::Int64(i64::MIN),
            Value::Uint64(u64::MAX),
            Value::Double(0.1),
            Value::String("a\"b\n".into()),
            Value::StringArray(vec!["x".into()]),
            Value::Color("#336688".into()),
        ] {
            let json = value.to_json();
            assert_eq!(Value::from_json(value.value_type(), &json), Ok(value));
        }
        for (ty, json) in [
            (ValueType::Int32, "1.5"),
            (ValueType::Int32, "\"1\""),
            (ValueType::Uint32, "-1"),
            (ValueType::Bool, "0"),
            (ValueType::String, "null"),
            (ValueType::StringArray, "[\"a\", 1]"),
        ] {
            assert!(Value::from_json(ty, json).is_err(), "{json}");
        }
    }
}
