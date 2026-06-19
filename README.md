# LineFault

A Rust static analysis tool (built with [`cargo-dylint`](https://github.com/trailofbits/dylint)) to detect **cache-line false sharing** risks in concurrent structs.

## What is False Sharing?

If two fields that can be mutated independently (e.g., two `AtomicUsize` fields, or an `Atomic` and a `Mutex`) sit in the same CPU cache line, mutating one will invalidate the cache line for the other across cores. This causes significant cache coherency traffic, destroying parallel performance.

This lint hooks directly into the `rustc` compiler's layout engine to compute the *actual byte offsets* of your struct fields post-compilation (ignoring declaration order and accounting for Rust's default `repr(Rust)` field repacking).

## Features

- **Architecture-Aware Detection:** Cache line boundaries are hardware-dependent. LineFault uses rules derived from `crossbeam`:
  - `128 bytes`: x86_64 (accounts for spatial prefetchers fetching adjacent 64-byte lines), aarch64, powerpc64.
  - `32 bytes`: arm, mips, mips64, sparc, hexagon.
  - `16 bytes`: m68k.
  - `256 bytes`: s390x.
  - `64 bytes`: everything else.
- **Concurrency Primitive Detection:** Automatically scans for `Atomic*` (from `core::sync::atomic`), `Mutex`, and `RwLock` (from `std::sync` and `parking_lot`).
- **Dual-Dimension Confidence Tagging:** Clearly labels each warning with two distinct tags:
  - `[Type Confidence]`: Indicates if types were exactly matched (`High`) or generic parameters had to be mocked (`Estimate (T substituted)`).
  - `[Alignment]`: Checks if your struct itself has the required `#[repr(align(128))]`. If not, it warns that the internal padding guarantees are `Unconfirmed`.
- **Generic Support via Substitution:** Gracefully handles generic structs by substituting generic arguments with `()` during layout computation to prevent monomorphization panics.

## Advanced Linting: `linefault_guarded_data`

In the standard library's `RwLock` (Issue #117470), false sharing occurred between the primitive lock state (`sys::RwLock`) and the generic payload `data`. Because the payload is not a concurrent primitive itself, the default `linefault` lint ignores this pattern to prevent extremely high false-positive rates on safe, idiomatic lock-guarded structs.

To catch this specific and highly destructive pattern, LineFault includes an opt-in lint variant: `linefault::linefault_guarded_data`.

To enable it, add the following to your crate:
```rust
#![feature(register_tool)]
#![register_tool(linefault)]
#![warn(linefault::linefault_guarded_data)]
```

## Installation & Usage

You must have `cargo-dylint` installed. LineFault relies on compiler internals, so it runs on a specific nightly toolchain.

```bash
cargo install cargo-dylint dylint-link
```

Run LineFault on your repository:
```bash
# Clone the linter
git clone https://github.com/ddsha441981/linefault.git
cd linefault && cargo build

# Go to your own rust project
cd ../your-rust-project

# Run the linter dynamically
DYLINT_LIBRARY_PATH=../linefault/target/debug cargo dylint --lib linefault
```

## Known Limitations (v1.0)

LineFault is a **structural heuristic**, not a strict semantic guarantee. Please be aware of the following scope limitations:

1. **No Usage Dataflow (False Positives):** The lint flags spatial proximity. Just because two atomics share a cache line doesn't mean it is false sharing. If they are only mutated sequentially by the same thread, there is no cache thrashing. Use `#[allow(linefault)]` to suppress warnings for safe, single-threaded structs.
2. **Generics Substitution Caveats:** To avoid monomorphization panics, generic parameters are substituted with `()`. If your concurrent primitive depends on `T` (e.g., `Mutex<T>`), the computed offset might differ when `T` is large due to `repr(Rust)` repacking.
3. **No Nested Type Flattening:** The lint currently only scans immediate top-level fields of a struct. It does not recurse into arrays (e.g., `[AtomicUsize; 4]`) or atomics buried inside nested helper structs.

## Example

### Bad Code ❌
```rust
use std::sync::atomic::AtomicUsize;
struct State {
    read_count: AtomicUsize,
    write_count: AtomicUsize,
}
```
**Warning:** `warning: [Type Confidence: High] [Alignment: Unconfirmed] Heuristic: fields read_count and write_count may false-share a cache line...`

### Good Code ✅
```rust
use std::sync::atomic::AtomicUsize;

#[repr(align(128))]
struct AlignedAtomic(AtomicUsize);

struct State {
    read_count: AtomicUsize,
    write_count: AlignedAtomic, // Pushed to the next 128-byte cache boundary
}
```
