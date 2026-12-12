# Dependencies to watch

Third-party crates with known caveats.

- `bincode` 2.0.1 is the last functional release; the project is unmaintained.
- `zbus` is held at 5.x because 6 removed the blocking API.
- zvariant's GVariant support is deprecated in favour of `zgvariant`.
