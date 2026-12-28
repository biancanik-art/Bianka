# Bianka 0.2.0 verification — 2026-12-28

Development environment: Linux x86-64, stable Rust 1.101.0. The dependency lockfile is included.

- `cargo check --locked --all-targets`: passed.
- `cargo fmt --all -- --check`: passed.
- `cargo clippy --locked --all-targets -- -D warnings`: passed.
- `cargo test --locked --all-targets`: 22 tests passed, zero failed.
- `cargo build --release --locked`: passed; `bianka --version` returned `bianka 0.2.0`.

New HTTP tests run the actual CLI against a loopback mock Ollama server. They cover first launch without subcommands, installed model discovery, selecting by number, the exact class of HTTP 400 unsupported-tools error, automatic JSON compatibility fallback, real deterministic read_file execution, delivery of tool results in compatibility mode, ordinary final replies, follow-up conversation, saved model selection on restart, user-initiated model pull, and refusal to fall back for an unrelated 400. Additional unit tests check envelope translation and rejection of malformed calls. Existing native-tool, permission, coverage, persistence, crash recovery, HTTP retry and continuation tests pass.

Real Ornith and Gemma inference, native Windows/macOS execution, streaming and terminal/MCP tools are not verified or implemented here as applicable. A GitHub Actions matrix is included to run builds and tests on target platforms. No live evidence or user credentials were used. The 0.2.0 release binary was benchmarked separately on 3,000,000 synthetic lines (195,009,000 bytes), finding all 3,000 planted matching lines with complete coverage in 0.406 seconds. This is a simple cached/likely-cached ASCII literal search without model inference, not real-case performance. See `benchmark-result.json`; rerun `python3 scripts/benchmark.py target/release/bianka` (or `.exe` path on Windows) to measure that fixture on the target machine.
