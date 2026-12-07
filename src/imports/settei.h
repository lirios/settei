// SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
// SPDX-License-Identifier: GPL-3.0-or-later

// The QML type Liri.Settei/Settings.
#pragma once

#include <QtCore/QHash>
#include <QtCore/QSet>
#include <QtCore/QString>
#include <QtCore/QVariant>
#include <QtQml/QQmlParserStatus>
#include <QtQml/QQmlPropertyMap>
#include <QtQml/qqmlregistration.h>

#include <cstdint>
#include <memory>

#include "rust/cxx.h"

class Settings;

namespace settei_bridge {

// Defined by the bridge, whose generated header includes this one.
enum class ValueKind : ::std::uint8_t;

// Handed to Rust, which calls notify() from backend threads. The receiver is
// shared with the Settings object, which detaches itself before it dies.
class ChangeListener
{
public:
    struct Receiver;

    explicit ChangeListener(std::shared_ptr<Receiver> receiver);

    void notify(rust::Str key) const;

private:
    std::shared_ptr<Receiver> m_receiver;
};

} // namespace settei_bridge

/*
 * Every key of `schema` becomes a property of the Settings element, named in
 * camelCase (color-scheme -> colorScheme) and holding the stored value or the
 * localised default. Assignments are validated and stored.
 *
 * An enum key holds a number. Its values are in a read-only property named
 * after the key: fill-mode has FillMode.PreserveAspectFit and so on.
 *
 * QML cannot declare further properties on such a type. Assignments are also
 * reported by valueChanged(key, value), inherited from QQmlPropertyMap.
 */
class Settings : public QQmlPropertyMap, public QQmlParserStatus
{
    Q_OBJECT
    Q_INTERFACES(QQmlParserStatus)
    Q_PROPERTY(QString schema READ schema WRITE setSchema NOTIFY schemaChanged)
    Q_PROPERTY(QString locale READ locale WRITE setLocale NOTIFY localeChanged)
    QML_ELEMENT

public:
    explicit Settings(QObject *parent = nullptr);
    ~Settings() override;

    QString schema() const;
    void setSchema(const QString &schema);

    // Language of summaries, descriptions and defaults, e.g. "it_IT".
    // An empty string selects the system's.
    QString locale() const;
    void setLocale(const QString &locale);

    // These take a key name or a property name. Bindings do not notice a
    // locale change by themselves: read `locale` in the binding too.
    Q_INVOKABLE QString summary(const QString &key) const;
    Q_INVOKABLE QString description(const QString &key) const;
    Q_INVOKABLE void reset(const QString &key);

    void classBegin() override;
    void componentComplete() override;

Q_SIGNALS:
    void schemaChanged();
    void localeChanged();
    // A value changed other than by assignment: another program, or reset().
    void settingsChanged();

protected:
    QVariant updateValue(const QString &name, const QVariant &input) override;

private:
    friend class settei_bridge::ChangeListener;
    struct EngineHandle;

    struct Key
    {
        QString property;
        settei_bridge::ValueKind kind;
    };

    bool ensureEngine() const;
    QString resolveKey(const QString &name) const;
    void createProperties();
    QVariant read(const QString &key) const;
    bool refresh(const QString &key);
    void applyExternalChange(const QString &key);

    QString m_schema;
    QString m_locale;

    // Created on demand, as summary() may be called before the schema is bound.
    mutable std::unique_ptr<EngineHandle> m_engine;
    mutable bool m_engineFailed = false;

    std::shared_ptr<settei_bridge::ChangeListener::Receiver> m_receiver;

    QHash<QString, Key> m_keys; // by key name
    QSet<QString> m_enums; // properties holding the values of an enum
    QHash<QString, int> m_rejections; // by key name, in this event loop turn
};
