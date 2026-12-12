# Settei

Schema-based settings for Qt 6 applications, written in Rust, with a QML module
(`Liri.Settei 1.0`) in which every key of a schema is a QML property.

Settei started as a replacement for GLib's `GSettings` and borrows the shape of
its schema language and its use of dconf, but it is an independent project. It
is **not compatible with GLib**: it has its own API, types and value syntax,
environment variables, compiled schema format and schema search path.

## Requirements

- Rust 1.92 or newer
- For the QML module (the `qml` feature): Qt 6.5 or newer and CMake 3.25 or newer
- Linux: dconf (`dconf-service`) to store settings

## Build and test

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

## QML

```qml
import Liri.Settei 1.0

Settings {
    id: settings
    schema: "org.example.desktop.interface"
    locale: "it_IT"                  // optional; defaults to the system's
}

Text {
    font.pixelSize: settings.cursorSize       // key "cursor-size"
}
```

- Every key is a property, named in camelCase, holding the stored value or the
  schema default for the locale. Loading writes nothing.
- Assignments are validated and stored. A rejected one logs a warning and the
  property reverts.
- **No properties can be declared inside `Settings`**; Qt rejects them. Put
  derived values on another object. For the same reason there are no
  `onCursorSizeChanged:` handlers inside the element: use
  `Connections { target: settings; function onCursorSizeChanged() {} }`.
- `onValueChanged: (key, value) => {}` reports assignments, rejected ones
  included, with the property name. `onSettingsChanged` reports changes made by
  other programs or by `reset()`, which arrive on the GUI thread.
- `schema` can be set only once. Use a string literal: bindings evaluated before
  the schema is known do not find the properties.
- A key whose property name is already a member of `Settings` (such as `schema`,
  `locale` or `reset`) is skipped with a warning.
- `reset(key)` removes the user value. `summary(key)` and `description(key)`
  are plain functions: read `locale` in a binding that must follow it.

| Schema type                    | `QVariant` type             | JavaScript value |
|--------------------------------|-----------------------------|------------------|
| `bool`                         | `bool`                      | boolean          |
| `int`, `uint`                  | `int`, `uint`               | number           |
| `int64`, `uint64`              | `double` (see below)        | number           |
| `double`                       | `double`                    | number           |
| `string`                       | `QString`                   | string           |
| enums                          | `int`                       | number           |
| `stringlist`                   | `QStringList`               | array of strings |
| `color`                        | `QColor`                    | color            |

QML numbers are doubles, so `int64` and `uint64` values beyond 2^53 are rounded
when read. They are not written back unless QML assigns a different value.

The build-time check reads only what is written inside `Settings { }` blocks.
It does not check how the properties are used elsewhere.

## Compiling schemas

```sh
cargo install --path .
settei-compile-schemas [--targetdir DIR] [--strict] [--dry-run] [--qml-dir DIR] SCHEMA_DIR
```

Without `--strict`, an invalid file or override entry is skipped with a warning.

Schemas may share a `path`, which GLib allows too: a renamed schema keeps its
users' values. They then share every stored value of the same key name, so
Settei, unlike GLib, warns about it, or fails with `--strict`.

At run time `settei-schemas.compiled` is looked for in `SETTEI_SCHEMA_DIR`, then
in `settei/schemas` under the user and system data directories, with the
schemas built into the library as the fallback. The compiler refuses to
overwrite a file that was not written by Settei.

## Schema support

Types `bool`, `int`, `uint`, `int64`, `uint64`, `double`, `string`,
`stringlist` and `color`, `<enum>`, `<range>`, `<choices>`, `xml:lang` on
`<summary>`, `<description>` and `<default>` (exact locale, then language, then
untagged), and `.settei.override` files applied in name order. An override
replaces the default for every locale.

Not supported: other types, `<flags>`, relocatable schemas, `extends`,
`list-of`, `<child>`, `<aliases>`, desktop-specific overrides and gettext
translation (`gettext-domain` and `l10n` are ignored).

### Values in schemas

A `<default>` is plain text, without quotes or type annotations. A
`stringlist` has one `<item>` per string:

```xml
<key name="font-name" type="string">
  <default>Sans 11</default>
</key>
<key name="favorite-apps" type="stringlist">
  <default>
    <item>org.example.Files</item>
    <item>org.example.Terminal</item>
  </default>
</key>
```

- A string is taken as written, spaces and line breaks included, so keep the
  tags on the same line as the text. A string made only of whitespace reads as
  empty (in an `<item>` it is kept).
- `<default/>` is an empty string or an empty list.
- Booleans are `true` or `false`. Numbers are decimal, and doubles finite.
  `<range>` bounds are written the same way.

### Enums

A key with `enum="..."` instead of `type` takes one of the values of an
`<enum>`:

```xml
<enum id="org.example.FillMode">
  <value nick="stretch" value="0"/>
  <value nick="preserve-aspect-fit" value="1"/>
</enum>

<!-- inside a <schema> -->
<key name="fill-mode" enum="org.example.FillMode">
  <default>stretch</default>
</key>
```

In QML the property is a number, and the `Settings` object has a read-only
property named after the key with the values:

```qml
visible: settings.fillMode === settings.FillMode.PreserveAspectFit
```

- The names are the key name and the nicks in PascalCase. Nicks are made of
  letters, digits and hyphens and start with a letter; numbers are 32-bit.
- Schemas, overrides and storage use the nick, so renumbering is safe and
  renaming a nick loses stored values.
- These are not `Q_ENUM` types: a misspelt value is `undefined`, and nothing
  reports it at build time.

`<choices>` remains a restriction on a `string` or `stringlist` key, which stays
a string in QML.

### Overrides

A `.settei.override` file is INI: a `[schema.id]` section, then `key=value`
lines.

```ini
[org.example.desktop.interface]
font-name=Inter 10
favorite-apps=org.example.Files, org.example.Terminal
```

A list is comma separated, with `\,` for a comma and `\\` for a backslash, and
an empty value is an empty list. Values are trimmed, so an override cannot
express leading or trailing spaces, line breaks or a list holding one empty
string.

Schemas written for earlier versions of Settei, with types such as `s` or `as`,
are rejected. **Check old overrides by hand**: quotes are now part of a string,
so `font-name='Inter 10'` is accepted with its quotes.

### Colors

Colors are written and stored as `#rgb`, `#rrggbb` or `#aarrggbb`:

```xml
<key name="primary-color" type="color">
  <default>#336688</default>
</key>
```

In QML the property is a `color`. It can be assigned a color or any string Qt
accepts as one, such as `"red"`; either is stored as `#rrggbb`, or `#aarrggbb`
if it is not opaque.

## Storage

| Platform | Location | External changes |
|----------|----------|------------------|
| Linux    | dconf, user database | `ca.desrt.dconf.Writer.Notify` and a file watcher |
| Windows  | `HKCU\Software\<Organization>\<Application>\<path>` | `RegNotifyChangeKeyValue` |
| macOS    | `~/Library/Preferences/<schema id>.plist` | file watcher |

`SETTEI_BACKEND=memory` selects a non-persistent backend.

- **Linux**: dconf stores GVariant, so `bool`, `int`, `uint`, `int64`,
  `uint64`, `double`, `string` and `stringlist` are stored as `b i u x t d s as`,
  and colors as `s`. The `dconf` tool shows and takes GVariant text.
  dconf's D-Bus writer has no read method, so values are read from
  `$XDG_CONFIG_HOME/dconf/user`. That file is watched too, because the signal
  stays on the writer's bus: changes made from outside a `dbus-run-session` or
  a nested session still arrive. `DCONF_PROFILE`, system databases and locks
  are ignored. Writes are synchronous D-Bus calls on the calling thread.
- **Windows**: the keys are those of `QSettings`, with the schema path as a
  subkey. The organization is `QCoreApplication::organizationName()`, or
  `organizationDomain()` if that is empty; the application is
  `applicationName()`. Values are read from
  `HKCU\Software\<Organization>\<Application>`, then
  `HKCU\Software\<Organization>\OrganizationDefaults`, then the same two
  under `HKLM`; writes and change notifications use the first only. Without an
  organization nothing is stored, as with `QSettings`. `bool`, `int` and `uint`
  are stored as `REG_DWORD`, `stringlist` as `REG_MULTI_SZ`, and everything else
  as `REG_SZ`. A list containing an empty string cannot be stored.
- **macOS**: values are plist booleans, integers, reals, strings and arrays.
  Files are accessed directly rather than through `CFPreferences`,
  so `cfprefsd` caching may interfere with `defaults`.

## Dependencies to watch

- `bincode` 2.0.1 is the last functional release; the project is unmaintained.
- `zbus` is held at 5.x because 6 removed the blocking API.
- zvariant's GVariant support is deprecated in favour of `zgvariant`.

## Inside the Liri superbuild

The top-level `CMakeLists.txt` adds every subdirectory that has one, so this
module is built with the rest. To leave it out, list the wanted subprojects in
`LIRI_BUILD_SUBPROJECTS`.

## License

Settei is licensed under [GPL-3.0-or-later](LICENSES/GPL-3.0-or-later.txt).
Build files, `README.md` and other trivial files are dedicated to the public
domain under [CC0-1.0](LICENSES/CC0-1.0.txt). SPDX headers and
[REUSE.toml](REUSE.toml) record per-file licensing and attribution.

Run `reuse lint` to check licensing metadata locally. The REUSE workflow runs
the same check on every push and pull request.
