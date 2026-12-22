# mpp-reader

Read Microsoft Project `.mpp` and MS Project XML files in Rust.

You pass in the file bytes and get back plain, typed structs: tasks, resources, assignments, dependencies, calendars and custom fields.

- Pure Rust, no platform dependencies, no I/O
- Builds for native targets and `wasm32-unknown-unknown`
- Every public type implements `serde::Serialize`
- Supports the MPP14 format family (Project 2010 and later) and MS Project XML (MSPDI, Project's "Save As XML"), both through the same functions and into the same structs

## Install

```sh
cargo add mpp-reader
```

To also read title, subject, author, manager and company from the OLE document properties:

```sh
cargo add mpp-reader --features document-metadata
```

## Quick start

```rust
use mpp_reader::read;

let bytes = std::fs::read("plan.mpp")?;
let decoded = read(&bytes)?;

for task in &decoded.project.tasks {
    println!(
        "{} {} {:?} {:?}",
        task.id.0,
        task.name.as_deref().unwrap_or(""),
        task.start.map(|d| d.to_string()),
        task.duration.map(|d| d.as_minutes()),
    );
}
```

## API

The crate exports three functions.

### `detect(bytes)`

Returns `Some(FormatId::Mpp14)` for an `.mpp` file, `Some(FormatId::Mspdi)` for MS Project XML, and `None` for anything else.

```rust
mpp_reader::detect(&bytes); // Some(FormatId::Mpp14), Some(FormatId::Mspdi) or None
```

### `read(bytes)`

Decodes the whole file and returns `Result<Decoded, ReadError>`. `Decoded` holds `source`, `project` and `diagnostics`. Input that starts with `<` is read as MS Project XML; anything else as an `.mpp` file. `source.format` says which.

### `read_with_options(bytes, &options)`

The same as `read`, with `ReadOptions`. `read` uses `ReadOptions::default()`.

| Field | Default | Meaning |
| --- | --- | --- |
| `preserve_unknown_fields` | `true` | Keep fields that have no stable name under their native key (`"mpp14:0x0B4000A4"`, or for XML the element name, `"mspdi:FreeSlack"`), with diagnostics that describe them. Set `false` for a shorter result. |
| `include_custom_flags` | `true` | Include the `flag1` … `flag20` custom fields. |

```rust
use mpp_reader::{read_with_options, ReadOptions};

let options = ReadOptions {
    preserve_unknown_fields: false,
    ..ReadOptions::default()
};
let decoded = read_with_options(&bytes, &options)?;
```

### Cargo features

| Feature | Default | Meaning |
| --- | --- | --- |
| `document-metadata` | off | Read title, subject, author, manager and company from the OLE document properties. These values then replace the ones the project stores itself. Off by default, because the legacy code-page tables it needs make WebAssembly builds noticeably larger. |

### `ReadError`

`read` returns a `ReadError` only when the file can't be read at all. `error.code()` gives the variant as a `snake_case` string:

| Variant | `code()` | Meaning |
| --- | --- | --- |
| `NotAContainer` | `not_a_container` | neither a Compound File Binary container nor an XML document |
| `UnsupportedFormat { identity }` | `unsupported_format` | a container or XML document, but not a supported project format |
| `PasswordProtected` | `password_protected` | the project is password protected |
| `Malformed { stream, offset, message }` | `malformed` | the damage keeps the entity tables out of reach (for XML: a syntax error, with its line and column) |

```rust
use mpp_reader::{read, ReadError};

match read(&bytes) {
    Ok(decoded) => { /* decoded.project, decoded.diagnostics */ }
    Err(ReadError::PasswordProtected) => eprintln!("password protected"),
    Err(error) => eprintln!("{}: {error}", error.code()),
}
```

`ReadError` is `#[non_exhaustive]`, so a `match` needs a catch-all arm.

### Diagnostics

Smaller problems don't fail the read. A record that can't be decoded is skipped, the rest of the file is decoded, and the reason goes to `decoded.diagnostics`.
Each `Diagnostic` has a `severity` (`Info`, `Warning`, `Error`), a `code`, the stream and offset it came from, and an `occurrences` count: a condition that repeats across entities is reported once.

## The result

`read` returns a `Decoded` value. The [API documentation](https://docs.rs/mpp-reader) lists every type and field.

Tasks come in display order. Entities refer to each other by typed ids: `task.parent`, `assignment.task`, `assignment.resource`, `relation.from`, `task.calendar` and so on. `ProjectFile` resolves them:

```rust
let project = &decoded.project;

for root in project.roots() {
    for child in project.children(root.id) {
        // ...
    }
}

let resource = project.resource(assignment.resource);
```

### Value conventions

- Every base property is an `Option`
- Enums that map a stored code are `#[non_exhaustive]` and have an `Unknown(raw)` variant for codes the reader doesn't recognize.
- Dates are civil `DateTime` values with no timezone. Times of day are `TimeOfDay`. Converting to an absolute instant is up to you.
- Scaled values keep the stored number in `raw` and derive the rest: `duration.as_minutes()`, `work.as_hours()`, `cost.as_major_units()`, `units.as_percent()`. A rate's `raw` is per hour whatever `unit` Project displays it in, or per unit of material when `unit` is `flat` (`RateUnit::Flat`). Converting a duration to days or weeks depends on the project's settings, so it takes them explicitly: `duration.in_unit(unit, &project.time_conversion())`.
- `extended` holds every decoded field that has no named property. Keys are custom field slots (`text3`, `flag12`) or native identifiers (`mpp14:0x0B4000A4`, and for XML `mspdi:FreeSlack`), and each value is a `Value` (`Text`, `Date`, `Cost`, `Flag` and so on).
- Raw bytes are `Vec<u8>`: `notes.raw`, and `Value::Binary`. Notes from `.mpp` files are rich text with no `text`; notes from XML have `text`.
- XML files do not store whether a summary is collapsed, so `task.open` is never set for them.

### JSON

Add `serde_json` to get JSON:

```rust
let json = serde_json::to_string(&decoded)?;
```

Absent fields are omitted, names and enum values are `snake_case`, dates are `"YYYY-MM-DDTHH:MM:SS"`, times of day are `"HH:MM:SS"`, and an unknown code becomes `{ "unknown": <raw> }`. This is the same JSON the command line tool prints and the WebAssembly bindings return.

## Command line

The workspace also builds an `mpp-reader` binary that prints a file as JSON:

```sh
cargo run -p mpp-reader-cli -- inspect plan.mpp --pretty
cargo run -p mpp-reader-cli -- inspect plan.mpp --summary
cargo run -p mpp-reader-cli -- inspect plan.xml --summary
cargo run -p mpp-reader-cli -- inspect plan.mpp --known-fields-only --no-custom-flags
```

`-` reads standard input. Exit code `1` means the file couldn't be read. Diagnostics alone never change the exit code.

## Development

```sh
cargo build
cargo test
task build:wasm   # wasm-pack build of crates/mpp-reader-wasm
```

```text
crates/
  mpp-reader-core/    the mpp-reader library crate
    src/domain.rs     the decoded structure
    src/formats/mpp/  the MPP14 reader
      generated/      generated field and type tables
    src/formats/mspdi/  the MS Project XML reader
    tests/            fixture tests
  mpp-reader-cli/     the mpp-reader command
  mpp-reader-wasm/    browser WebAssembly bindings
fixtures/mpp14/       sample .mpp files and Project's Save As XML of them
```

## Related projects

- [mpp-reader-js](https://github.com/DHTMLX/mpp-reader-js) reads the same files in JavaScript, with the same output.
- mpp-reader is inspired by [MPXJ](https://github.com/joniles/mpxj), the Java and .NET library for project files. It isn't a port of MPXJ and doesn't use any MPXJ code.

## License

[LGPL-3.0-or-later](https://github.com/DHTMLX/mpp-reader/blob/main/COPYING.LESSER). See also [COPYING](https://github.com/DHTMLX/mpp-reader/blob/main/COPYING).

Copyright © XB Software
