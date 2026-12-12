# Storage

Where each platform keeps the values.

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
