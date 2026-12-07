// SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
// SPDX-License-Identifier: GPL-3.0-or-later

// Loads real QML against the built Liri.Settei plugin.
//
// Runs with SETTEI_BACKEND=memory, or with SETTEI_TEST_DCONF=1 inside a
// private D-Bus session. `--example <file>` instead loads an application and
// fails on any warning.

#include <QtCore/QDir>
#include <QtCore/QElapsedTimer>
#include <QtCore/QProcess>
#include <QtCore/QRegularExpression>
#include <QtQml/QJSValue>
#include <QtCore/QFile>
#include <QtCore/QTemporaryDir>
#include <QtGui/QColor>
#include <QtGui/QGuiApplication>
#include <QtQml/QQmlApplicationEngine>
#include <QtQml/QQmlComponent>
#include <QtQml/QQmlEngine>
#include <QtTest/QSignalSpy>
#include <QtTest/QTest>

#include <cstring>
#include <memory>

namespace {

const char *const keys[] = {"colorScheme", "accentColor", "clockShowSeconds", "cursorSize",
                            "textScalingFactor", "fontName", "greeting", "favoriteApps",
                            "idleDelay", "launchCount", "lastLogin", "highlightColor"};

bool useDconf()
{
    return qEnvironmentVariableIntValue("SETTEI_TEST_DCONF") == 1;
}

void expectWarning(const char *pattern)
{
    QTest::ignoreMessage(QtWarningMsg, QRegularExpression(QString::fromLatin1(pattern)));
}

} // namespace

class TestSettings : public QObject
{
    Q_OBJECT

    using Object = std::unique_ptr<QObject>;

    QQmlEngine m_engine;

    Object create(const QByteArray &body, const QByteArray &locale = "en_US",
                  const QByteArray &schema = "org.example.desktop.interface")
    {
        QQmlComponent component(&m_engine);
        component.setData("import QtQml\nimport Liri.Settei 1.0\nSettings {\n"
                          "schema: \"" + schema + "\"\nlocale: \"" + locale + "\"\n" + body
                              + "\n}\n",
                          QUrl());
        Object object(component.create());
        if (!object)
            qCritical().noquote() << component.errorString();
        return object;
    }

    // What a newly started program would see.
    QVariant stored(const char *name)
    {
        const Object object = create("");
        return object ? object->property(name) : QVariant();
    }

    static void reset(QObject *object, const QString &key)
    {
        QVERIFY(QMetaObject::invokeMethod(object, "reset", Q_ARG(QString, key)));
    }

    static QString call(QObject *object, const char *method, const QString &key)
    {
        QString result;
        QMetaObject::invokeMethod(object, method, Q_RETURN_ARG(QString, result),
                                  Q_ARG(QString, key));
        return result;
    }

    static void dconf(const QStringList &arguments, QString *output = nullptr)
    {
        QProcess process;
        process.start(QStringLiteral("dconf"), arguments);
        QVERIFY(process.waitForFinished(10000));
        QCOMPARE(process.exitCode(), 0);
        if (output)
            *output = QString::fromUtf8(process.readAllStandardOutput()).trimmed();
    }

private Q_SLOTS:
    void initTestCase()
    {
        m_engine.addImportPath(QStringLiteral(QML_IMPORT_DIR));
        if (useDconf()) {
            QDir(qEnvironmentVariable("XDG_CONFIG_HOME")).removeRecursively();
            QVERIFY(QDir().mkpath(qEnvironmentVariable("XDG_CONFIG_HOME")));
            QVERIFY(QDir().mkpath(qEnvironmentVariable("XDG_RUNTIME_DIR")));
        }
    }

    void init()
    {
        QTest::failOnWarning(QRegularExpression(QStringLiteral(".")));
        const Object object = create("");
        QVERIFY(object);
        for (const char *key : keys)
            reset(object.get(), QString::fromLatin1(key));
        QCoreApplication::processEvents();
    }

    void everyKeyIsAProperty()
    {
        const Object s = create("");
        QVERIFY(s);
        for (const char *key : keys)
            QVERIFY2(s->property(key).isValid(), key);
        QCOMPARE(s->property("colorScheme").toInt(), 0);
        QCOMPARE(s->property("accentColor").toString(), QStringLiteral("purple")); // override
        QCOMPARE(s->property("clockShowSeconds").toBool(), false);
        QCOMPARE(s->property("cursorSize").toInt(), 32); // override
        QCOMPARE(s->property("textScalingFactor").toDouble(), 1.0);
        QCOMPARE(s->property("favoriteApps").toStringList(),
                 QStringList({"org.example.Files", "org.example.Terminal"}));
        QCOMPARE(s->property("idleDelay").toInt(), 300);
        QCOMPARE(s->property("launchCount").toDouble(), 0.0);
        QCOMPARE(s->property("lastLogin").toInt(), 0);
    }

    // The way applications use it: QML types, bindings and signals.
    void usageFromQml()
    {
        QQmlComponent component(&m_engine);
        component.setData(R"(
            import QtQml
            import Liri.Settei
            QtObject {
                id: root
                // Declared before the Settings object it reads.
                property int bound: settings.cursorSize
                property var assigned: []
                property int notified: 0
                property string types
                property Settings settings: Settings {
                    id: settings
                    schema: "org.example.desktop.interface"
                    onValueChanged: (key, value) => root.assigned.push(key + "=" + value)
                }
                property Connections connections: Connections {
                    target: settings
                    function onCursorSizeChanged() { root.notified++ }
                }
                function edit() {
                    types = [typeof settings.cursorSize, typeof settings.launchCount,
                             typeof settings.clockShowSeconds, typeof settings.greeting].join()
                    settings.cursorSize = 40
                    settings.favoriteApps = ["a"]
                    settings.favoriteApps.push("b")
                    settings.launchCount += 2
                }
            }
        )", QUrl());
        const Object root(component.create());
        QVERIFY2(root, qPrintable(component.errorString()));
        QCOMPARE(root->property("bound").toInt(), 32);

        QVERIFY(QMetaObject::invokeMethod(root.get(), "edit"));
        QCOMPARE(root->property("types").toString(), QStringLiteral("number,number,boolean,string"));
        QCOMPARE(root->property("bound").toInt(), 40);
        QCoreApplication::processEvents(); // our own change notifications
        QCOMPARE(root->property("notified").toInt(), 1);
        QVERIFY(root->property("assigned").toStringList().contains(QStringLiteral("cursorSize=40")));
        QCOMPARE(stored("favoriteApps").toStringList(), QStringList({"a", "b"}));
        QCOMPARE(stored("launchCount").toDouble(), 2.0);
    }

    void enumsAreNumbersWithNamedValues()
    {
        QTemporaryDir dir;
        QVERIFY(QDir(dir.path()).mkpath(QStringLiteral("App")));
        const auto write = [&dir](const char *name, const char *contents) {
            QFile file(dir.filePath(QString::fromLatin1(name)));
            return file.open(QIODevice::WriteOnly) && file.write(contents) > 0;
        };
        // As applications often have it: a singleton.
        QVERIFY(write("App/qmldir", "module App\nsingleton Config 1.0 Config.qml\n"));
        QVERIFY(write("App/Config.qml",
                      "pragma Singleton\n"
                      "import Liri.Settei\n"
                      "Settings { schema: \"org.example.desktop.interface\" }\n"));

        QQmlEngine engine;
        engine.addImportPath(QStringLiteral(QML_IMPORT_DIR));
        engine.addImportPath(dir.path());
        QQmlComponent component(&engine);
        component.setData(R"(
            import QtQml
            import App
            QtObject {
                property bool dark: Config.colorScheme === Config.ColorScheme.PreferDark
                property var seen: []
                function edit() {
                    seen = [Config.colorScheme, Config.ColorScheme.Default,
                            Config.ColorScheme.PreferLight]
                    Config.colorScheme = Config.ColorScheme.PreferDark
                }
                function misuse(value) { Config.colorScheme = value }
                function overwrite() { Config.ColorScheme = 1 }
            }
        )", QUrl());
        const Object root(component.create());
        QVERIFY2(root, qPrintable(component.errorString()));
        QCOMPARE(root->property("dark").toBool(), false);

        QVERIFY(QMetaObject::invokeMethod(root.get(), "edit"));
        QCOMPARE(root->property("seen").value<QJSValue>().toVariant().toList(),
                 QVariantList({0, 0, 2}));
        QCOMPARE(root->property("dark").toBool(), true);
        QCOMPARE(stored("colorScheme").toInt(), 1);
        if (useDconf()) {
            // The nick is what is stored.
            QString printed;
            dconf({"read", "/org/example/desktop/interface/color-scheme"}, &printed);
            QCOMPARE(printed, QStringLiteral("'prefer-dark'"));
        }

        expectWarning("9 is not a value of ColorScheme");
        QVERIFY(QMetaObject::invokeMethod(root.get(), "misuse", Q_ARG(QVariant, 9)));
        expectWarning("does not have type 'enum'");
        QVERIFY(QMetaObject::invokeMethod(root.get(), "misuse", Q_ARG(QVariant, "default")));
        expectWarning("ColorScheme is read-only");
        QVERIFY(QMetaObject::invokeMethod(root.get(), "overwrite"));
        QCOMPARE(stored("colorScheme").toInt(), 1);
    }

    void colorsAreQtColors()
    {
        const Object s = create("");
        QVERIFY(s);
        QCOMPARE(s->property("highlightColor").typeId(), int(QMetaType::QColor));
        QCOMPARE(s->property("highlightColor").value<QColor>(), QColor(0x33, 0x66, 0x88));

        QVERIFY(s->setProperty("highlightColor", QColor(255, 0, 0, 128)));
        QCOMPARE(stored("highlightColor").value<QColor>(), QColor(255, 0, 0, 128));

        QVERIFY(s->setProperty("highlightColor", "red")); // as a color property would
        QCOMPARE(s->property("highlightColor").typeId(), int(QMetaType::QColor));
        QCOMPARE(stored("highlightColor").value<QColor>(), QColor(Qt::red));

        expectWarning("does not have type 'color'");
        QVERIFY(s->setProperty("highlightColor", "reddish"));
        QCOMPARE(s->property("highlightColor").value<QColor>(), QColor(Qt::red));

        if (useDconf()) {
            QString printed;
            dconf({"read", "/org/example/desktop/interface/highlight-color"}, &printed);
            QCOMPARE(printed, QStringLiteral("'#ff0000'"));
        }
    }

    void propertiesCannotBeDeclared()
    {
        QQmlComponent component(&m_engine);
        component.setData("import Liri.Settei\nSettings { property int mine }", QUrl());
        QVERIFY(component.isError());
        QVERIFY(component.errorString().contains(QStringLiteral("cannot declare new properties")));
    }

    void summaryAndDescription()
    {
        const Object s = create("", "it_IT");
        QVERIFY(s);
        QCOMPARE(s->property("greeting").toString(), QStringLiteral("Benvenuto"));
        QCOMPARE(call(s.get(), "summary", "cursor-size"),
                 QStringLiteral("Dimensione del puntatore"));

        QVERIFY(s->setProperty("locale", "fr_FR"));
        QCOMPARE(s->property("greeting").toString(), QStringLiteral("Bienvenue"));
        QCOMPARE(call(s.get(), "description", "cursorSize"),
                 QStringLiteral("Taille du pointeur de la souris en pixels"));

        // Neither loading nor switching language stored anything.
        QCOMPARE(stored("greeting").toString(), QStringLiteral("Welcome"));

        expectWarning("has no key \"?nope");
        QCOMPARE(call(s.get(), "summary", "nope"), QString());
    }

    void changesAreStoredAndShared()
    {
        const Object a = create("");
        const Object b = create("");
        QVERIFY(a && b);
        QSignalSpy external(b.get(), SIGNAL(settingsChanged()));

        QVERIFY(a->setProperty("cursorSize", 40));
        QTRY_COMPARE(b->property("cursorSize").toInt(), 40);
        QCOMPARE(external.count(), 1);

        QVERIFY(a->setProperty("favoriteApps", QStringList({"x", "y \"z\""})));
        QTRY_COMPARE(b->property("favoriteApps").toStringList(), QStringList({"x", "y \"z\""}));

        QVERIFY(a->setProperty("idleDelay", 60.0)); // as JavaScript would
        QTRY_COMPARE(b->property("idleDelay").toInt(), 60);

        QVERIFY(a->setProperty("launchCount", 5000000000.0)); // beyond 32 bits
        QTRY_COMPARE(b->property("launchCount").toDouble(), 5000000000.0);

        reset(a.get(), QStringLiteral("cursorSize"));
        QCOMPARE(a->property("cursorSize").toInt(), 32);
        QTRY_COMPARE(b->property("cursorSize").toInt(), 32);
    }

    void invalidValuesAreRejectedAndReverted()
    {
        const Object s = create("");
        QVERIFY(s);

        expectWarning("above the maximum");
        QVERIFY(s->setProperty("cursorSize", 500));
        QCOMPARE(s->property("cursorSize").toInt(), 32);

        expectWarning("allowed choices");
        QVERIFY(s->setProperty("accentColor", "pink"));
        QCOMPARE(s->property("accentColor").toString(), QStringLiteral("purple"));

        expectWarning("does not have type 'uint'");
        QVERIFY(s->setProperty("idleDelay", "ninety"));
        QCOMPARE(s->property("idleDelay").toInt(), 300);

        expectWarning("does not have type 'uint'");
        QVERIFY(s->setProperty("idleDelay", 1.5));
        QCOMPARE(s->property("idleDelay").toInt(), 300);
    }

    void handlerAdjustingAnExternalChangeIsStored()
    {
        const Object writer = create("");
        const Object clamping
            = create("onValueChanged: {}\n"
                     "onSettingsChanged: if (this.cursorSize > 50) this.cursorSize = 50");
        QVERIFY(writer && clamping);

        QVERIFY(writer->setProperty("cursorSize", 60));
        QTRY_COMPARE(clamping->property("cursorSize").toInt(), 50);
        QTRY_COMPARE(writer->property("cursorSize").toInt(), 50);
    }

    void insistentHandlerDoesNotRecurse()
    {
        QQmlComponent component(&m_engine);
        component.setData(R"(
            import QtQml
            import Liri.Settei
            QtObject {
                property int attempts: 0
                property Settings settings: Settings {
                    id: settings
                    schema: "org.example.desktop.interface"
                }
                property Connections connections: Connections {
                    target: settings
                    function onCursorSizeChanged() { attempts++; settings.cursorSize = 500 }
                }
            }
        )", QUrl());
        const Object root(component.create());
        QVERIFY2(root, qPrintable(component.errorString()));
        QObject *settings = root->property("settings").value<QObject *>();

        for (int i = 0; i < 9; ++i)
            expectWarning("above the maximum");
        QVERIFY(settings->setProperty("cursorSize", 40)); // must return
        QVERIFY(root->property("attempts").toInt() <= 10);
        QCOMPARE(stored("cursorSize").toInt(), 40);
    }

    void mistakesAreReported()
    {
        expectWarning("unknown schema 'org.nope'");
        const Object unknown = create("", "en_US", "org.nope");
        QVERIFY(unknown);
        QVERIFY(!unknown->property("cursorSize").isValid());

        const Object s = create("");
        expectWarning("schema can only be set once");
        QVERIFY(s->setProperty("schema", "org.nope"));
        QCOMPARE(s->property("schema").toString(), QStringLiteral("org.example.desktop.interface"));
    }

    void objectsCanDieWithEventsPending()
    {
        const Object writer = create("");
        Object listener = create("");
        QVERIFY(writer && listener);

        QVERIFY(writer->setProperty("cursorSize", 48)); // queued for listener
        listener.reset();
        QCoreApplication::processEvents();
    }

    void roundingInAPropertyIsNeverWrittenBack()
    {
        if (!useDconf())
            QSKIP("only another program can store such values: QML numbers are doubles");

        // 2^53 + 1 and the largest uint64 have no exact double.
        const QString path = QStringLiteral("/org/example/desktop/interface/");
        const Object object = create("");
        QVERIFY(object);

        dconf({"write", path + "last-login", "int64 9007199254740993"});
        dconf({"write", path + "launch-count", "uint64 18446744073709551615"});
        QTRY_COMPARE(object->property("lastLogin").toDouble(), 9007199254740992.0);
        QTRY_COMPARE(object->property("launchCount").toDouble(), 18446744073709551615.0);
        // Switching language reloads every property.
        QVERIFY(object->setProperty("locale", "it_IT"));
        // Assigning what the property already holds stores nothing.
        QVERIFY(object->setProperty("lastLogin", object->property("lastLogin")));
        const Object fresh = create("");
        QTest::qWait(200);

        QString printed;
        dconf({"read", path + "last-login"}, &printed);
        QCOMPARE(printed, QStringLiteral("int64 9007199254740993"));
        dconf({"read", path + "launch-count"}, &printed);
        QCOMPARE(printed, QStringLiteral("uint64 18446744073709551615"));
    }

    void changesByAnotherProcess()
    {
        if (!useDconf())
            QSKIP("needs the dconf backend");

        const Object s = create("");
        QVERIFY(s);
        const QString path = QStringLiteral("/org/example/desktop/interface/");

        dconf({"write", path + "cursor-size", "72"});
        QTRY_COMPARE(s->property("cursorSize").toInt(), 72);

        dconf({"write", path + "favorite-apps", "['from', 'outside']"});
        QTRY_COMPARE(s->property("favoriteApps").toStringList(),
                     QStringList({"from", "outside"}));

        dconf({"reset", path + "cursor-size"});
        QTRY_COMPARE(s->property("cursorSize").toInt(), 32);

        QVERIFY(s->setProperty("cursorSize", 64));
        QString printed;
        dconf({"read", path + "cursor-size"}, &printed);
        QCOMPARE(printed, QStringLiteral("64"));

        // Create and destroy listeners while notifications keep arriving.
        QProcess writer;
        writer.start("sh", {"-c", "for i in $(seq 16 60); do dconf write " + path
                                      + "cursor-size $i; done"});
        QElapsedTimer timer;
        timer.start();
        while (writer.state() != QProcess::NotRunning && timer.elapsed() < 30000) {
            const Object shortLived = create("");
            QVERIFY(shortLived);
            QCoreApplication::processEvents(QEventLoop::AllEvents, 5);
        }
        // waitForFinished() returns false if it has already finished.
        QVERIFY(writer.state() == QProcess::NotRunning || writer.waitForFinished(30000));
        QCOMPARE(writer.exitCode(), 0);
        QTRY_COMPARE(s->property("cursorSize").toInt(), 60);
    }
};

// Loads an application, lets it settle and fails if anything was warned about.
static int loadExample(int argc, char *argv[])
{
    static int warnings = 0;
    static QtMessageHandler previous = nullptr;
    previous = qInstallMessageHandler(
        [](QtMsgType type, const QMessageLogContext &context, const QString &message) {
            // Fontconfig and the offscreen platform are not our concern.
            const bool platform = message.startsWith(QLatin1String("QFontDatabase"))
                || message.contains(QLatin1String("propagateSizeHints"));
            if (type != QtDebugMsg && type != QtInfoMsg && !platform)
                ++warnings;
            previous(type, context, message);
        });

    QGuiApplication app(argc, argv);
    QQmlApplicationEngine engine;
    engine.addImportPath(QStringLiteral(QML_IMPORT_DIR));
    engine.load(QUrl::fromLocalFile(QString::fromLocal8Bit(argv[2])));
    if (engine.rootObjects().isEmpty())
        return 1;
    QTest::qWait(500);
    return warnings == 0 ? 0 : 1;
}

int main(int argc, char *argv[])
{
    if (argc == 3 && std::strcmp(argv[1], "--example") == 0)
        return loadExample(argc, argv);

    QCoreApplication app(argc, argv);
    TestSettings test;
    return QTest::qExec(&test, argc, argv);
}

#include "tst_settei.moc"
