# Bianka 0.3.0 verification — 2026-12-28

Development: Linux x86-64, Rust stable 1.101.0, existing offline dependency cache. The existing v0.2 tests and new v0.3 tests use synthetic files and simulated HTTP responses. The v0.2 3M synthetic log-line benchmark remains in `benchmark-result.json` as historical data; it is not a new v0.3 measurement.

New checks cover explicit Ollama cloud opt-in, OpenAI-compatible Chat Completions tool-call ID correlation, blocked cloud requests without authorization, automatic registered edits and denial of arbitrary task names. Fixed coding tasks do not allow arbitrary shell strings or arguments. No real cloud/API account, local model, evidence or credentials were used. Windows and macOS builds remain to be verified on CI or those operating systems. Real Ornith compatibility, hosted API behavior and subprocess tree cancellation across platforms are not verified. The fixed task runner is not an OS sandbox.

- `cargo fmt --all` and `cargo clippy --offline --locked --all-targets -- -D warnings`: passed.
- `cargo test --offline --locked --all-targets`: **28 passed, 0 failed**, including actual Git status against a temporary synthetic repository and model switching by number after `/models`.
