// SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
// SPDX-License-Identifier: GPL-3.0-or-later

//! Conversions between setting values and the `QVariant`s that QML holds.

use cxx_qt_lib::{QColor, QColorNameFormat, QList, QMetaTypeType, QString, QStringList, QVariant};

use super::settings::qobject::plain_variant;
use crate::value::{Value, ValueType};

/// A value as a property holds it, with the type that matches its key.
pub fn to_variant(value: &Value) -> QVariant {
    match value {
        Value::Bool(v) => QVariant::from(v),
        Value::Int32(v) => QVariant::from(v),
        Value::Uint32(v) => QVariant::from(v),
        // JavaScript has no 64-bit integers
        Value::Int64(v) => QVariant::from(&(*v as f64)),
        Value::Uint64(v) => QVariant::from(&(*v as f64)),
        Value::Double(v) => QVariant::from(v),
        Value::String(v) => QVariant::from(&QString::from(v)),
        Value::StringArray(v) => {
            let strings: QList<QString> = v.iter().map(QString::from).collect();
            QVariant::from(&QStringList::from(&strings))
        }
        // The engine only hands out colors that Qt can read
        Value::Color(v) => QVariant::from(&QColor::try_from(v.as_str()).unwrap_or_default()),
    }
}

/// The value of type `ty` that was assigned to a property. It deliberately does
/// not coerce between types, so that e.g. "5" is not stored in an integer key.
/// `type_name` is what an error calls the type.
pub fn from_variant(ty: ValueType, type_name: &str, input: &QVariant) -> Result<Value, String> {
    let input = plain_variant(input);
    let mismatch = || format!("the value does not have type '{type_name}'");

    let value = match ty {
        ValueType::Bool => of_type(&input, QMetaTypeType::Bool).map(Value::Bool),
        ValueType::Int32 | ValueType::Uint32 | ValueType::Int64 | ValueType::Uint64 => {
            let number = integer(&input).ok_or_else(mismatch)?;
            return Value::from_integer(ty, number)
                .ok_or_else(|| format!("{number} is not a valid {type_name}"));
        }
        ValueType::Double => number(&input)
            .filter(|number| number.is_finite())
            .map(Value::Double),
        ValueType::String => string(&input).map(Value::String),
        ValueType::StringArray => strings(&input).map(Value::StringArray),
        ValueType::Color => color(&input).map(Value::Color),
    };
    value.ok_or_else(mismatch)
}

/// The content of a variant that holds exactly this type
fn of_type<T: cxx_qt_lib::QVariantValue>(input: &QVariant, ty: QMetaTypeType) -> Option<T> {
    (input.type_id() == ty).then(|| input.value()).flatten()
}

fn signed(input: &QVariant) -> Option<i128> {
    let ty = input.type_id();
    let is_signed = [
        QMetaTypeType::Int,
        QMetaTypeType::Long,
        QMetaTypeType::LongLong,
        QMetaTypeType::Short,
    ]
    .contains(&ty);
    is_signed
        .then(|| input.value::<i64>())
        .flatten()
        .map(Into::into)
}

fn unsigned(input: &QVariant) -> Option<i128> {
    let ty = input.type_id();
    let is_unsigned = [
        QMetaTypeType::UInt,
        QMetaTypeType::ULong,
        QMetaTypeType::ULongLong,
        QMetaTypeType::UShort,
    ]
    .contains(&ty);
    is_unsigned
        .then(|| input.value::<u64>())
        .flatten()
        .map(Into::into)
}

fn floating(input: &QVariant) -> Option<f64> {
    let ty = input.type_id();
    (ty == QMetaTypeType::Double || ty == QMetaTypeType::Float)
        .then(|| input.value())
        .flatten()
}

fn integer(input: &QVariant) -> Option<i128> {
    signed(input).or_else(|| unsigned(input)).or_else(|| {
        // JavaScript numbers are doubles; accept the integral ones that fit
        // in 64 bits
        let number = floating(input)?;
        let fits = number >= -(2f64.powi(63)) && number < 2f64.powi(64);
        (number.trunc() == number && fits).then_some(number as i128)
    })
}

fn number(input: &QVariant) -> Option<f64> {
    floating(input).or_else(|| signed(input).or_else(|| unsigned(input)).map(|n| n as f64))
}

fn string(input: &QVariant) -> Option<String> {
    of_type::<QString>(input, QMetaTypeType::QString).map(|s| s.to_string())
}

fn strings(input: &QVariant) -> Option<Vec<String>> {
    if let Some(list) = of_type::<QStringList>(input, QMetaTypeType::QStringList) {
        return Some(QList::from(&list).iter().map(QString::to_string).collect());
    }
    of_type::<QList<QVariant>>(input, QMetaTypeType::QVariantList)?
        .iter()
        .map(string)
        .collect()
}

/// As for a QML color property, strings that Qt understands are accepted
fn color(input: &QVariant) -> Option<String> {
    let color = of_type::<QColor>(input, QMetaTypeType::QColor)
        .or_else(|| QColor::try_from(string(input)?.as_str()).ok())?;
    if !color.is_valid() {
        return None;
    }
    let format = if color.alpha() == 255 {
        QColorNameFormat::HexRgb
    } else {
        QColorNameFormat::HexArgb
    };
    Some(color.name(format).to_string())
}
