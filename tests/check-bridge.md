# Checking what Rust and Objective-C agree on

Run `tests/check-bridge` from the repository root. The Mac build runs it before staging the app. It needs Python 3 and Rust, creates temporary compiler metadata and never starts Omaportal.

Two headers own the cross-language declarations and lifetime rules: [Bridge.h](../crates/omaportal-host/mac/Bridge.h) for the host, and [Viewer.h](../crates/omaportal-client/native/mac/Viewer.h) for the viewer. Keep native functions above the `// Rust callbacks` marker and Rust exports below it. Use plain C prototypes, named parameters, `(void)` for no arguments and `_Noreturn void` for Rust's `!`. The opaque query token passes through C unchanged. Only the Rust reply callback knows its concrete pointee type.

The checker reads the literal `unsafe extern "C"` blocks and `#[unsafe(no_mangle)]` C exports in `crates/omaportal-host/src/host.rs`, `crates/omaportal-host/src/host/**/*.rs`, `crates/omaportal-client/src/viewer/mac/*.rs` and `crates/omaportal-client/src/manager/mac.rs`. It compares names and direction, then asks rustc to type-check each signature against the header. Keep the host's system imports in the checker's exclusion list. The viewer's own names all begin with `omaportal_`, and it leaves out the others. Macro-generated bindings and conditional compilation are outside its scope.

For a boundary change, update the header and both implementations together. Run the checker, then `cargo build --locked` on macOS with Opus installed. Clang checks native definitions because every file imports its header, and the linker resolves calls. Review pointer ownership, thread affinity and ordering of same-typed arguments manually.
