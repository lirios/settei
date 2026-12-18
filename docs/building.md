# Building and testing

How to build Settei and run its tests.

See the [README](../README.md) for the requirements.

```sh
cargo build                 # library, settei-compile-schemas and the QML module's code
cargo test                  # unit and integration tests

cargo xtask build           # the QML module, under target/release/qml
cargo xtask test            # its tests
cargo xtask run-example
```

`cargo xtask` builds with optimizations unless given `--debug`. Set `QMAKE` if
cargo should use a Qt other than the `qmake6` on `PATH`.

The QML module is written in Rust with
[cxx-qt](https://github.com/KDAB/cxx-qt), in `src/imports`. The `settei-qml`
crate in `src/plugin` is a `cdylib` that Qt loads as a plugin, and `xtask` puts
the `qmldir` and the `qmltypes` next to it. The module's tests are in Rust too
(`tests/qml`) and run against the module built that way.

The module is the `qml` feature, which is on by default. A Rust program that only
reads and writes settings can turn it off, and then needs no Qt to build and does
not link against it:

```toml
settei = { git = "https://github.com/lirios/settei.git", default-features = false }
```

Every build fails if a schema or override in `examples/qmlapp/schemas` is invalid, or if a
`Settings` block under `examples/qmlapp/qml` names an unknown schema or declares
properties.

The dconf tests start a private session bus and never touch your settings. They
are skipped when dbus-daemon or dconf is missing.

## Installing

```sh
cargo xtask install --prefix /usr   # or PREFIX=/usr cargo xtask install
```

`--prefix`, or `PREFIX`, is the equivalent of `CMAKE_INSTALL_PREFIX` and has the
same default, `/usr/local`.

| File                      | Destination                    |
|---------------------------|--------------------------------|
| `settei-compile-schemas`  | `<prefix>/<bindir>`            |
| plugin, `qmldir`, `qmltypes` | `<prefix>/<qmldir>/Liri/Settei` |

`--bindir` defaults to `bin`. `--libdir` defaults to what CMake would choose
(`lib64`, `lib` or Debian's `lib/<triplet>` under `/usr`), and `--qmldir` to
`<libdir>/qt6/qml`, as in the other Liri projects. `--destdir`, or `DESTDIR`,
stages the files for packaging. To install as another user, run
`cargo xtask build` first and pass `--no-build`.

## Inside the Liri superbuild

The top-level `CMakeLists.txt` runs `cargo xtask install` for this project and
installs the result with the rest, so it gets the superbuild's prefix, library
and QML directories. To leave it out, list the wanted subprojects in
`LIRI_BUILD_SUBPROJECTS`; `fluo` brings it in as a dependency.
