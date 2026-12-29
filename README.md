# Bianka 0.7.1

An independent, local-first Rust CLI model harness for DFIR and development. Formerly KHarness. Bianka talks to your existing Ollama server; it neither replaces Ollama nor changes its installation or model files. Optional cloud inference and OpenAI-compatible endpoints are explicitly enabled per launch.

## Unattended coding

From a trusted project directory, launch `bianka --auto`. Select an installed Ollama model with `/models`. Inside an existing conversation choose `/workspace C:\projects\example` first, then `/profile coding` and `/auto on`. Check `/status` and `/tools`. A profile or workspace change clears write and task permissions. `/protocol auto` only controls tool calling compatibility.

### Bianka with Ollama

Docker is not required. Bianka uses the development tools already installed on the host through the permission-gated `run_process` tool.

```powershell
bianka
/profile coding
/permissions ask
```

In `ask` mode, Bianka may inspect the project and propose edits or processes, but each mutating call pauses for `/approve` or `/deny`. Use `/permissions auto` (or `/auto on`) only in a trusted coding workspace when you want it to edit, build, test and iterate without per-call prompts.

`run_process` accepts only an allowlisted executable name and workspace-relative working directory. PowerShell, Bash, Python and Node must run a script stored inside the workspace; inline interpreter code, absolute paths, parent traversal, URLs and direct package/account/network subcommands are rejected. The child receives a reduced environment without API keys. Output and time are bounded. This is a policy boundary, not a kernel sandbox: trusted project code can still access resources available to your account, and a timed-out descendant may remain. Use an isolated VM for hostile code.

### Optional Codex handoff

Install the native Codex CLI on PATH outside the project. On Windows the launcher expects codex.exe. After starting Bianka with --auto, use either option below.

- `/codex local` opens Codex with the selected model on Ollama at 127.0.0.1:11434. Keep cloud off. Model compatibility varies.
- `/codex login` starts the official sign-in. Check `/codex status`, then authorize cloud for this project with `/cloud on` and enter `/codex` or `/codex fix the failing tests`.

The CLI runs in the foreground with workspace-write sandboxing and the never approval policy. It uses its own settings, integrations, account limits and transcript. Review those settings before use. Local model selection is not network isolation. Bianka does not import Codex conversations or credentials. Exit Codex to return to Bianka. These launches do not require Docker.

### Evidence

Keep the evidence workspace in the read-only DFIR profile. Use `/kdft` to select the sibling or PATH executable, or `/kdft C:\Tools\kdft.exe` to select an installed trusted binary for this launch. This selection overrides environment defaults. Then run `/partitions disk.E01`. No model, auto mode or container required.

## Local evidence review

Install Bianka and the optional KDFT partition reader with Rust. Ollama runs separately.

```powershell
cargo install --locked --force --git https://github.com/biancanik-art/KDFT-DFIR kdft-cli
cargo install --locked --force --git https://github.com/biancanik-art/Bianka bianka
bianka
```

In Bianka, choose the evidence root. Paths after that are relative to the workspace.

```text
/workspace C:\cases\example
/partitions disk.E01
/dfir logs
```

Both commands work offline without inference. The partition reader calls `kdft evidence partitions --json --path` with the first segment. Set BIANKA_KDFT to a trusted absolute executable path to override discovery. With neither override set, Bianka looks beside its own executable. An explicit BIANKA_MMLS takes precedence over automatic discovery.

Use `/dfir` for the whole workspace. Read coverage.json first for skipped sources, limits, parse errors and export counts. timeline.csv and timeline.jsonl contain sorted UTC events. undated.jsonl keeps unresolved timestamps separate. analysis.txt and analysis.json include observed patterns and cross-source matches with source locators. A shared IP, host or account alone does not establish identity or compromise. Correlation tracks up to 50,000 keys and reports up to 100 matches. Protect the private output directory as evidence.

For a fresh read-only session with local model review, use `/cloud off`, `/model ornith-1.5:35B` (or any installed model), then `/investigate logs`. This builds the same reports before requesting interpretation. Verify every model claim against the referenced records. The model can access the selected workspace, so scope it to a single case.

## Model connections

Use `/models` to select an installed model or `/add name:tag` to pull through Ollama. With the appropriate environment variable set before launch, enter `/cloud on`, one of these provider commands, then `/model exact-model-id`. Try `/models` if the provider implements discovery.

| Command | Key variable |
| --- | --- |
| /provider openai | OPENAI_API_KEY |
| /provider claude | ANTHROPIC_API_KEY |
| /provider gemini | GEMINI_API_KEY |
| /provider zen | OPENCODE_API_KEY |

These use Chat Completions compatibility. Native provider features, discovery, reasoning levels and tool use vary. OpenCode models must support the OpenAI Chat Completions route. Check the [current catalog](https://opencode.ai/docs/console/models/) for free model IDs and limits. Cloud providers receive prompts and tool outputs. Keep case data local unless you have permission to share it. Use `/cloud off` then `/models` to return to Ollama.

## Local MCP servers

Put a trusted server definition in `~/.bianka/mcp.json` (or the chosen state directory). Replace the example with your installed executable.

```json
{"mcpServers":{"local":{"command":"C:\\Tools\\example-server.exe","args":[]}}}
```

Select a local model with cloud disabled, then use these commands. Replace example_tool with a listed name.

```text
/profile coding
/mcp connect local
/mcp tools
/mcp allow example_tool
```

The model can now call mcp_example_tool repeatedly with its own arguments. Use `/mcp off` to disconnect. Grants expire on a new session or model switch. One stdio server at a time, up to 16 grants, 30 seconds per exchange, 32 KiB tool results. Reconnect to refresh discovery. No HTTP, OAuth, resources or prompt support. The server runs unsandboxed under your account, with a limited environment. Keep all programs and scripts outside the workspace. Review arguments, permissions and data handling before connecting. Only grant tools you trust to run unattended. A timeout does not prove that a call had no effect.

## Install on Windows, Linux or macOS

### Prebuilt executable (GitHub Releases)

Download the prebuilt CLI executable from the [GitHub Releases page](https://github.com/biancanik-art/Bianka/releases), extract it and run `bianka` (`bianka.exe` on Windows). No Rust toolchain is needed. Releases do not include KDFT. For E01 cases, optionally download `kdft` (`kdft.exe` on Windows) from the [KDFT releases page](https://github.com/biancanik-art/KDFT-DFIR/releases) and place it beside `bianka`, put it on `PATH`, or run `/kdft <absolute path>`. Then use `/dfir on` to activate the DFIR skills and forensic tools.

### Build from source

Install a current stable Rust toolchain from <https://rustup.rs/> and a native linker/compiler (on Windows MSVC, the Microsoft C++ build tools and Windows SDK; on macOS, Xcode Command Line Tools). A Rust version of at least 1.89 is declared; current Windows development testing used Rust 1.98.1. Start your existing Ollama service normally, then from the extracted `bianka` source directory:

```powershell
cargo install --path . --locked
bianka
```

This installs the executable in Cargo's bin directory (typically `%USERPROFILE%\.cargo\bin` on Windows). If PowerShell cannot find it, open a fresh shell and verify that the Cargo bin directory is on PATH. Alternatively:

```powershell
cargo build --release --locked
.\target\release\bianka.exe
```

On Linux/macOS, the equivalent executable is `./target/release/bianka`. Use `cargo test --locked --all-targets` to run the test suite. `scripts/build.ps1` and `scripts/build.sh` are optional wrappers. The GitHub CI matrix is included in source; it runs build, format, lint and tests on Windows, macOS and Linux when enabled on GitHub.

## Quick start on a cloud VM (local inference)

Bianka is a harness, not a model runtime. Install [Ollama](https://docs.ollama.com/) separately on the VM, start it there, and install Rust/Bianka from this source. Local inference needs sufficient VM RAM or GPU and disk for the selected model. The same commands work on Windows, Linux and macOS with appropriate shell syntax. Example on Linux, from the source checkout:

```bash
cargo install --path . --locked
mkdir -p ~/work
cd ~/work
bianka
```

The first run lists existing models. `/add <model:tag>` pulls a model through the VM's Ollama server after confirmation. Existing models do not need to be downloaded again. Do not copy model files from another machine unless you intentionally want to migrate them.

## Optional cloud inference

Local Ollama is the default. Cloud permission is never saved as an authorization; pass `--cloud` or type `/cloud on` for the current launch. Cloud providers may receive prompts, conversation history and evidence/tool results; only use data you are authorized to send. Local Ollama can have downstream connectivity outside Bianka's control. For strict offline use disable cloud features in Ollama and enforce egress controls on the host. Model-tag checks alone cannot prove a server is offline.

### Ollama-hosted cloud (through existing local Ollama)

```powershell
ollama signin
bianka --cloud --model gemma4:cloud
```

Use a model actually available to your Ollama account. `/cloud on` then `/model gemma4:cloud` also works; no local weights are pulled for explicitly named cloud models. This route uses the local Ollama server and its authentication. See [Ollama cloud models](https://docs.ollama.com/cloud/models).

### OpenAI-compatible hosted API (no Ollama required)

For custom hosts set `BIANKA_API_KEY` in your process environment using your provider's key. Never put keys in command-line arguments, prompts, files tracked by Git, or chat. Example, after securely setting the environment variable:

```powershell
bianka --cloud --backend openai --endpoint 'https://your-provider.example/v1' --model 'your-model-id'
```

Replace the URL and model identifier with the actual provider values. Bianka uses the endpoint's `chat/completions` and optionally `models` routes. It supports non-streaming standard Chat Completions messages, tool-call IDs, usage counts, and the optional JSON compatibility protocol; not every API supports every feature. `/provider openai https://your-provider.example/v1` switches backend after `/cloud on`; `/provider ollama` returns to the local server. Direct endpoints use HTTPS with no redirects; loopback HTTP is supported for testing. The provider key is read from the environment, not persisted in Bianka config/checkpoints. The Ollama context-size setting is not sent to OpenAI-compatible endpoints because there is no portable equivalent.

## Unattended mode

Read-only DFIR and general tools already run without per-call confirmation. In a **trusted coding workspace**, enable a single permission grant:

```text
/profile coding
/auto on
```

Or launch from the trusted workspace with `bianka --auto`. Auto authorizes hash-guarded file edits, exact-block edits, directory creation, fixed `run_task` recipes, and allowlisted native `run_process` calls. Ask mode exposes the same capabilities but pauses before every mutating tool. Auto mode grants no MCP access. Cargo fixed tasks use `--offline --locked`; dependencies must already be cached. Builds/tests can execute project code with the account's privileges; this is **not an OS sandbox**. The process environment omits arbitrary inherited variables (including API keys), and output/time are bounded. `/auto off` revokes writes/tasks; switching workspace/profile also revokes them. Auto mode raises the interactive turn budget to at least 100. All sessions retain durable checkpoints. Explicit authorization is required to resume auto/cloud sessions. DFIR always stays read-only.

For noninteractive work on a Linux VM, keep the command running in a terminal multiplexer such as `tmux`, or a supervised job. For example, from a trusted source folder:

```bash
bianka run --profile coding --auto --model YOUR_INSTALLED_MODEL --max-turns 100 --prompt 'Inspect the project and run its tests.'
```

This runs without per-call approvals; replace the tag and task. Do not disconnect an unsupervised SSH process and assume it will stay alive. No cloud VM is created or managed by Bianka itself.

## Zero-argument launch and reasoning menu

Run `bianka` from any work folder. Existing model selection and per-model reasoning preferences are remembered. On a first launch from your home/drive root that would encompass private session state, Bianka creates a dedicated `BiankaWorkspace` folder under your home directory (or reuses the previously selected safe workspace). Change directories inside Bianka with `/workspace <path>`. Explicit invalid workspace overrides still require correction.

```text
bianka
model > 1 high
bianka > /reasoning
reasoning > 5
bianka > hello
```

The numbered reasoning menu is `0 default`, `1 off`, `2 low`, `3 medium`, `4 high`, `5 xhigh`, `6 max`. `/reasoning high` changes the current model directly. `/model 1 high` and `/add gemma4:12b medium` combine model selection with effort; `/add` alone prompts for the model tag and optional effort. Download confirmation still protects disk space. No launch arguments are required. The chosen effort is saved per backend, endpoint and model; changing it in an active conversation preserves its history and updates the checkpoint. Scripted runs may optionally use `--reasoning high`; resume/continue preserve prior settings unless explicitly overridden.

Reasoning controls are model-dependent. Bianka queries Ollama `/api/show` only for an explicitly selected non-default effort, caches that model's discovered metadata in-process and sends only supported named levels, or a supported on/off value. An above-ceiling effort maps to the highest available level; unsupported or undiscoverable controls are omitted, using the model's default. Older Ollama versions that explicitly report a thinking capability without values get the generic boolean control. OpenAI-compatible endpoints receive the exact `reasoning_effort` requested (`off` sends `none`), except `default` omits it. An API may reject an unsupported value; change to `/reasoning default` then `/resume`. Bianka shows the actual request value and records it in the model-response journal; it cannot guarantee model behavior or impose extra thinking on a non-reasoning model. Reasoning effort is separate from `/context`, which controls the Ollama context window, and `/turns`, which controls the harness turn budget. See [Ollama thinking controls](https://docs.ollama.com/capabilities/thinking) and [Chat Completions API](https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create).

## Waiting-time ASCII art

Bianka displays small, original ASCII art during longer model requests in an interactive terminal. The first frame appears after three seconds; supported ANSI terminals show the drawing and waiting indicator in fuchsia (RGB #FF00FF on recognized truecolor terminals, bright magenta otherwise), animate each drawing in place every 300 milliseconds, switch to a different scene about every 8.4 seconds, and clear the whole animation before the reply. Each of the 42 scenes has moving poses and a rotating ASCII activity indicator; the animation produces no extra scrollback in supported terminals. Foreground color resets after every line. Set the NO_COLOR environment variable to disable color. Windows console hosts (including classic PowerShell) detect and enable virtual-terminal processing directly, then restore the original console mode. If the Windows console rejects ANSI, Bianka uses the native console bright-magenta palette for the static drawing and waiting status and restores the original attributes. Unknown or narrow terminals print one static drawing; narrow ANSI terminals still use color. Redirected streams, scripted mode, model listing and downloads keep their regular plain-text progress. The artwork is UI only: it is never sent to the model, persisted in a session, or included in evidence journals.

```text
/art auto       Seasonal mix (default; local computer calendar)
/art random     All 42 drawings, random without immediate repeats
/art christmas  Christmas trees, Santa, gifts, reindeer and stockings
/art new-year   Fireworks and midnight
/art spring     Flowers, butterflies and seedlings
/art animals    Cats, foxes, rabbits, owls, snails and more
/art life       Hearts, coffee, books, robots and music symbols
/art earth      Earth, forests, mountains and waterfalls
/art space      Rockets, planets, satellites, moons and galaxies
/art off        Plain wait messages
```

Other themes: `winter`, `summer`, `autumn`. `/art` shows the current theme and choices. The selection is saved in configuration. Auto uses the Northern Hemisphere calendar and mixes in year-round drawings; late December and early January favor Christmas, New Year and winter. Art reports elapsed time waiting for the API, not proof that the model is actively reasoning (it may be loading or otherwise waiting).

## Interactive use

Run `bianka` from the directory you want to inspect. On first startup, choose the number or name of a locally installed Ollama model. Bianka remembers your selection for subsequent launches. If no model is installed, use `/add <tag>` to request a pull through Ollama; downloading requires your confirmation. Type normal messages to chat and use the registered tools without extra CLI arguments.

```text
Bianka 0.4.3  |  local model workspace
Installed models:
    1. your-local-model:tag
model > 1
bianka > Hello
bianka > Search these logs for failed password events.
bianka > /tools
bianka > /exit
```

This illustration is not captured output from a real model. Model names are discovered at startup through the local server.

| Interactive command | Function |
|---|---|
| `Tab`, `Up`, `Down` | Complete slash commands/common options and recall input from the current launch. Interactive input is cream-yellow; redirected/piped input remains plain. |
| `/models` | Refresh models, show sizes if reported, and enter number/name selection. |
| `/cloud on`, `/cloud off` | Grant/revoke cloud permission during this launch. |
| `/provider ollama`, `/provider openai URL` | Switch inference backend. |
| `/permissions read-only`, `/permissions ask`, `/permissions auto` | Revoke coding mutations, approve each one, or run unattended. |
| `/approve`, `/deny [reason]` | Resolve one pending write/process request in ask mode. |
| `/auto on`, `/auto off` | Shortcut for auto/read-only permissions. |
| `/dfir on`, `/dfir off`, `/dfir skills` | Activate/deactivate or list the bundled security skill pack. DFIR always revokes writes and process execution. `/profile dfir` activates the same pack. |
| `/dfiir tools` | List unified read-only disk, partition and log commands. |
| `/dfiir partitions <image>` | Read a RAW/E01 partition layout through KDFT or mmls. |
| `/dfiir disk <raw> [offset] [bytes]` | Read an exact bounded RAW byte window with hex, ASCII and SHA-256. |
| `/dfiir log <file>`, `/dfiir logs <path>` | Preview one structured log or build a local multi-source report/timeline. |
| `/turns 100` | Configure per-run model turn budget. |
| `/model` or `/model 1 high` | Select model by number or exact tag, optionally with reasoning effort; remembered. |
| `/reasoning` or `/reasoning high` | Menu/direct reasoning selection for the current model; saved per model. |
| `/art random`, `/art off` | Choose waiting-time artwork theme or disable; saved. |
| `/add` or `/add <tag> [effort]` | Prompt for a tag or select an installed model; ask before pulling new local weights. |
| `/tools` | List enabled tools and the active protocol. |
| `/protocol auto` | Try native tool calling and automatically adapt if the server explicitly rejects tools. Default. |
| `/protocol text` | Force Bianka's JSON compatibility protocol. |
| `/protocol native` | Force Ollama native tool calling. |
| `/protocol off` | Plain chat, all tools disabled. |
| `/workspace <path>` | Select the directory tools can access. Defaults to your current working directory at startup; not saved across launches. |
| `/profile general`, `/profile dfir`, `/profile coding` | Choose a built-in skill profile. |
| `/write on`, `/write off` | Authorize/revoke file edits in coding mode. Writes are never enabled by default on new launches. |
| `/context 163840` or `/context default` | Request a specific context size, or use Ollama's default; actual capacity depends on model and hardware. |
| `/timeout <seconds>` | Adjust request timeout. |
| `/history <bytes>` | Adjust the guard on serialized conversation bytes (not tokens). |
| `/new` | Start a new conversation and preserve the previous checkpoint. |
| `/sessions` | List saved conversations. |
| `/resume [UUID]` | Resume a paused session or reopen a completed one. |
| `/status` | Show current workspace, model, profile, protocol and context. |
| `/paste` | Enter a multiline prompt, ending with `/end` on its own line. |
| `/help`, `/exit` | Show commands or exit. |

Changing model, workspace, profile, protocol or write permission opens a fresh conversation rather than silently mixing histories or widening the scope of an existing task. The previous session remains saved. Use `/resume` to explicitly reopen it. The model, profile, protocol and limits are saved in `~/.bianka/config.json`; session data goes in `~/.bianka/sessions/`. The previous workspace is remembered only as a fallback when launching from an ancestor of the state folder. Write, auto and cloud permissions are not saved as startup defaults. A selected session retains its own settings. The state directory must remain outside the selected workspace. If launching from your home/drive root encompasses the state folder, choose a narrower workspace when prompted or use a state directory on a separate volume.

For one-off interactive overrides:

```powershell
bianka --workspace 'C:\cases\contoso' --model '<installed-model-tag>'
```

## Models without native tools

Some models, including an Ornith build reported by the user, reject a native `tools` array with HTTP 400 `does not support tools`. No change to Ollama is required.

In `auto` mode, Bianka initially requests native tool calling. On a specifically recognized HTTP 400 tool-unsupported error, it switches that model to a JSON compatibility protocol for the current process. The model receives registered tool schemas and a strict response envelope through ordinary chat/JSON mode (`format: "json"`); it does not receive a native `tools` field or `tool` role messages. Bianka converts validated calls into the same canonical internal tools used for native function calls, executes them through the Rust permission checks, and passes the results as clearly marked untrusted data. Canonical session records are retained. The model never gets to execute arbitrary code just by printing a string. Malformed/partial envelopes are rejected and the session pauses; `/resume` retries without silently executing invalid calls.

The compatibility protocol depends on the local model following the envelope and the server supporting JSON mode. It is not equivalent to adding native tool-call training to a model. The real Ornith model has not yet been tested with this version; the exact reported 400 scenario and follow-up tool execution were tested with a mock Ollama HTTP server. Force `/protocol text` to skip the initial native probe; use `/protocol off` for plain chat if a particular model does not follow the JSON protocol.

API documentation: <https://docs.ollama.com/api/chat>, <https://docs.ollama.com/capabilities/tool-calling>, <https://docs.ollama.com/capabilities/structured-outputs>.

## Built-in tools

| Tool | Behavior |
|---|---|
| `list_files` | Recursively lists regular files, sizes and UTC filesystem mtimes. |
| `read_file` | Bounded, 1-based text line view, including `.gz` decompression. |
| `search_text` | Recursive literal/Rust regex search in UTF-8 logs and `.gz`; matches, relative paths, lines, byte offsets and coverage counters. |
| `sha256_file` | Streams SHA-256 over exact on-disk bytes. |
| `file_info` | Returns bounded metadata for one regular file or directory. |
| `write_file` | Only in coding mode with explicit write permission; creates or hash-guarded replaces a UTF-8 file. |
| `replace_text` | Exact-block, SHA-256-guarded edit for an existing UTF-8 file. |
| `create_directory` | Creates one contained directory whose parent already exists. |
| `run_process` | Ask/auto coding only. Runs allowlisted native developer tools with bounded output and a reduced environment. |
| `run_task` | Ask/auto coding only; fixed git status/diff and offline Cargo check/test recipes. |
| `read_disk` | DFIR-only bounded RAW/DD/IMG byte read; returns exact hex, ASCII and SHA-256. |

Search defaults: 40 returned matches, 10,000 selected files and 512 MiB of decompressed bytes per call; `count_all: true` continues scanning after the return cap. Maximums: 100 returned matches, 100,000 selected files and 8 GiB scanned per call. Counts matching **lines**, not total occurrences. Invalid UTF-8, partial lines and lines longer than 64 KiB are explicitly skipped. Results expose coverage, truncation, errors and stop reasons. Snippets show at most 1,024 characters near the first match; independently inspect the full source record. The example evidence directory is synthetic. No real case data is included.

DFIR and general profiles are read-only. Filesystem tools refuse absolute paths, `..`, symlinks/reparse points and special files, and check canonical containment. They are **not a kernel sandbox**; they assume no concurrent hostile mutation of the workspace. On Windows reparse-point behavior is not yet verified by a Windows execution test. Reads may update access metadata: use a copy or read-only evidence mount. Tool outputs may contain prompt injection; decisions and permission checks are enforced outside the model. External MCP access requires a separate explicit grant in local coding mode.

## Offline DFIR artifact tools

Start Bianka in the evidence directory, select a local model and enter `/profile dfir`. The seven additional tools are registered automatically; use `/tools` to see them. They parse locally in Rust rather than asking the model to invent or reproduce parser code.

| Tool | Scope |
|---|---|
| `parse_evtx` | Offline Windows EVTX records, record ID, UTC record-header time and structured event fields with checksum validation ([evtx](https://crates.io/crates/evtx)). |
| `parse_registry` | Offline registry hive keys/values, last-write time, key/value offsets; optional explicitly supplied LOG1/LOG2 and deleted-key recovery ([notatin](https://crates.io/crates/notatin)). |
| `parse_mft` | Extracted NTFS FILE records, update sequence validation, SI/FN MACB timestamps, filenames and parent references, allocation flags and data-stream metadata. |
| `parse_usn` | Extracted USN journal V2/V3/V4 records, references/IDs, reasons, timestamps for V2/V3 and extents for V4. |
| `parse_log` | CSV, JSONL/NDJSON, text and gzip logs, structured or explicitly recognized timestamps. |
| `normalize_timestamp` | RFC3339/ISO-style, FILETIME, explicitly specified Unix units, syslog with explicit year and offset; no guessed zone. |
| `build_timeline` | Recursive discovery or explicit source list, literal IOC and inclusive UTC time filters, external merge-sort, CSV/JSONL output, undated JSONL and coverage manifest with SHA-256. |

Examples of prompts, after selecting the evidence workspace:

- "Parse the EVTX files and search for failed logons. Cite original record IDs and coverage."
- "Build a master UTC timeline of the extracted artifacts. Preserve undated records separately, give the output paths and report all parsing gaps."

For repeatable non-model operation, call the same tools with structured arguments, e.g.:

```bash
bianka tool --workspace /cases/contoso parse_evtx --args '{"source":{"path":"Security.evtx"},"limit":20}'
bianka tool --workspace /cases/contoso parse_mft --args '{"source":{"path":"$MFT","record_size":1024},"limit":20}'
bianka tool --workspace /cases/contoso build_timeline --args '{"sources":[{"path":"."}],"from":"2026-11-22T17:15:00Z","to":"2026-11-22T17:20:00Z"}'
```

All input paths are workspace-relative. Previews default to 40 returned rows and 100,000 scanned records; page with `start_event`, raise `max_scan_records` (maximum 20 million), or export a timeline. Timeline outputs are saved only in a unique directory outside the evidence workspace, under the private harness state directory (under the session for interactive calls). Open `coverage.json` before using the exported counts. `timeline.jsonl` is the authoritative structured export; `timeline.csv` is spreadsheet-friendly, with formula-like strings escaped. `undated.jsonl` preserves matching rows whose timestamps cannot be established even when a time window is selected. Export does not modify inputs.

Limits: recognized-name discovery is not forensic acquisition. Unsupported names, duplicate inputs, skipped links, malformed records, truncation and caps affect coverage. Explicitly specify source format for unfamiliar names; supply `timestamp_field`, `timestamp_format`, `utc_offset` and `year` where needed. No timezone/DST or missing year guessing. Registry hives plus logs and CSV inputs are bounded to 256 MiB (CSV decompressed limit also 256 MiB); other sources to 8 GiB, text records 64 KiB, details 32 KiB before preview truncation. Large timelines need free disk space. These limits can make coverage incomplete. Use extracted artifacts, not mounted raw devices or whole disk images. No NTFS attribute-list resolution, full path reconstruction, data recovery or $LogFile parser; V4 USN lacks a timestamp/filename. Registry recovery is library-assisted, not guaranteed complete. No direct XLSX export. No positive real-world evidence validation or Windows/macOS execution test has been done in this environment.

## Scripted CLI (optional)

The interactive launcher is the default. These commands remain for scripting, repeatability and troubleshooting:

```powershell
bianka models
bianka run --model '<installed-model-tag>' --workspace 'C:\cases\contoso' --profile dfir --prompt 'Find authentication failures; cite evidence and incomplete coverage.'
bianka run --model '<installed-model-tag>' --prompt 'hello' --no-tools
bianka run --model '<installed-model-tag>' --tool-mode text --prompt 'List files.'
bianka sessions
bianka show <SESSION-UUID>
bianka resume <SESSION-UUID>
bianka continue <SESSION-UUID> --prompt 'Correlate the other logs.'
bianka events <SESSION-UUID>
bianka tool --workspace 'C:\cases\contoso' search_text --args '{"query":"failed password","case_sensitive":false,"count_all":true}'
```

Replace placeholders with actual values. Use PowerShell 7.3+ standard native argument passing for inline JSON; on older shells JSON quoting varies. The direct `tool` command is always read-only. `run` defaults the workspace to the current directory and allows `--prompt-file` instead of `--prompt`. `--num-ctx`, `--timeout-secs`, `--retries`, `--history-bytes`, `--max-turns` and `--skill` are available for explicit scripted overrides. `--state-dir` is global; use the same path for subsequent sessions. To recover a 0.1.0 KHarness checkpoint without modifying it manually, use `bianka --state-dir "$HOME\.kharness"` and `/resume <UUID>`, or the scripted `resume`. New sessions default to `.bianka`; old settings without a tool mode default to `auto`.

## Persistence and local-data policy

Per-session `session.json` contains exact canonical messages and tool results, persisted settings, pending calls, status and cumulative server-reported usage. `events.jsonl` is a supplemental UTC journal of requests, tool arguments/results, errors, pause and completion. Exclusive session locks reject simultaneous writers. A started operation whose outcome is unknown after interruption is not replayed; verify state before retrying. Sudden power loss or abrupt interruption may affect the journal tail. Journal is not signed/tamper-evident. Both files may contain sensitive evidence; use encrypted storage and suitable ACLs. Unix state directories/files are private by default; Windows uses inherited ACLs.

By default the HTTP client connects only to explicit loopback Ollama origins (`http://127.0.0.1` or `http://[::1]`) and rejects obvious cloud-model tags. With explicit cloud authorization it permits cloud tags and HTTPS OpenAI-compatible endpoints. Proxies and redirects remain disabled. The local Ollama process can still have downstream connectivity; for sensitive investigations use an installed local model, disable cloud features by your own Ollama configuration if appropriate (see <https://docs.ollama.com/faq>), and enforce OS-level egress restrictions. Bianka does not modify the server. `/add` is a user-initiated network/download operation, not a model tool. No file contents or chat prompts are included in pull requests.

Timeouts, heartbeat and retries help recover API failures. No history is silently removed by Bianka; the history byte guard pauses an oversized session. Ollama can still enforce/truncate its own context limit. The current CLI uses complete responses, not token streaming. Bianka does not validate the truth of a model's conclusions; independent forensic verification is required.

## Verification

See `TEST_RESULTS.md` for actual unit, mock HTTP and synthetic evidence tests. No real Ollama model ran in the development environment. The source is built and tested on Linux with synthetic HTTP fixtures; Windows/macOS execution and real cloud/local model inference remain for CI or target-machine testing.


## Partition layouts and stalled local requests (0.4.4)

Assistant content is bright cyan in interactive terminals (including Windows
PowerShell); waiting art remains fuchsia. Redirected output stays plain.
Set NO_COLOR to a nonempty value to disable both colors.

As an alternative to KDFT, the read-only `partition_table` tool can use a trusted
Sleuth Kit `mmls` executable, with EWF support for E01. Download Sleuth Kit from
https://www.sleuthkit.org/sleuthkit/download.php and confirm `mmls -i list` lists
EWF support. Set BIANKA_MMLS outside Bianka before starting it; for example, if
the installed executable is already on PowerShell's PATH:

```powershell
$env:BIANKA_MMLS = (Get-Command mmls.exe -ErrorAction Stop).Source
bianka
```

Select the evidence directory via `/workspace`, and ask for the partition
table of the first E01 segment or a single RAW/DD/IMG file. Bianka checks
for gaps among present E01 through E99 files, refuses unsafe paths, uses
fixed read-only arguments, and limits process time and output. It does not
verify the complete EWF segment count, acquisition hashes, or filesystem
content. EWF names beyond E99 and other disk formats need separate handling.
Ordinary text reads/searches refuse recognized disk-image extensions;
acquisition notes such as disk.E01.txt remain readable.

A timed-out model inference is paused without immediately retrying the same
request. Check `ollama ps` and Ollama's server log first. On Windows:

```powershell
Get-Content "$env:LOCALAPPDATA\Ollama\server.log" -Tail 30
```

In Bianka, `/status` displays the configured request timeout; `/timeout 1800`
changes it to 30 minutes. Use `/resume` only if you intend to continue the
same saved request. For a fresh focused request, use `/new`; this preserves
the old session. An existing session that already contains binary tool output
is not automatically rewritten.
