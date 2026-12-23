# Contributing to LineFault

First of all, thank you for your interest in contributing to LineFault! 🎉 
LineFault is a static analysis tool that hooks deeply into the Rust compiler (`rustc`) to detect false sharing and memory ordering inefficiencies. We welcome contributions from everyone, whether it's fixing bugs, adding new heuristic rules, or improving documentation.

## 🛠️ Local Development Setup

Because LineFault uses compiler internals via `dylint`, it relies heavily on the `nightly` Rust toolchain.

### 1. Prerequisites
Ensure you have Rust installed via [rustup](https://rustup.rs/). You will also need the `cargo-dylint` tool:
```bash
cargo install --locked cargo-dylint@6.3.2 dylint-link@6.3.2
```

### 2. Clone and Build
Clone the repository and build the linter. Cargo will automatically download the specific nightly compiler version specified in `rust-toolchain`.
```bash
git clone https://github.com/ddsha441981/linefault.git
cd linefault/linefault
cargo build
```

## 🧪 Testing Your Changes

LineFault uses `ui` tests to verify that the linter produces the exact correct output (including spans and confidence tags).

### 1. Running Unit/UI Tests
To run the automated test suite:
```bash
cargo test --lib ui
```
If you intentionally changed the linter's output (e.g., modified a warning message or added a new lint case), the UI tests will fail because they don't match the golden `.stderr` files. To automatically update these golden files, run the test suite in "bless" mode:
```bash
cargo test --lib ui -- --bless
```
*Note: Always review the Git diff of the `.stderr` files after blessing to ensure the new output is actually correct!*

### 2. Real-World Validation
Before submitting major structural changes or MIR engine tweaks, you should validate your changes against real-world crates to ensure you haven't introduced infinite loops, ICEs (Internal Compiler Errors), or massive false-positive regressions.

You can use the provided verification script. First, create an `external_tests` folder **one level above** the linefault repository (i.e. alongside it), and clone the target projects (`tokio`, `crossbeam`, etc.) into it:
```bash
# From the linefault repository root, go up one level
cd .. 
mkdir external_tests && cd external_tests
git clone https://github.com/crossbeam-rs/crossbeam.git
git clone https://github.com/tokio-rs/tokio.git
git clone https://github.com/rayon-rs/rayon.git
# ... clone other repos as needed
cd ../linefault
```

Then run the script:
```bash
cd scripts
./run_verification.sh
```

## 📥 Submitting a Pull Request

When you're ready to submit your code:

1. **Format your code:** Run `cargo fmt`
2. **Lint your code:** Run `cargo clippy -- -D warnings`
3. **Run tests:** Ensure `cargo test --lib ui` passes cleanly.
4. **Descriptive PR:** Open a PR describing *what* you changed and *why*. If your PR modifies the structural confidence logic, please include the `run_verification.sh` output in your PR description.
5. **Conventional Commits:** Use [Conventional Commits](https://www.conventionalcommits.org/) subjects (`feat:`, `fix:`, `docs:`, `ci:`, `chore:`, …). `CHANGELOG.md` sections are generated from them with [cocogitto](https://docs.cocogitto.io/) (`cog.toml`); `cog check` verifies a range.

## 🧠 Architecture Overview for Contributors

- `src/lib.rs`: The main entry point. Handles AST traversal, nested struct peeling, and cache-line byte offset math.
- `src/mir_usage.rs`: The MIR engine. Walks `optimized_mir()` to detect loops, reads, writes, and thread-spawn bounds to upgrade confidence scores.
- `src/memory_ordering.rs`: Implements LF100/LF101 to analyze `AtomicUsize` memory orderings and suggest cycle-efficient alternatives.
- `src/utils.rs`: Shared utilities for deep type-resolution and wrapper peeling.

Thank you for making Rust concurrent programming faster and safer! 🚀
