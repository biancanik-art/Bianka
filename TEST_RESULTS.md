# Bianka 0.3.0 verification — 2026-12-28

Development: Linux x86-64, Rust stable 1.101.0, existing offline dependency cache. The existing v0.2 tests and new v0.3 tests use synthetic files and simulated HTTP responses. The v0.2 3M synthetic log-line benchmark remains in `benchmark-result.json` as historical data; it is not a new v0.3 measurement.

New checks cover explicit Ollama cloud opt-in, OpenAI-compatible Chat Completions tool-call ID correlation, blocked cloud requests without authorization, automatic registered edits and denial of arbitrary task names. Fixed coding tasks do not allow arbitrary shell strings or arguments. No real cloud/API account, local model, evidence or credentials were used. Windows and macOS builds remain to be verified on CI or those operating systems. Real Ornith compatibility, hosted API behavior and subprocess tree cancellation across platforms are not verified. The fixed task runner is not an OS sandbox.

- `cargo fmt --all` and `cargo clippy --offline --locked --all-targets -- -D warnings`: passed.
- `cargo test --offline --locked --all-targets`: **28 passed, 0 failed**, including actual Git status against a temporary synthetic repository and model switching by number after `/models`.

## v0.3.1 interactive reasoning and startup

- `cargo fmt --all` and `cargo clippy --offline --locked --all-targets -- -D warnings`: passed.
- `cargo test --offline --locked --all-targets`: **33 passed, 0 failed**.
- Added synthetic HTTP verification of advertised Ollama reasoning levels, max-to-high capping, binary thinking controls, absent metadata, OpenAI-compatible `reasoning_effort`, menu/combined selection, per-model settings across process restart, and first launch from home without a workspace argument. The new launch test creates a dedicated workspace in a temporary synthetic home directory and completes a mock conversation.
- Actual inference remains untested here; requested and sent effort are distinct from measured model reasoning. Windows/macOS target builds and tests remain for CI or a target-machine test.

## v0.3.2 terminal artwork

- `cargo fmt --all` and `cargo clippy --offline --locked --all-targets -- -D warnings`: passed.
- `cargo test --offline --locked --all-targets`: **37 passed, 0 failed**.
- `cargo build --offline --release --locked`: passed; `bianka --version` returned `bianka 0.3.2`.
- Validated all 41 ASCII drawings' width and printable characters, theme selection and seasonal bias, no immediate repeats, fixed-height redraw and cleanup, saved theme configuration across restarts, and unchanged mock provider payloads. Piped CLI tests produced no ANSI cursor sequences.
- Separate Linux pseudo-terminal exercise used an 11.25-second mock HTTP response: Christmas ornament at 3 seconds, tree at 10 seconds, ANSI cleanup followed by the mock answer; no waiting art in provider request or session checkpoint. This is not a real inference or native Windows terminal test. Unknown terminal hosts use static/plain mode; resizing a live terminal can affect cursor alignment.

## v0.4.0 offline DFIR parsers and timelines

- `cargo fmt --all -- --check` and `cargo clippy --offline --locked --all-targets -- -D warnings`: passed.
- `cargo test --offline --locked --all-targets`: **43 passed, 0 failed**.
- Six new synthetic integration tests exercise explicit timestamp units/offsets and missing timezone rejection, valid and corrupted MFT fixups, USN V2/V3/V4 and malformed length, a minimal registry root key, malformed EVTX/hive input, and mixed CSV/JSONL/gzip timeline ordering/counts, date filters, hash verification and output scope. No real-world EVTX record decoding, transaction-log recovery, full-size case corpus, actual inference or Windows/macOS runtime was validated in this development environment.
- `cargo build --offline --release --locked`: passed; release executable returned `bianka 0.4.0`.

## v0.4.1 fuchsia waiting indicator

- Formatting, Clippy with warnings denied, all-target tests and release build passed; **44 passed, 0 failed**. Release executable reports `bianka 0.4.1`.
- Unit test checks RGB fuchsia and bright-magenta fallback frames, including a foreground reset on every line and plain output for unrecognized layouts.
- Linux pseudo-terminal exercise with mock HTTP inference verified two fuchsia frames (at 3 and 10 seconds), ten resets, cursor cleanup, uncolored subsequent answer, and no UI strings in the provider request or session checkpoint. Actual Windows rendering remains untested.

## v0.4.2 Windows console color detection

- Formatting, Clippy, all-target Linux tests (**45 passed, 0 failed**) and Linux release build passed. Release executable reports `bianka 0.4.2`.
- The verbatim artwork module, including the new Windows-only console API implementation, passed Windows-target Clippy (`x86_64-pc-windows-gnu`, warnings denied) in an isolated temporary Rust crate with its production dependencies. Full-project Windows cross-check could not finish because the environment lacks the MinGW C compiler required by native dependencies. Actual Windows rendering remains to be verified on a real Windows console.
- Directly probes the Windows standard error console handle, enables VT output flags when supported and restores the original mode. On legacy consoles without VT, uses temporary native bright-magenta foreground attributes. Tests verify layout/color selection independently of cursor redraw. No changes to the Ollama provider, session or DFIR data.

## v0.4.3 animated ASCII scenes

- Formatting, Clippy, Linux all-target tests (**47 passed, 0 failed**) and Linux release build passed; release executable reports `bianka 0.4.3`.
- All 42 named scenes (including Santa) produced at least three distinct poses; all poses remain four rows of printable ASCII, at most 28 columns. Tests verify a changing spinner and fixed-height redraw.
- Linux pseudo-terminal mock inference lasting 13 seconds showed 33 frames, two different scene names, all four spinner states, 165 fuchsia foreground sequences and matching resets, cursor cleanup, uncolored subsequent answer, and no animation text in the provider request or session checkpoint.
- The verbatim artwork module including Windows console support passed Windows-target Clippy (warnings denied) in the isolated temporary Windows-target crate. Actual Windows animation rendering still needs a real-console test; unknown/non-ANSI consoles retain the static fallback.

## v0.7.0 native harness permissions and unified DFIR — 2026-12-29

- Windows x86-64: `cargo fmt --all`, `cargo clippy --locked --all-targets -- -D warnings`, and `cargo test --locked --all-targets` passed: **55 passed, 0 failed**.
- `cargo build --release --locked` passed; the release executable returned `bianka 0.7.0`.
- A real synthetic PowerShell test ran a workspace `.ps1` through `run_process`, verified that `OPENAI_API_KEY` was absent from the child environment, and created the expected workspace file. Policy tests reject inline interpreter code, parent traversal, direct Git network operations and registry/account commands.
- Approval tests verify that `OnRequest` checkpoints retain an unstarted tool call, make no change before approval, and execute that exact call once after approval. Interrupted calls retain the existing no-replay behavior.
- Synthetic tests cover SHA-256-guarded exact text replacement, contained directory creation, file metadata, bounded RAW disk bytes, oversized read rejection, log/timeline parsers and KDFT adapter behavior.
- Interactive Windows smoke test verified `/profile coding`, `/permissions ask`, status output and `/dfiir tools` without Docker.
- `read_disk` currently returns logical bytes only for flat RAW/DD/IMG input. E01 remains supported for partition discovery through KDFT/mmls; logical E01 byte extraction requires a trusted forensic reader or a verified export. Native project processes are permission-gated and constrained by policy, but project code is not an OS sandbox.

## v0.7.1 terminal completion, input color and security skills — 2026-12-29

- Windows x86-64: formatting, `cargo clippy --locked --all-targets -- -D warnings`, and `cargo test --locked --all-targets` passed: **58 passed, 0 failed**.
- Added TTY-only slash-command and common-option completion, in-memory Up/Down history, and cream-yellow input highlighting. Unit tests cover completion candidates and color/reset output; redirected and piped CLI tests continue to use the plain input path.
- Imported the user-provided Ornith security prompt modules as one supplemental pack. Unit tests verify the DFIR system prompt contains evidence-validation, timeline and Windows-security modules plus the non-escalation rule. A TTY smoke test verified `/dfir on` and `/dfir skills` output.
- The GitHub CI matrix continues to build, lint and test Windows, Ubuntu and macOS; its obsolete Docker test was removed. Windows is the locally executed target for this release, so macOS/Linux runtime confirmation remains delegated to that matrix or a native host.
