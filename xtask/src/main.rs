// SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
// SPDX-License-Identifier: GPL-3.0-or-later

//! Assembles the Liri.Settei QML module around the plugin that cargo builds,
//! then tests or installs it.
//!
//! Environment:
//! - `QMAKE`: the Qt 6 qmake to use (default: `qmake6`, then `qmake`).
//! - `PREFIX`, `DESTDIR`: as `install --prefix` and `--destdir`.
//! - `CARGO_TARGET_DIR`: where to build (default: `target`).

use std::env;
use std::ffi::OsStr;
use std::fs;
use std::path::{self, Component, Path, PathBuf};
use std::process::{Command, ExitCode};

use clap::{Args, Parser, Subcommand};

/// The library of src/plugin, named as Qt names the plugin of Liri.Settei
const PLUGIN: &str = "Liri_Settei";
const MODULE_PATH: &str = "Liri/Settei";
const COMPILER: &str = "settei-compile-schemas";

#[derive(Parser)]
#[command(name = "cargo xtask", about = "Build, test and install Liri.Settei")]
struct Cli {
    #[command(subcommand)]
    task: Task,
}

#[derive(Subcommand)]
enum Task {
    /// Build the QML module and the schema compiler
    Build(Profile),
    /// Run the tests of the QML module
    Test(Profile),
    /// Open the example application
    RunExample(Profile),
    /// Build and install the QML module and the schema compiler
    Install(Install),
}

#[derive(Args, Clone, Copy)]
struct Profile {
    /// Build without optimizations
    #[arg(long)]
    debug: bool,
}

#[derive(Args)]
struct Install {
    #[command(flatten)]
    profile: Profile,

    /// Installation prefix, like CMAKE_INSTALL_PREFIX
    #[arg(long, env = "PREFIX", default_value = "/usr/local")]
    prefix: PathBuf,

    /// Programs; relative to the prefix unless absolute
    #[arg(long, default_value = "bin")]
    bindir: PathBuf,

    /// Libraries; relative to the prefix unless absolute [default: lib or lib64,
    /// as the distribution expects]
    #[arg(long)]
    libdir: Option<PathBuf>,

    /// QML modules; relative to the prefix unless absolute [default:
    /// <libdir>/qt6/qml]
    #[arg(long)]
    qmldir: Option<PathBuf>,

    /// Directory to install under, for packaging
    #[arg(long, env = "DESTDIR")]
    destdir: Option<PathBuf>,

    /// Install what `cargo xtask build` has built, with the same --debug
    #[arg(long)]
    no_build: bool,
}

fn main() -> ExitCode {
    match run(Cli::parse().task) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(task: Task) -> Result<(), String> {
    let workspace = Workspace::new()?;
    match task {
        Task::Build(profile) => workspace.build(profile),
        Task::Test(profile) => workspace.test(profile),
        Task::RunExample(profile) => workspace.run_example(profile),
        Task::Install(options) => workspace.install(&options),
    }
}

struct Workspace {
    root: PathBuf,
    target: PathBuf,
}

impl Workspace {
    fn new() -> Result<Self, String> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .ok_or("xtask is not inside the workspace")?
            .to_path_buf();
        let target = match env::var_os("CARGO_TARGET_DIR") {
            Some(dir) => absolute(Path::new(&dir))?,
            None => root.join("target"),
        };
        Ok(Self { root, target })
    }

    /// Where cargo puts what it builds
    fn output_dir(&self, profile: Profile) -> PathBuf {
        self.target
            .join(if profile.debug { "debug" } else { "release" })
    }

    /// The QML import path of the built module
    fn import_dir(&self, profile: Profile) -> PathBuf {
        self.output_dir(profile).join("qml")
    }

    fn compiler(&self, profile: Profile) -> PathBuf {
        self.output_dir(profile)
            .join(format!("{COMPILER}{}", env::consts::EXE_SUFFIX))
    }

    fn cargo(&self, subcommand: &str, profile: Profile) -> Command {
        let mut command = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
        command
            .current_dir(&self.root)
            // Both cargo and cxx-qt must agree on where things go
            .env("CARGO_TARGET_DIR", &self.target)
            .env_remove("CXX_QT_EXPORT_DIR")
            .arg(subcommand);
        if !profile.debug {
            command.arg("--release");
        }
        command
    }

    fn build(&self, profile: Profile) -> Result<(), String> {
        check(
            self.cargo("build", profile)
                .args(["--package", "settei", "--package", "settei-qml"])
                .args(["--lib", "--bin", COMPILER]),
        )?;
        self.assemble(profile)
    }

    /// Puts the plugin next to the qmldir and the qmltypes that cxx-qt wrote
    fn assemble(&self, profile: Profile) -> Result<(), String> {
        let library = format!(
            "{}{PLUGIN}{}",
            env::consts::DLL_PREFIX,
            env::consts::DLL_SUFFIX
        );
        let exported = self.target.join("cxxqt/qml_modules").join(MODULE_PATH);
        let module = self.import_dir(profile).join(MODULE_PATH);

        create_dir(&module)?;
        copy(
            &self.output_dir(profile).join(&library),
            &module.join(&library),
        )?;
        copy(&exported.join("qmldir"), &module.join("qmldir"))?;

        // Settings derives from QQmlPropertyMap through a C++ template, under
        // a name that qmllint and qmlls do not know
        let qmltypes = exported.join("plugin.qmltypes");
        let text = fs::read_to_string(&qmltypes)
            .map_err(|e| format!("cannot read {}: {e}", qmltypes.display()))?
            .replace(
                "prototype: \"SettingsBase\"",
                "prototype: \"QQmlPropertyMap\"",
            );
        let fixed = module.join("plugin.qmltypes");
        fs::write(&fixed, text).map_err(|e| format!("cannot write {}: {e}", fixed.display()))?;
        Ok(())
    }

    fn test(&self, profile: Profile) -> Result<(), String> {
        self.build(profile)?;

        let scratch = self.output_dir(profile).join("qml-tests");
        let runtime = scratch.join("dconf-runtime");
        // dbus-daemon wants the runtime directory to exist when it starts
        create_dir(&runtime)?;
        set_mode(&runtime, 0o700)?;

        let dbus_run_session = find_program("dbus-run-session")
            .filter(|_| cfg!(target_os = "linux") && find_program("dconf").is_some());

        let mut failed = Vec::new();
        // The example must load without a single warning
        for test in ["settings", "example"] {
            let mut command = self.cargo("test", profile);
            self.qml_test(&mut command, profile, &scratch, test);
            command.env("SETTEI_BACKEND", "memory");
            if check(&mut command).is_err() {
                failed.push(test.to_owned());
            }
        }

        // The same tests against dconf on a private bus, plus changes made by
        // another process, which arrive on a Rust thread
        match dbus_run_session {
            Some(dbus_run_session) => {
                let cargo = self.cargo("test", profile);
                let mut command = Command::new(dbus_run_session);
                command
                    .current_dir(&self.root)
                    .arg("--")
                    .arg(cargo.get_program())
                    .args(cargo.get_args());
                for (name, value) in cargo.get_envs() {
                    match value {
                        Some(value) => command.env(name, value),
                        None => command.env_remove(name),
                    };
                }
                self.qml_test(&mut command, profile, &scratch, "settings");
                command
                    .env_remove("SETTEI_BACKEND")
                    .env("SETTEI_TEST_DCONF", "1")
                    .env("XDG_CONFIG_HOME", scratch.join("dconf-config"))
                    .env("XDG_RUNTIME_DIR", &runtime);
                if check(&mut command).is_err() {
                    failed.push("settings (dconf)".to_owned());
                }
            }
            None => eprintln!("skipping the dconf tests: dbus-run-session or dconf is missing"),
        }

        if failed.is_empty() {
            Ok(())
        } else {
            Err(format!("tests failed: {}", failed.join(", ")))
        }
    }

    /// The arguments and environment of one of the tests in tests/qml
    fn qml_test(&self, command: &mut Command, profile: Profile, scratch: &Path, test: &str) {
        command
            .args(["--package", "settei-qml-tests", "--test", test])
            .env("SETTEI_QML_DIR", self.import_dir(profile))
            // Only the schemas embedded in the library, never the machine's
            .env("SETTEI_SCHEMA_DIR", "")
            .env("XDG_DATA_HOME", scratch.join("no-data"))
            .env("XDG_DATA_DIRS", scratch.join("no-data"))
            .env("LC_ALL", "C.UTF-8")
            // Show warnings in the test log even without a terminal
            .env("QT_FORCE_STDERR_LOGGING", "1")
            .env("QT_QPA_PLATFORM", "offscreen");
    }

    fn run_example(&self, profile: Profile) -> Result<(), String> {
        let runtime = find_program("qml6")
            .or_else(|| find_program("qml"))
            .or_else(|| {
                let qml = qt_bin_dir()?.join(format!("qml{}", env::consts::EXE_SUFFIX));
                qml.is_file().then_some(qml)
            })
            .ok_or("the qml tool of Qt was not found")?;
        self.build(profile)?;
        check(
            Command::new(runtime)
                .arg("-I")
                .arg(self.import_dir(profile))
                .arg(self.root.join("examples/qmlapp/qml/Main.qml")),
        )
    }

    fn install(&self, options: &Install) -> Result<(), String> {
        let profile = options.profile;
        if !options.no_build {
            self.build(profile)?;
        }

        let prefix = absolute(&options.prefix)?;
        let libdir = options
            .libdir
            .clone()
            .unwrap_or_else(|| default_libdir(&prefix));
        let qmldir = options
            .qmldir
            .clone()
            .unwrap_or_else(|| libdir.join("qt6/qml"));
        let destination = |dir: &Path| -> Result<PathBuf, String> {
            let dir = prefix.join(dir);
            match &options.destdir {
                Some(destdir) => Ok(absolute(destdir)?.join(
                    dir.components()
                        .filter(|c| matches!(c, Component::Normal(_)))
                        .collect::<PathBuf>(),
                )),
                None => Ok(dir),
            }
        };

        install_file(
            &self.compiler(profile),
            &destination(&options.bindir)?,
            0o755,
        )?;

        let module = self.import_dir(profile).join(MODULE_PATH);
        let installed = destination(&qmldir.join(MODULE_PATH))?;
        let library = format!(
            "{}{PLUGIN}{}",
            env::consts::DLL_PREFIX,
            env::consts::DLL_SUFFIX
        );
        install_file(&module.join(library), &installed, 0o755)?;
        install_file(&module.join("qmldir"), &installed, 0o644)?;
        install_file(&module.join("plugin.qmltypes"), &installed, 0o644)
    }
}

/// The library directory that CMake's GNUInstallDirs would choose, which is
/// what the other Liri projects install to
fn default_libdir(prefix: &Path) -> PathBuf {
    let exists = |path: &str| Path::new(path).exists();
    if !cfg!(target_os = "linux") || exists("/etc/alpine-release") || exists("/etc/arch-release") {
        return "lib".into();
    }
    // Debian has a directory per architecture, but only under /usr
    if exists("/etc/debian_version") {
        let triplet = match env::consts::ARCH {
            "x86" => "i386-linux-gnu".to_owned(),
            "arm" => "arm-linux-gnueabihf".to_owned(),
            arch => format!("{arch}-linux-gnu"),
        };
        return if prefix == Path::new("/usr") {
            Path::new("lib").join(triplet)
        } else {
            "lib".into()
        };
    }
    if cfg!(target_pointer_width = "64") {
        "lib64".into()
    } else {
        "lib".into()
    }
}

fn absolute(path: &Path) -> Result<PathBuf, String> {
    path::absolute(path).map_err(|e| format!("invalid path {}: {e}", path.display()))
}

fn check(command: &mut Command) -> Result<(), String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let status = command
        .status()
        .map_err(|e| format!("cannot run {program}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{program} failed: {status}"))
    }
}

fn find_program(name: &str) -> Option<PathBuf> {
    let file = format!("{name}{}", env::consts::EXE_SUFFIX);
    env::split_paths(&env::var_os("PATH")?)
        .map(|dir| dir.join(&file))
        .find(|path| path.is_file())
}

/// Where the Qt tools are that are not on `PATH`
fn qt_bin_dir() -> Option<PathBuf> {
    let query = |qmake: &OsStr| {
        let output = Command::new(qmake)
            .args(["-query", "QT_INSTALL_BINS"])
            .output()
            .ok()
            .filter(|output| output.status.success())?;
        Some(PathBuf::from(String::from_utf8(output.stdout).ok()?.trim()))
    };
    match env::var_os("QMAKE") {
        Some(qmake) => query(&qmake),
        None => ["qmake6", "qmake"]
            .iter()
            .find_map(|qmake| query(OsStr::new(qmake))),
    }
}

fn create_dir(dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))
}

/// Replaces `to` rather than writing into it, as it may be a library that
/// running programs have loaded
fn copy(from: &Path, to: &Path) -> Result<(), String> {
    let mut partial = to.as_os_str().to_owned();
    partial.push(".partial");
    fs::copy(from, &partial)
        .and_then(|_| fs::rename(&partial, to))
        .map_err(|e| format!("cannot copy {} to {}: {e}", from.display(), to.display()))
}

fn install_file(file: &Path, dir: &Path, mode: u32) -> Result<(), String> {
    let name = file.file_name().ok_or("not a file")?;
    let destination = dir.join(name);
    println!("Installing: {}", destination.display());
    create_dir(dir)?;
    copy(file, &destination)?;
    set_mode(&destination, mode)
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;

    fs::set_permissions(path, fs::Permissions::from_mode(mode))
        .map_err(|e| format!("cannot set the permissions of {}: {e}", path.display()))
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) -> Result<(), String> {
    Ok(())
}
