// SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
// SPDX-License-Identifier: GPL-3.0-or-later

//! The dconf backend against a real dconf-service on a private session bus,
//! cross-checked with the `dconf` command line tool.
//!
//! Skipped (with a message) when dbus-daemon, dconf or dconf's D-Bus service
//! file are not installed. Nothing touches the user's settings.
#![cfg(target_os = "linux")]

use std::io::{BufRead, BufReader};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use settei::backends::SettingsBackend;
use settei::backends::dconf::DconfBackend;
use settei::engine::{SettingsEngine, embedded_schemas};
use settei::value::Value;

struct Bus {
    daemon: Child,
    address: String,
    home: tempfile::TempDir,
}

impl Bus {
    // These must differ: dconf keeps a flag file at $XDG_RUNTIME_DIR/dconf/user
    // and unlinks it after every write.
    fn config(&self) -> PathBuf {
        self.home.path().join("config")
    }

    fn runtime(&self) -> PathBuf {
        self.home.path().join("runtime")
    }

    fn start() -> Option<Self> {
        let installed = Path::new("/usr/share/dbus-1/services/ca.desrt.dconf.service").exists()
            && Command::new("dconf").arg("help").output().is_ok();
        if !installed {
            return None;
        }
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir(home.path().join("config")).unwrap();
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(home.path().join("runtime"))
            .unwrap();
        // The activated dconf-service inherits the daemon's environment.
        let mut daemon = Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address=1"])
            .env("XDG_CONFIG_HOME", home.path().join("config"))
            .env("XDG_RUNTIME_DIR", home.path().join("runtime"))
            .env_remove("DCONF_PROFILE")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut address = String::new();
        BufReader::new(daemon.stdout.take()?)
            .read_line(&mut address)
            .ok()?;
        Some(Self {
            daemon,
            address: address.trim().to_owned(),
            home,
        })
    }

    fn dconf(&self, args: &[&str]) -> String {
        let output = Command::new("dconf")
            .args(args)
            .env("DBUS_SESSION_BUS_ADDRESS", &self.address)
            .env("XDG_CONFIG_HOME", self.config())
            .env("XDG_RUNTIME_DIR", self.runtime())
            .env_remove("DCONF_PROFILE")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "dconf {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    fn engine(&self) -> SettingsEngine {
        let backend =
            DconfBackend::with_bus(Some(self.address.clone()), self.config().join("dconf/user"));
        SettingsEngine::with_backend(
            &embedded_schemas(),
            "org.example.desktop.interface",
            None,
            Arc::new(backend) as Arc<dyn SettingsBackend>,
        )
        .unwrap()
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

#[test]
fn reads_writes_resets_and_notifies() {
    let Some(bus) = Bus::start() else {
        eprintln!("SKIPPED: dbus-daemon or dconf is not installed");
        return;
    };
    let engine = bus.engine();
    let path = |key: &str| format!("/org/example/desktop/interface/{key}");

    let (sender, changes) = mpsc::channel();
    let _watch = engine
        .watch(Arc::new(move |key: &str| {
            let _ = sender.send(key.to_owned());
        }))
        .unwrap();
    let next_change = || changes.recv_timeout(Duration::from_secs(10));

    assert_eq!(engine.user_value("cursor-size").unwrap(), None);

    // Our writes are readable at once, by us and by dconf itself.
    for (key, value, printed) in [
        ("cursor-size", Value::Int32(48), "48"),
        ("clock-show-seconds", Value::Bool(true), "true"),
        ("text-scaling-factor", Value::Double(1.25), "1.25"),
        ("idle-delay", Value::Uint32(60), "uint32 60"),
        (
            "launch-count",
            Value::Uint64(u64::MAX),
            "uint64 18446744073709551615",
        ),
        ("last-login", Value::Int64(-5), "int64 -5"),
        ("font-name", Value::String("Inter 10".into()), "'Inter 10'"),
        (
            "favorite-apps",
            Value::StringArray(vec!["a".into(), "b".into()]),
            "['a', 'b']",
        ),
        ("favorite-apps", Value::StringArray(vec![]), "@as []"),
    ] {
        engine.set(key, &value).unwrap();
        assert_eq!(engine.user_value(key).unwrap(), Some(value), "{key}");
        assert_eq!(bus.dconf(&["read", &path(key)]), printed, "{key}");
        assert_eq!(next_change().as_deref(), Ok(key));
    }

    // A write by another program is announced and read.
    bus.dconf(&["write", &path("color-scheme"), "'prefer-dark'"]);
    assert_eq!(next_change().as_deref(), Ok("color-scheme"));
    assert_eq!(
        engine.get("color-scheme").unwrap(),
        Value::String("prefer-dark".into())
    );

    engine.reset("cursor-size").unwrap();
    assert_eq!(next_change().as_deref(), Ok("cursor-size"));
    assert_eq!(engine.get("cursor-size").unwrap(), Value::Int32(32));
    assert_eq!(bus.dconf(&["read", &path("cursor-size")]), "");

    // Resetting a whole directory reports every key below it.
    bus.dconf(&["reset", "-f", "/org/example/"]);
    let mut keys: Vec<String> =
        std::iter::from_fn(|| changes.recv_timeout(Duration::from_millis(500)).ok()).collect();
    keys.sort();
    let mut all: Vec<String> = engine.schema().keys.keys().cloned().collect();
    all.sort();
    assert_eq!(keys, all);
}
