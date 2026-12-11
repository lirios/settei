// SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
// SPDX-License-Identifier: GPL-3.0-or-later

#include "settei.h"

#include "settei/src/settei/bridge.rs.h"

#include <QtCore/QCoreApplication>
#include <QtCore/QLocale>
#include <QtCore/QMetaMethod>
#include <QtCore/QMutex>
#include <QtCore/QMutexLocker>
#include <QtCore/QStringList>
#include <QtGui/QColor>
#include <QtQml/QJSValue>
#include <QtQml/qqmlinfo.h>

#include <cmath>
#include <optional>
#include <utility>

namespace bridge = settei_bridge;

struct settei_bridge::ChangeListener::Receiver
{
    QMutex mutex;
    Settings *target = nullptr;
};

settei_bridge::ChangeListener::ChangeListener(std::shared_ptr<Receiver> receiver)
    : m_receiver(std::move(receiver))
{
}

void settei_bridge::ChangeListener::notify(rust::Str key) const
{
    const QString name = QString::fromUtf8(key.data(), qsizetype(key.size()));

    // The lock keeps the target alive while the event is posted; Qt drops
    // events still queued when the target is destroyed.
    const QMutexLocker locker(&m_receiver->mutex);
    if (Settings *target = m_receiver->target) {
        QMetaObject::invokeMethod(
            target, [target, name] { target->applyExternalChange(name); }, Qt::QueuedConnection);
    }
}

struct Settings::EngineHandle
{
    rust::Box<bridge::Engine> engine;
};

namespace {

constexpr int maxRejections = 8;

QString toQString(const rust::String &string)
{
    return QString::fromUtf8(string.data(), qsizetype(string.size()));
}

// A rust::Str is a view: `utf8` must outlive it.
rust::Str toRustStr(const QByteArray &utf8)
{
    return rust::Str(utf8.constData(), size_t(utf8.size()));
}

QString systemLocale()
{
    const QString fromEnvironment = toQString(bridge::engine_default_locale());
    return fromEnvironment.isEmpty() ? QLocale::system().name() : fromEnvironment;
}

QString toQString(rust::Str string)
{
    return QString::fromUtf8(string.data(), qsizetype(string.size()));
}

// An engine value -> a QVariant of the type matching the key.
QVariant toVariant(const bridge::Value &value)
{
    switch (bridge::value_kind(value)) {
    case bridge::ValueKind::Bool:
        return QVariant(bridge::value_bool(value));
    case bridge::ValueKind::Int32:
        return QVariant(int(bridge::value_int(value)));
    case bridge::ValueKind::Uint32:
        return QVariant(uint(bridge::value_uint(value)));
    case bridge::ValueKind::Int64:
        return QVariant(qlonglong(bridge::value_int(value)));
    case bridge::ValueKind::Uint64:
        return QVariant(qulonglong(bridge::value_uint(value)));
    case bridge::ValueKind::Double:
        return QVariant(bridge::value_double(value));
    case bridge::ValueKind::String:
        return QVariant(toQString(bridge::value_string(value)));
    case bridge::ValueKind::StringList: {
        QStringList strings;
        const rust::Vec<rust::String> items = bridge::value_strings(value);
        for (const rust::String &item : items)
            strings.append(toQString(item));
        return QVariant(strings);
    }
    case bridge::ValueKind::Color:
        return QVariant::fromValue(QColor::fromString(toQString(bridge::value_string(value))));
    case bridge::ValueKind::Enum:
        break; // the engine hands these out as Int32
    }
    return QVariant();
}

using EngineValue = std::optional<rust::Box<bridge::Value>>;

// Throws rust::Error if the number does not fit the integer kind.
EngineValue toInteger(bridge::ValueKind kind, const QVariant &value)
{
    switch (value.typeId()) {
    case QMetaType::Int:
    case QMetaType::Long:
    case QMetaType::LongLong:
    case QMetaType::Short:
        return bridge::new_int(kind, value.toLongLong());
    case QMetaType::UInt:
    case QMetaType::ULong:
    case QMetaType::ULongLong:
    case QMetaType::UShort:
        return bridge::new_uint(kind, value.toULongLong());
    case QMetaType::Double:
    case QMetaType::Float: {
        // JavaScript numbers are doubles; accept the integral ones.
        const double number = value.toDouble();
        if (!std::isfinite(number) || std::trunc(number) != number)
            return std::nullopt;
        if (number >= -std::ldexp(1.0, 63) && number < std::ldexp(1.0, 63))
            return bridge::new_int(kind, static_cast<qlonglong>(number));
        if (number >= 0 && number < std::ldexp(1.0, 64))
            return bridge::new_uint(kind, static_cast<qulonglong>(number));
        return std::nullopt;
    }
    default:
        return std::nullopt;
    }
}

bool isNumber(const QVariant &value)
{
    switch (value.typeId()) {
    case QMetaType::Int:
    case QMetaType::Long:
    case QMetaType::LongLong:
    case QMetaType::Short:
    case QMetaType::UInt:
    case QMetaType::ULong:
    case QMetaType::ULongLong:
    case QMetaType::UShort:
    case QMetaType::Double:
    case QMetaType::Float:
        return true;
    default:
        return false;
    }
}

EngineValue stringValue(const QString &string)
{
    const QByteArray utf8 = string.toUtf8();
    return bridge::new_string(toRustStr(utf8));
}

EngineValue stringListValue(const QStringList &strings)
{
    rust::Vec<rust::String> items;
    for (const QString &string : strings) {
        const QByteArray utf8 = string.toUtf8();
        items.push_back(rust::String(utf8.constData(), size_t(utf8.size())));
    }
    return bridge::new_strings(std::move(items));
}

// A property value -> an engine value. Deliberately does not coerce between
// kinds, so that e.g. "5" is not stored in an integer key.
EngineValue fromVariant(bridge::ValueKind kind, QVariant value)
{
    if (value.metaType() == QMetaType::fromType<QJSValue>())
        value = value.value<QJSValue>().toVariant();

    const int type = value.typeId();
    switch (kind) {
    case bridge::ValueKind::Bool:
        if (type != QMetaType::Bool)
            return std::nullopt;
        return bridge::new_bool(value.toBool());
    case bridge::ValueKind::Int32:
    case bridge::ValueKind::Uint32:
    case bridge::ValueKind::Int64:
    case bridge::ValueKind::Uint64:
    case bridge::ValueKind::Enum:
        return toInteger(kind, value);
    case bridge::ValueKind::Double:
        if (!isNumber(value) || !std::isfinite(value.toDouble()))
            return std::nullopt;
        return bridge::new_double(value.toDouble());
    case bridge::ValueKind::String:
        if (type != QMetaType::QString)
            return std::nullopt;
        return stringValue(value.toString());
    case bridge::ValueKind::StringList: {
        if (type == QMetaType::QStringList)
            return stringListValue(value.toStringList());
        if (type != QMetaType::QVariantList)
            return std::nullopt;
        QStringList strings;
        const QVariantList items = value.toList();
        for (const QVariant &item : items) {
            if (item.typeId() != QMetaType::QString)
                return std::nullopt;
            strings.append(item.toString());
        }
        return stringListValue(strings);
    }
    case bridge::ValueKind::Color: {
        // As for a QML color property, strings Qt understands are accepted.
        QColor color;
        if (type == QMetaType::QColor)
            color = value.value<QColor>();
        else if (type == QMetaType::QString)
            color = QColor::fromString(value.toString());
        if (!color.isValid())
            return std::nullopt;
        const QByteArray name
            = color.name(color.alpha() == 255 ? QColor::HexRgb : QColor::HexArgb).toLatin1();
        return bridge::new_color(toRustStr(name));
    }
    }
    return std::nullopt;
}

} // namespace

Settings::Settings(QObject *parent)
    : QQmlPropertyMap(this, parent)
    , m_locale(systemLocale())
{
}

Settings::~Settings()
{
    if (m_receiver) {
        const QMutexLocker locker(&m_receiver->mutex);
        m_receiver->target = nullptr;
    }
    if (m_engine) {
        // Dropping the listener unsubscribes.
        bridge::engine_watch(*m_engine->engine, nullptr);
    }
}

QString Settings::schema() const
{
    return m_schema;
}

void Settings::setSchema(const QString &schema)
{
    if (m_schema == schema)
        return;
    // Properties cannot be removed from a QQmlPropertyMap.
    if (!m_schema.isEmpty()) {
        qmlWarning(this) << "schema can only be set once";
        return;
    }
    m_schema = schema;

    // Now rather than on completion, so that bindings find the properties.
    createProperties();
    Q_EMIT schemaChanged();
}

QString Settings::locale() const
{
    return m_locale;
}

void Settings::setLocale(const QString &locale)
{
    const QString effective = locale.isEmpty() ? systemLocale() : locale;
    if (m_locale == effective)
        return;
    m_locale = effective;

    if (m_engine) {
        const QByteArray utf8 = m_locale.toUtf8();
        bridge::engine_set_locale(*m_engine->engine, toRustStr(utf8));
        // Keys without a user value now have a different default.
        const QStringList keys = m_keys.keys();
        for (const QString &key : keys)
            refresh(key);
    }
    Q_EMIT localeChanged();
}

QString Settings::summary(const QString &key) const
{
    const QString resolved = resolveKey(key);
    if (resolved.isEmpty())
        return QString();
    const QByteArray utf8 = resolved.toUtf8();
    return toQString(bridge::engine_summary(*m_engine->engine, toRustStr(utf8)));
}

QString Settings::description(const QString &key) const
{
    const QString resolved = resolveKey(key);
    if (resolved.isEmpty())
        return QString();
    const QByteArray utf8 = resolved.toUtf8();
    return toQString(bridge::engine_description(*m_engine->engine, toRustStr(utf8)));
}

void Settings::reset(const QString &key)
{
    const QString resolved = resolveKey(key);
    if (resolved.isEmpty())
        return;
    const QByteArray utf8 = resolved.toUtf8();
    try {
        bridge::engine_reset(*m_engine->engine, toRustStr(utf8));
    } catch (const rust::Error &error) {
        qmlWarning(this) << "could not reset " << resolved << ": " << error.what();
        return;
    }
    // Do not wait for the backend's notification.
    applyExternalChange(resolved);
}

void Settings::classBegin()
{
}

void Settings::componentComplete()
{
    if (m_schema.isEmpty())
        qmlWarning(this) << "no schema set";
}

bool Settings::ensureEngine() const
{
    if (m_engine)
        return true;
    if (m_schema.isEmpty() || m_engineFailed)
        return false;

    // The identity QSettings would use; the Windows registry is organised by it.
    const QString organization = QCoreApplication::organizationName().isEmpty()
        ? QCoreApplication::organizationDomain()
        : QCoreApplication::organizationName();
    const QByteArray organizationUtf8 = organization.toUtf8();
    const QByteArray application = QCoreApplication::applicationName().toUtf8();
    bridge::set_application(toRustStr(organizationUtf8), toRustStr(application));

    const QByteArray schema = m_schema.toUtf8();
    const QByteArray locale = m_locale.toUtf8();
    try {
        m_engine.reset(
            new EngineHandle{bridge::engine_new(toRustStr(schema), toRustStr(locale))});
    } catch (const rust::Error &error) {
        m_engineFailed = true;
        qmlWarning(this) << error.what();
        return false;
    }
    return true;
}

// The key for a key or property name; empty, with a warning, if there is none.
QString Settings::resolveKey(const QString &name) const
{
    if (!ensureEngine())
        return QString();
    const QByteArray utf8 = name.toUtf8();
    const QString key = toQString(bridge::engine_resolve_key(*m_engine->engine, toRustStr(utf8)));
    if (key.isEmpty())
        qmlWarning(this) << "schema " << m_schema << " has no key " << name;
    return key;
}

void Settings::createProperties()
{
    if (!ensureEngine())
        return;
    bridge::Engine &engine = *m_engine->engine;

    // Listen before loading, so that no change can slip in between.
    m_receiver = std::make_shared<bridge::ChangeListener::Receiver>();
    m_receiver->target = this;
    try {
        bridge::engine_watch(engine, std::make_unique<bridge::ChangeListener>(m_receiver));
    } catch (const rust::Error &error) {
        qmlWarning(this) << "external changes will not be seen: " << error.what();
    }

    const rust::Vec<rust::String> names = bridge::engine_keys(engine);
    for (const rust::String &name : names) {
        const QString key = toQString(name);
        const QByteArray keyUtf8 = key.toUtf8();
        const QString property
            = toQString(bridge::engine_property_name(engine, toRustStr(keyUtf8)));

        // A key must not hide a member of this type. Ask the static meta-object:
        // looking a name up in the live one creates the property.
        const QByteArray propertyUtf8 = property.toUtf8();
        bool taken = staticMetaObject.indexOfProperty(propertyUtf8.constData()) >= 0;
        for (int i = 0; !taken && i < staticMetaObject.methodCount(); ++i)
            taken = staticMetaObject.method(i).name() == propertyUtf8;
        if (taken) {
            qmlWarning(this) << "key " << key << " is not available: Settings already has a member "
                             << property;
            continue;
        }

        const bridge::ValueKind kind = bridge::engine_key_type(engine, toRustStr(keyUtf8));
        m_keys.insert(key, {property, kind});
        if (kind == bridge::ValueKind::Enum) {
            const QString type = toQString(bridge::engine_enum_name(engine, toRustStr(keyUtf8)));
            const auto names = bridge::engine_enum_names(engine, toRustStr(keyUtf8));
            const auto numbers = bridge::engine_enum_values(engine, toRustStr(keyUtf8));
            QVariantMap values;
            for (size_t i = 0; i < names.size(); ++i)
                values.insert(toQString(names[i]), numbers[i]);
            // Before the key's own property, so that its bindings find them.
            m_enums.insert(type);
            insert(type, values);
        }
        insert(property, read(key));
    }
}

// The stored value or default, as QML will hold it.
QVariant Settings::read(const QString &key) const
{
    const QByteArray utf8 = key.toUtf8();
    QVariant value;
    try {
        value = toVariant(*bridge::engine_get(*m_engine->engine, toRustStr(utf8)));
    } catch (const rust::Error &error) {
        qmlWarning(this) << "could not read " << key << ": " << error.what();
        return QVariant();
    }

    // JavaScript has no 64-bit integers.
    const bridge::ValueKind kind = m_keys.value(key).kind;
    if (kind == bridge::ValueKind::Int64 || kind == bridge::ValueKind::Uint64)
        value.convert(QMetaType::fromType<double>());
    return value;
}

// Updates the property from the store; true if it changed.
bool Settings::refresh(const QString &key)
{
    const auto found = m_keys.constFind(key);
    if (found == m_keys.constEnd())
        return false;
    const QString property = found->property;
    const QVariant next = read(key);
    if (!next.isValid() || value(property) == next)
        return false;
    // Unlike an assignment, insert() does not call updateValue().
    insert(property, next);
    return true;
}

// Called for assignments only; returns what the property will hold.
QVariant Settings::updateValue(const QString &name, const QVariant &input)
{
    const QString key
        = m_engine ? toQString(bridge::engine_resolve_key(*m_engine->engine,
                                                          toRustStr(name.toUtf8())))
                   : QString();
    if (m_enums.contains(name)) {
        qmlWarning(this) << name << " is read-only";
        return value(name);
    }
    if (!m_keys.contains(key))
        return input;

    const bridge::ValueKind kind = m_keys.value(key).kind;

    QString problem;
    try {
        if (const EngineValue value = fromVariant(kind, input)) {
            const QByteArray utf8 = key.toUtf8();
            bridge::engine_set(*m_engine->engine, toRustStr(utf8), **value);
            return read(key);
        }
        problem = QStringLiteral("the value does not have type '%1'")
                      .arg(toQString(bridge::kind_name(kind)));
    } catch (const rust::Error &error) {
        problem = QString::fromUtf8(error.what());
    }
    qmlWarning(this) << "could not save " << name << ": " << problem;

    // Reverting notifies a change. A handler that answers it with another
    // invalid value would recurse for ever, so eventually let it have its way:
    // assigning what the property already holds notifies nothing.
    int &rejections = m_rejections[key];
    if (rejections == 0) {
        QMetaObject::invokeMethod(
            this, [this, key] { m_rejections.remove(key); }, Qt::QueuedConnection);
    }
    return ++rejections > maxRejections ? input : read(key);
}

void Settings::applyExternalChange(const QString &key)
{
    if (refresh(key))
        Q_EMIT settingsChanged();
}
