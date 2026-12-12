# Building and testing

How to build Settei and run its tests.

See the [README](../README.md) for the requirements.

```sh
cargo build                 # library, settei-compile-schemas and the QML module's code
cargo test                  # unit and integration tests

git submodule update --init # CMake modules in cmake-shared
cmake -S . -B build -G Ninja
cmake --build build         # the QML module, under build/qml
ctest --test-dir build --output-on-failure
cmake --build build --target run-example
```

Set `QMAKE` if cargo should use a Qt other than the `qmake6` on `PATH`.

The QML module is written in Rust with
[cxx-qt](https://github.com/KDAB/cxx-qt), in `src/imports`, and CMake links it
into a Qt plugin. Its tests are in Rust too (`tests/qml`): `ctest` runs them with
cargo against the built plugin.

The module is the `qml` feature, which is on by default. A Rust program that only
reads and writes settings can turn it off, and then needs no Qt to build and does
not link against it:

```toml
settei = { git = "https://github.com/lirios/settei.git", default-features = false }
```

Both builds fail if a schema or override in `examples/qmlapp/schemas` is invalid, or if a
`Settings` block under `examples/qmlapp/qml` names an unknown schema or declares
properties.

The dconf tests start a private session bus and never touch your settings. They
are skipped when dbus-daemon or dconf is missing.

## Inside the Liri superbuild

The top-level `CMakeLists.txt` adds every subdirectory that has one, so this
module is built with the rest. To leave it out, list the wanted subprojects in
`LIRI_BUILD_SUBPROJECTS`.
