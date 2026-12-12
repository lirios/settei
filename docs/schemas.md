# Schemas

The schema language, the compiler and what is supported. See the [glossary](../GLOSSARY.md) for the terms used here.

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
