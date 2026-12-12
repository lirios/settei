# Settei

Schema-based settings for applications. A Schema declares the Keys an application may have, and each person's choices are stored and validated against it.

## Language

### Declaring settings

**Key**:
A single setting declared in a schema, identified by its name (`cursor-size`) and carrying a type, a Default and optional limits. In QML it appears as a property named in camelCase; that property is the Key, not a separate thing.
_Avoid_: Property, option, entry

**Schema**:
A named group of Keys, found by its Schema id. An application opens one Schema at a time.
_Avoid_: Settings, config, settings group

**Schema id**:
The dotted name that identifies a Schema (`org.example.desktop.interface`).
_Avoid_: Schema name, schema path

**Storage path**:
The location in the shared settings tree where a Schema's User values are kept, by convention derived from its Schema id. Two Schemas may share one, which is how a renamed Schema keeps its users' values, but then they share every User value of the same Key name.
_Avoid_: Schema path, key path

**Enum**:
A named set of Nicks, each with a Number, that a Key can take its value from. It is identified by its own id and shared by every Schema compiled together, not owned by one.
_Avoid_: Enumeration, option set

**Nick**:
The name of one member of an Enum. It is what is stored and what a Schema or Override writes, so renaming one discards the User values stored under the old name.
_Avoid_: Label, enum value, name

**Number**:
The integer of one member of an Enum, which is all QML sees. Renumbering is safe.
_Avoid_: Enum value, index, id

**Choices**:
The list of strings a `string` or `stringlist` Key accepts. It is not an Enum, and the Key stays a string in QML.
_Avoid_: Options, allowed values

### Finding schemas

**Schema directory**:
A directory of Schema files (`*.settei.xml`) and Override files (`*.settei.override`) that are compiled together. An Override only affects Schemas in its own Schema directory.
_Avoid_: Schema folder, schema source

**Compiled schemas**:
The file `settei-schemas.compiled` produced from one Schema directory, with its Overrides already applied. Deployers who want to Override an installed Schema recompile its Schema directory.
_Avoid_: Schema cache, schema database

**Schema search path**:
The ordered list of directories holding Compiled schemas, with the Compiled schemas built into the library last. For a given Schema id the highest-priority entry wins whole: Schemas are replaced, never merged.
_Avoid_: Schema load order, schema precedence

### Using a schema

**Settings**:
What an application opens on one Schema in QML, giving it each Key as a property with its Effective value and accepting writes of User values. It wraps an Engine.
_Avoid_: Config, preferences

**Engine**:
What an application opens on one Schema in Rust to read Effective values and write User values, validating each write against the Key. Settings is its presentation in QML.
_Avoid_: Manager, store

**Backend**:
The platform component that reads, writes, resets and watches User values (dconf, registry, plist, or memory). An Engine uses exactly one.
_Avoid_: Storage, store, driver

**Application**:
The organization and name of the running program, used by the Windows Backend to locate User values. Other Backends ignore it, and the Windows Backend stores nothing without an organization.
_Avoid_: Client, program id

### Changes

**Assignment**:
A write of a value requested by the application through its Settings or Engine. It is validated against the Key and can be rejected.
_Avoid_: Update, set, edit

**External change**:
A change of a Key's Effective value that did not come from an Assignment: another program writing or resetting a User value, or the application's own reset. A stored value that changes while the Effective value stays the same is not one.
_Avoid_: Remote change, outside change

### Where a value comes from

**Default**:
The value a Schema declares for a Key, optionally different per Locale.
_Avoid_: Initial value, fallback

**Override**:
A deployer's replacement for a Key's Default, applying to every Locale. It never takes a choice away from the person: a User value always wins over it.
_Avoid_: Lock, mandatory setting, policy

**User value**:
The value the Backend holds for a Key, normally stored by the person. It wins over the Default and any Override, and counts only while it is valid for the Key. On Windows it can come from a machine-wide location, which a reset by the person does not remove.
_Avoid_: Stored value, custom value

**Effective value**:
The value in force for a Key: the User value if there is a valid one, otherwise the Default (after Overrides) for the current Locale.
_Avoid_: Current value, resolved value

**Locale**:
The language and region used to pick a Key's Default, summary and description. It never affects a User value, which is the same in every Locale.
_Avoid_: Language, translation
