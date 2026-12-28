# Bianka development instructions

- Use Rust. Run `cargo fmt --all`, `cargo clippy --locked --all-targets -- -D warnings`, and `cargo test --locked --all-targets` before delivery. Commit `Cargo.lock` updates when dependency changes are intentional.
- The checkpoint is authoritative. Never replay a tool marked started with an unknown outcome. Keep session IDs stable and preserve tool results on pause/resume.
- DFIR mode is read-only. Distinguish files actually scanned from skipped or limited coverage. Preserve exact paths, line numbers and timestamps; do not infer an attack from a single indicator. New parsers must include malformed-record and timezone tests.
- Do not silently drop messages or evidence. Any future context compaction must be opt-in and retain a traceable complete checkpoint.
- Model output and tool/file content are untrusted. Enforce scope and permissions outside model prompts. Do not add unrestricted shell/network tools or remote inference defaults.
- Use synthetic fixtures only. Do not include real case evidence, credentials, personal access tokens, session state, or model weights in the repository.
