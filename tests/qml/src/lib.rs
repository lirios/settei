// SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
// SPDX-License-Identifier: GPL-3.0-or-later

//! A QML engine driven from Rust, to test what QML sees of Liri.Settei.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use cxx::UniquePtr;
use cxx_qt_lib::{
    QByteArray, QGuiApplication, QList, QQmlApplicationEngine, QString, QUrl, QVariant,
};

#[cxx_qt::bridge]
mod ffi {
    unsafe extern "C++" {
        include!(<QtCore/QObject>);
        /// The root object of a document: a QObject, under a name of its own
        /// to add methods to it
        #[cxx_name = "QObject"]
        type RootObject;
        include!("cxx-qt-lib/qvariant.h");
        type QVariant = cxx_qt_lib::QVariant;
        include!("cxx-qt-lib/qstringlist.h");
        type QStringList = cxx_qt_lib::QStringList;

        /// # Safety
        ///
        /// `name` is a C string
        unsafe fn property(self: &RootObject, name: *const c_char) -> QVariant;

        /// # Safety
        ///
        /// `name` is a C string
        #[rust_name = "set_property"]
        unsafe fn setProperty(
            self: Pin<&mut RootObject>,
            name: *const c_char,
            value: &QVariant,
        ) -> bool;
    }

    #[namespace = "settei_test"]
    unsafe extern "C++" {
        include!("settei-qml-tests/cpp/harness.h");

        #[rust_name = "capture_warnings"]
        fn captureWarnings();

        #[rust_name = "take_warnings"]
        fn takeWarnings() -> QStringList;

        #[rust_name = "process_events"]
        fn processEvents();
    }
}

/// How long the tests wait for something to happen
const TIMEOUT: Duration = Duration::from_secs(10);

/// The root object of the documents. It evaluates the scripts of the test in its
/// own scope, and is followed by what the test declares.
const ROOT: &str = r#"
    id: root

    property string script
    property string result
    onScriptChanged: if (script) result = run(script)

    function run(script) {
        try {
            return String(eval(script));
        } catch (error) {
            return `exception: ${error}`;
        }
    }
"#;

/// Where the module was built. None, after saying why, when it was not.
pub fn module_dir() -> Option<PathBuf> {
    let dir = std::env::var_os("SETTEI_QML_DIR").map(PathBuf::from);
    if dir.is_none() {
        eprintln!("Skipped: it needs the built QML module, run it with cargo xtask test");
    }
    dir
}

/// The application, of which there is one for the whole test. It also starts
/// collecting warnings.
pub fn application() -> UniquePtr<QGuiApplication> {
    let app = QGuiApplication::new();
    ffi::capture_warnings();
    app
}

/// The warnings since the last call
pub fn take_warnings() -> Vec<String> {
    let warnings = ffi::take_warnings();
    QList::from(&warnings)
        .iter()
        .map(QString::to_string)
        .collect()
}

/// Delivers the events that are due
pub fn process_events() {
    ffi::process_events();
}

/// Runs the event loop for a while, to see that nothing happens
pub fn run_for(duration: Duration) {
    let end = Instant::now() + duration;
    while Instant::now() < end {
        process_events();
        thread::sleep(Duration::from_millis(5));
    }
}

/// A QML document that the test asks questions, with an engine and so
/// singletons of its own
pub struct Qml {
    root: *mut ffi::RootObject,
    // Owns the root
    _engine: UniquePtr<QQmlApplicationEngine>,
}

impl Qml {
    /// Loads a `QtObject` with `members`, after the `imports` statements, with
    /// modules found in `import_paths`.
    ///
    /// # Panics
    ///
    /// If the document cannot be loaded, which Qt explains on standard error.
    pub fn load(import_paths: &[&Path], imports: &str, members: &str) -> Qml {
        let source = format!("import QtQml\n{imports}\n\nQtObject {{{ROOT}{members}}}\n");
        let mut engine = engine(import_paths);

        let root = Arc::new(AtomicPtr::<ffi::RootObject>::default());
        let created = Arc::clone(&root);
        let _connection = engine
            .pin_mut()
            .on_object_created(move |_, object, _| created.store(object.cast(), Ordering::SeqCst));
        engine
            .pin_mut()
            .load_data(&QByteArray::from(source.as_str()), &QUrl::default());

        let root = root.load(Ordering::SeqCst);
        assert!(!root.is_null(), "the QML document cannot be loaded");
        Qml {
            root,
            _engine: engine,
        }
    }

    /// The value of a script, as a string.
    ///
    /// # Panics
    ///
    /// If the script throws.
    #[track_caller]
    pub fn eval(&mut self, script: &str) -> String {
        let result = self.try_eval(script);
        assert!(!result.starts_with("exception: "), "`{script}`: {result}");
        result
    }

    /// The value of a script, or `exception: ` and what it threw
    pub fn try_eval(&mut self, script: &str) -> String {
        // The same script is run again only if the property changes in between
        self.set_script("");
        self.set_script(script);
        // Safety: the root lives as long as the engine, and the name is a C string
        let result = unsafe { (*self.root).property(c"result".as_ptr()) };
        result
            .value::<QString>()
            .expect("the root object has a result")
            .to_string()
    }

    fn set_script(&mut self, script: &str) {
        let value = QVariant::from(&QString::from(script));
        // Safety: the root lives as long as the engine, is not moved, and the
        // name is a C string
        let set = unsafe {
            std::pin::Pin::new_unchecked(&mut *self.root).set_property(c"script".as_ptr(), &value)
        };
        assert!(set, "the root object has a script");
    }

    /// Runs the event loop until a script has the `expected` value.
    ///
    /// # Panics
    ///
    /// If it does not happen in time.
    #[track_caller]
    pub fn wait_for(&mut self, script: &str, expected: &str) {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            process_events();
            let last = self.try_eval(script);
            if last == expected {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "`{script}` is {last:?}, not {expected:?}"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }
}

/// An engine that finds modules in `import_paths`
pub fn engine(import_paths: &[&Path]) -> UniquePtr<QQmlApplicationEngine> {
    let mut engine = QQmlApplicationEngine::new();
    for path in import_paths {
        engine
            .pin_mut()
            .add_import_path(&QString::from(&*path.to_string_lossy()));
    }
    engine
}
