# Settei

Schema-based settings for Qt 6 applications, written in Rust, with a QML module
(`Liri.Settei 1.0`) in which every key of a schema is a QML property.

Settei started as a replacement for GLib's `GSettings` and borrows the shape of
its schema language and its use of dconf, but it is an independent project. It
is **not compatible with GLib**: it has its own API, types and value syntax,
environment variables, compiled schema format and schema search path.

## Dependencies

- Rust 1.92 or newer
- Linux: dconf (`dconf-service`) to store settings

For the QML module (the `qml` feature, on by default):

- Qt 6.5 or newer
- CMake 3.25 or newer
- [cmake-shared](https://github.com/lirios/cmake-shared), included as a git submodule

## Installation

```sh
git submodule update --init
cmake -S . -B build -G Ninja -DCMAKE_INSTALL_PREFIX=/path/to/prefix
cmake --build build
cmake --install build # use sudo if necessary
```

Replace `/path/to/prefix` with your installation prefix. Set `QMAKE` if cargo
should use a Qt other than the `qmake6` on `PATH`.

A Rust program that only reads and writes settings does not need Qt. Use cargo
and turn the `qml` feature off:

```toml
settei = { git = "https://github.com/lirios/settei.git", default-features = false }
```

To install the schema compiler: `cargo install --path .`

## Documentation

See the [docs](docs/README.md) folder for building and testing, the QML module,
the schema language, storage and more.

## Licensing

Settei is licensed under [GPL-3.0-or-later](LICENSES/GPL-3.0-or-later.txt).
Build files, `README.md`, the documentation and other trivial files are dedicated
to the public domain under [CC0-1.0](LICENSES/CC0-1.0.txt). SPDX headers and
[REUSE.toml](REUSE.toml) record per-file licensing and attribution.

Run `reuse lint` to check licensing metadata locally. The REUSE workflow runs
the same check on every push and pull request.
