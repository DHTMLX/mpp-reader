# mpp-reader WASM

Browser WebAssembly bindings for the `mpp-reader` library live in this crate. Keep
domain behavior in the core crate; this crate should only translate values at
the JavaScript boundary.

Build the browser package from the repository root:

```sh
task build:wasm
```

To include standard OLE title/author/manager/company metadata and legacy
code-page decoding, opt into the disabled-by-default feature:

```sh
wasm-pack build crates/mpp-reader-wasm --target web --features document-metadata
```

To omit fields whose only output name would be a format-native hexadecimal
identifier, along with their related diagnostics, use:

```js
const decoded = readWithOptions(bytes, false, false);
```

The third argument controls Task Flag1 through Flag20. It defaults to `true`
when omitted.
