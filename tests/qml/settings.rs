// SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
// SPDX-License-Identifier: GPL-3.0-or-later

//! Loads real QML against the built Liri.Settei plugin.
//!
//! Runs with `SETTEI_BACKEND=memory`, or with `SETTEI_TEST_DCONF=1` inside a
//! private D-Bus session. Arguments select the tests whose names contain one of
//! them.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use settei_qml_tests::{Qml, application, module_dir, process_events, run_for, take_warnings};

const KEYS: [&str; 12] = [
    "colorScheme",
    "accentColor",
    "clockShowSeconds",
    "cursorSize",
    "textScalingFactor",
    "fontName",
    "greeting",
    "favoriteApps",
    "idleDelay",
    "launchCount",
    "lastLogin",
    "highlightColor",
];

const DCONF_PATH: &str = "/org/example/desktop/interface/";

/// What the tests' documents have
const MEMBERS: &str = r#"
    property var s
    property var a
    property var b
    property int external: 0

    // A Settings object of its own
    function create(body = "", locale = "en_US", schema = "org.example.desktop.interface") {
        return Qt.createQmlObject(`import QtQml
            import Liri.Settei
            Settings {
                schema: "${schema}"
                locale: "${locale}"
                ${body}
            }`, root);
    }

    // What a newly started program would see
    function stored(name) {
        return create()[name];
    }

    // A document of its own, as applications write them
    function load(source) {
        return Qt.createQmlObject("import QtQml\nimport QtQuick\nimport Liri.Settei\n" + source, root);
    }
"#;

struct Context {
    modules: PathBuf,
}

impl Context {
    fn document(&self) -> Qml {
        // QtQuick provides the color type to JavaScript
        Qml::load(
            &[&self.modules],
            "import QtQuick\nimport Liri.Settei",
            MEMBERS,
        )
    }
}

fn use_dconf() -> bool {
    std::env::var("SETTEI_TEST_DCONF").is_ok_and(|value| value == "1")
}

/// Exactly these warnings were given, each containing its pattern, in order
#[track_caller]
fn expect_warnings(patterns: &[&str]) {
    let warnings = take_warnings();
    assert!(
        warnings.len() == patterns.len()
            && warnings
                .iter()
                .zip(patterns)
                .all(|(warning, pattern)| warning.contains(pattern)),
        "expected warnings {patterns:?}, got {warnings:#?}"
    );
}

#[track_caller]
fn expect_warning(pattern: &str) {
    expect_warnings(&[pattern]);
}

/// Runs the dconf tool; what it prints
#[track_caller]
fn dconf(arguments: &[&str]) -> String {
    let output = Command::new("dconf")
        .args(arguments)
        .output()
        .expect("dconf can be run");
    assert!(output.status.success(), "dconf {arguments:?} failed");
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn every_key_is_a_property(context: &Context) {
    let mut qml = context.document();
    qml.eval("s = create()");
    for key in KEYS {
        assert_eq!(qml.eval(&format!("s.{key} !== undefined")), "true", "{key}");
    }
    for (expression, expected) in [
        ("s.colorScheme", "0"),
        ("s.accentColor", "purple"), // override
        ("s.clockShowSeconds", "false"),
        ("s.cursorSize", "32"), // override
        ("s.textScalingFactor", "1"),
        (
            "s.favoriteApps.join()",
            "org.example.Files,org.example.Terminal",
        ),
        ("s.idleDelay", "300"),
        ("s.launchCount", "0"),
        ("s.lastLogin", "0"),
    ] {
        assert_eq!(qml.eval(expression), expected, "{expression}");
    }
}

/// The way applications use it: QML types, bindings and signals
fn usage_from_qml(context: &Context) {
    let mut qml = context.document();
    qml.eval(
        r#"a = load(`
            QtObject {
                id: app
                // Declared before the Settings object it reads
                property int bound: settings.cursorSize
                property var assigned: []
                property int notified: 0
                property string types
                property Settings settings: Settings {
                    id: settings
                    schema: "org.example.desktop.interface"
                    onValueChanged: (key, value) => app.assigned.push(key + "=" + value)
                }
                property Connections connections: Connections {
                    target: settings
                    function onCursorSizeChanged() { app.notified++ }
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
        `)"#,
    );
    assert_eq!(qml.eval("a.bound"), "32");

    qml.eval("a.edit()");
    assert_eq!(qml.eval("a.types"), "number,number,boolean,string");
    assert_eq!(qml.eval("a.bound"), "40");
    process_events(); // our own change notifications
    assert_eq!(qml.eval("a.notified"), "1");
    assert_eq!(qml.eval("a.assigned.includes('cursorSize=40')"), "true");
    assert_eq!(qml.eval("stored('favoriteApps').join()"), "a,b");
    assert_eq!(qml.eval("stored('launchCount')"), "2");
}

fn enums_are_numbers_with_named_values(context: &Context) {
    // As applications often have it: a singleton
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("App");
    std::fs::create_dir(&app).unwrap();
    std::fs::write(
        app.join("qmldir"),
        "module App\nsingleton Config 1.0 Config.qml\n",
    )
    .unwrap();
    std::fs::write(
        app.join("Config.qml"),
        "pragma Singleton\n\
         import Liri.Settei\n\
         Settings { schema: \"org.example.desktop.interface\" }\n",
    )
    .unwrap();

    let paths: [&Path; 2] = [&context.modules, dir.path()];
    let mut qml = Qml::load(
        &paths,
        "import App",
        r#"
            property bool dark: Config.colorScheme === Config.ColorScheme.PreferDark
        "#,
    );
    assert_eq!(qml.eval("dark"), "false");

    assert_eq!(
        qml.eval(
            "[Config.colorScheme, Config.ColorScheme.Default, Config.ColorScheme.PreferLight].join()"
        ),
        "0,0,2"
    );
    qml.eval("Config.colorScheme = Config.ColorScheme.PreferDark");
    assert_eq!(qml.eval("dark"), "true");
    let mut other = context.document();
    assert_eq!(other.eval("stored('colorScheme')"), "1");
    if use_dconf() {
        // The nick is what is stored
        let path = format!("{DCONF_PATH}color-scheme");
        assert_eq!(dconf(&["read", &path]), "'prefer-dark'");
    }
    expect_warnings(&[]);

    qml.eval("Config.colorScheme = 9");
    expect_warning("9 is not a value of ColorScheme");
    qml.eval("Config.colorScheme = 'default'");
    expect_warning("does not have type 'enum'");
    qml.eval("Config.ColorScheme = 1");
    expect_warning("ColorScheme is read-only");
    assert_eq!(other.eval("stored('colorScheme')"), "1");
}

fn colors_are_qt_colors(context: &Context) {
    let mut qml = context.document();
    qml.eval("s = create()");
    // A color value type, not a string
    assert_eq!(qml.eval("typeof s.highlightColor"), "object");
    assert_eq!(qml.eval("s.highlightColor"), "#336688");

    qml.eval("s.highlightColor = Qt.rgba(1, 0, 0, 128 / 255)");
    assert_eq!(qml.eval("stored('highlightColor')"), "#80ff0000");

    qml.eval("s.highlightColor = 'red'"); // as a color property would
    assert_eq!(qml.eval("typeof s.highlightColor"), "object");
    assert_eq!(qml.eval("stored('highlightColor')"), "#ff0000");

    qml.eval("s.highlightColor = 'reddish'");
    expect_warning("does not have type 'color'");
    assert_eq!(qml.eval("s.highlightColor"), "#ff0000");

    if use_dconf() {
        let path = format!("{DCONF_PATH}highlight-color");
        assert_eq!(dconf(&["read", &path]), "'#ff0000'");
    }
}

fn properties_cannot_be_declared(context: &Context) {
    let mut qml = context.document();
    let error = qml.try_eval("load('Settings { property int mine }')");
    assert!(
        error
            .to_lowercase()
            .contains("cannot declare new properties"),
        "{error}"
    );
}

fn summary_and_description(context: &Context) {
    let mut qml = context.document();
    qml.eval("s = create('', 'it_IT')");
    assert_eq!(qml.eval("s.greeting"), "Benvenuto");
    assert_eq!(
        qml.eval("s.summary('cursor-size')"),
        "Dimensione del puntatore"
    );

    qml.eval("s.locale = 'fr_FR'");
    assert_eq!(qml.eval("s.greeting"), "Bienvenue");
    assert_eq!(
        qml.eval("s.description('cursorSize')"),
        "Taille du pointeur de la souris en pixels"
    );

    // Neither loading nor switching language stored anything
    assert_eq!(qml.eval("stored('greeting')"), "Welcome");
    expect_warnings(&[]);

    assert_eq!(qml.eval("s.summary('nope')"), "");
    expect_warning("has no key nope");
}

fn changes_are_stored_and_shared(context: &Context) {
    let mut qml = context.document();
    qml.eval("a = create(); b = create()");
    qml.eval("b.settingsChanged.connect(() => root.external++)");

    qml.eval("a.cursorSize = 40");
    qml.wait_for("b.cursorSize", "40");
    assert_eq!(qml.eval("external"), "1");

    qml.eval(r#"a.favoriteApps = ["x", 'y "z"']"#);
    qml.wait_for("b.favoriteApps.join()", r#"x,y "z""#);

    qml.eval("a.idleDelay = 60.0");
    qml.wait_for("b.idleDelay", "60");

    qml.eval("a.launchCount = 5000000000"); // beyond 32 bits
    qml.wait_for("b.launchCount", "5000000000");

    qml.eval("a.reset('cursorSize')");
    assert_eq!(qml.eval("a.cursorSize"), "32");
    qml.wait_for("b.cursorSize", "32");
}

fn invalid_values_are_rejected_and_reverted(context: &Context) {
    let mut qml = context.document();
    qml.eval("s = create()");

    for (assignment, warning, property, kept) in [
        ("cursorSize = 500", "above the maximum", "cursorSize", "32"),
        (
            "accentColor = 'pink'",
            "allowed choices",
            "accentColor",
            "purple",
        ),
        (
            "idleDelay = 'ninety'",
            "does not have type 'uint'",
            "idleDelay",
            "300",
        ),
        (
            "idleDelay = 1.5",
            "does not have type 'uint'",
            "idleDelay",
            "300",
        ),
        (
            "idleDelay = -1",
            "-1 is not a valid uint",
            "idleDelay",
            "300",
        ),
        (
            "clockShowSeconds = 1",
            "does not have type 'bool'",
            "clockShowSeconds",
            "false",
        ),
        (
            "favoriteApps = ['a', 1]",
            "does not have type 'stringlist'",
            "favoriteApps",
            "org.example.Files,org.example.Terminal",
        ),
    ] {
        qml.eval(&format!("s.{assignment}"));
        expect_warning(warning);
        assert_eq!(qml.eval(&format!("String(s.{property})")), kept);
    }
}

fn handler_adjusting_an_external_change_is_stored(context: &Context) {
    let mut qml = context.document();
    qml.eval("a = create()");
    qml.eval(
        "b = create('onValueChanged: {}\\n\
         onSettingsChanged: if (this.cursorSize > 50) this.cursorSize = 50')",
    );

    qml.eval("a.cursorSize = 60");
    qml.wait_for("b.cursorSize", "50");
    qml.wait_for("a.cursorSize", "50");
}

fn insistent_handler_does_not_recurse(context: &Context) {
    let mut qml = context.document();
    qml.eval(
        r#"a = load(`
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
        `)"#,
    );

    qml.eval("a.settings.cursorSize = 40"); // must return
    expect_warnings(&["above the maximum"; 9]);
    assert_eq!(qml.eval("a.attempts <= 10"), "true");
    assert_eq!(qml.eval("stored('cursorSize')"), "40");
}

fn mistakes_are_reported(context: &Context) {
    let mut qml = context.document();
    qml.eval("a = create('', 'en_US', 'org.nope')");
    expect_warning("unknown schema 'org.nope'");
    assert_eq!(qml.eval("a.cursorSize"), "undefined");

    qml.eval("s = create()");
    qml.eval("s.schema = 'org.nope'");
    expect_warning("schema can only be set once");
    assert_eq!(qml.eval("s.schema"), "org.example.desktop.interface");

    qml.eval("b = load('Settings {}')");
    expect_warning("no schema set");
}

fn objects_can_die_with_events_pending(context: &Context) {
    let mut writer = context.document();
    let mut listener = context.document();
    writer.eval("s = create()");
    listener.eval("s = create()");

    writer.eval("s.cursorSize = 48"); // queued for listener
    drop(listener);
    process_events();
}

fn rounding_in_a_property_is_never_written_back(context: &Context) {
    if !use_dconf() {
        // Only another program can store such values: QML numbers are doubles
        eprintln!("  skipped: needs the dconf backend");
        return;
    }

    // 2^53 + 1 and the largest uint64 have no exact double
    let last_login = format!("{DCONF_PATH}last-login");
    let launch_count = format!("{DCONF_PATH}launch-count");
    let mut qml = context.document();
    qml.eval("s = create()");

    dconf(&["write", &last_login, "int64 9007199254740993"]);
    dconf(&["write", &launch_count, "uint64 18446744073709551615"]);
    qml.wait_for("s.lastLogin === 9007199254740992", "true");
    qml.wait_for("s.launchCount === 18446744073709551615", "true");
    // Switching language reloads every property
    qml.eval("s.locale = 'it_IT'");
    // Assigning what the property already holds stores nothing
    qml.eval("s.lastLogin = s.lastLogin");
    qml.eval("a = create()");
    run_for(Duration::from_millis(200));

    assert_eq!(dconf(&["read", &last_login]), "int64 9007199254740993");
    assert_eq!(
        dconf(&["read", &launch_count]),
        "uint64 18446744073709551615"
    );
}

fn changes_by_another_process(context: &Context) {
    if !use_dconf() {
        eprintln!("  skipped: needs the dconf backend");
        return;
    }

    let cursor_size = format!("{DCONF_PATH}cursor-size");
    let favorite_apps = format!("{DCONF_PATH}favorite-apps");
    let mut qml = context.document();
    qml.eval("s = create()");

    dconf(&["write", &cursor_size, "72"]);
    qml.wait_for("s.cursorSize", "72");

    dconf(&["write", &favorite_apps, "['from', 'outside']"]);
    qml.wait_for("s.favoriteApps.join()", "from,outside");

    dconf(&["reset", &cursor_size]);
    qml.wait_for("s.cursorSize", "32");

    qml.eval("s.cursorSize = 64");
    assert_eq!(dconf(&["read", &cursor_size]), "64");

    // Create and destroy listeners while notifications keep arriving
    let mut writer = Command::new("sh")
        .arg("-c")
        .arg(format!(
            "for i in $(seq 16 60); do dconf write {cursor_size} $i; done"
        ))
        .spawn()
        .expect("sh can be run");
    let deadline = Instant::now() + Duration::from_secs(30);
    let status = loop {
        if let Some(status) = writer.try_wait().expect("the writer can be waited for") {
            break status;
        }
        assert!(Instant::now() < deadline, "the writer did not finish");
        let mut short_lived = context.document();
        short_lived.eval("s = create()");
        process_events();
    };
    assert!(status.success());
    qml.wait_for("s.cursorSize", "60");
}

/// Removes every user value, so that tests do not see each other's
fn reset_all(context: &Context) {
    let mut qml = context.document();
    qml.eval("s = create()");
    for key in KEYS {
        qml.eval(&format!("s.reset('{key}')"));
    }
    process_events();
}

macro_rules! tests {
    ($($name:ident),* $(,)?) => {
        [$((stringify!($name), $name as fn(&Context))),*]
    };
}

fn main() {
    let Some(modules) = module_dir() else {
        return;
    };
    let context = Context { modules };
    if use_dconf() {
        // The private session's directories, empty
        let config = std::env::var("XDG_CONFIG_HOME").expect("XDG_CONFIG_HOME is set");
        let _ = std::fs::remove_dir_all(&config);
        std::fs::create_dir_all(&config).unwrap();
        let runtime = std::env::var("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR is set");
        std::fs::create_dir_all(runtime).unwrap();
    }
    let _app = application();

    let filters: Vec<String> = std::env::args()
        .skip(1)
        .filter(|argument| !argument.starts_with('-'))
        .collect();
    for (name, test) in tests![
        every_key_is_a_property,
        usage_from_qml,
        enums_are_numbers_with_named_values,
        colors_are_qt_colors,
        properties_cannot_be_declared,
        summary_and_description,
        changes_are_stored_and_shared,
        invalid_values_are_rejected_and_reverted,
        handler_adjusting_an_external_change_is_stored,
        insistent_handler_does_not_recurse,
        mistakes_are_reported,
        objects_can_die_with_events_pending,
        rounding_in_a_property_is_never_written_back,
        changes_by_another_process,
    ] {
        if !filters.is_empty() && !filters.iter().any(|filter| name.contains(filter.as_str())) {
            continue;
        }
        eprintln!("test {name}");
        reset_all(&context);
        expect_warnings(&[]);
        test(&context);
        expect_warnings(&[]);
    }
    eprintln!("all tests passed");
}
