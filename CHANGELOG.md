# Changelog

## 0.2.0 - 2026-12-22

This release reads MS Project XML as well as `.mpp`, and gives you the data
needed to work out what a project costs.

### New

- **Open MS Project XML files.** Files made with Project's "Save As XML" now
  work everywhere `.mpp` files do: in the library, the command line and the
  browser build. You call the same functions and get the same project structure,
  so an application can accept both formats without separate code.
- **Calculate costs with the right prices.** You can now see how a resource's
  rates change over time, which of its price lists (A–E) an assignment uses, and
  whether a material is used as a fixed amount or per hour, day or week. See
  `Resource::rate_tables`, `Assignment::rate_table` and
  `Assignment::rate_scale`.
- **Include fixed costs of tasks.** Costs entered on the task itself, not on its
  resources, are available together with when they are charged: at the start, at
  the end or spread over the task.

### Changed

- **Prices per unit are no longer shown as hourly.** The rate of a material or
  cost resource is now marked as flat, so a price per ton can't be mistaken for
  a price per hour. If your code reads `Rate::unit`, handle the new
  `RateUnit::Flat` case; `Rate::as_major_units_per_hour()` is now
  `Rate::amount()`.
- **Cost data has moved out of the unnamed fields.** If you read rate tables or
  fixed costs from `extended` by their numeric keys, use the new properties
  instead.
- **Broken numbers no longer reach your calculations.** When a damaged file
  holds a value that is not a real number (NaN or infinity), the value is left
  empty and a warning tells you which field was affected.
- **Rust 1.88 or newer is required.**

### Fixed

- Summary tasks collapsed in Project 2013 or later were shown as expanded.
- Projects created in Project 2013 or later could lose their project calendar,
  because the base calendar was taken for a resource's own.
- Working hours could be wrong in files whose default week is not Monday to
  Friday, 08:00–12:00 and 13:00–17:00, which depends on the language and region
  of Project. The week stored in the file is now used.
- Some tasks could get the wrong ID.
- Files saved by Project 2013 or later no longer produce warnings about an
  unverified layout when nothing is wrong with them.

## 0.1.0 - 2026-12-07

- Initial release: a pure Rust crate (`mpp-reader`) that decodes MPP14 files
  (calendars, resources, tasks, relations, assignments, project properties, and
  diagnostics), with a CLI (`mpp-reader-cli`) and a WebAssembly build
  (`mpp-reader-wasm`).
