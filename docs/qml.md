# QML module

The `Liri.Settei 1.0` module.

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
