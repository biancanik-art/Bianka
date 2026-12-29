//! Permission-gated native project processes. This deliberately exposes no
//! arbitrary shell string: programs are allowlisted, interpreters must run a
//! workspace script, direct network subcommands are rejected, and the child
//! receives a small environment. Project code is still not an OS sandbox.
use crate::tasks::{collect, executable};
use crate::tools::Workspace;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Component, Path},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

pub fn definition() -> Value {
    json!({"type":"function","function":{"name":"run_process","description":"Run an allowlisted native development process in the coding workspace. PowerShell, Bash, Python and Node must execute a workspace-relative script; inline code and direct network/package publishing commands are rejected. Requires operator approval or auto mode. Project code is not an OS sandbox.","parameters":{"type":"object","required":["program"],"additionalProperties":false,"properties":{"program":{"type":"string","description":"Allowlisted executable name such as git, cargo, powershell, pwsh, bash, python, node, dotnet, go, cmake or ctest"},"args":{"type":"array","items":{"type":"string"},"maxItems":64},"cwd":{"type":"string","description":"Workspace-relative directory, default '.'"},"timeout_seconds":{"type":"integer","minimum":1,"maximum":900}}}}})
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProcessArgs {
    program: String,
    #[serde(default)]
    args: Vec<String>,
    cwd: Option<String>,
    timeout_seconds: Option<u64>,
}

fn normalized_program(value: &str) -> Result<String> {
    ensure!(
        !value.is_empty()
            && value.len() <= 32
            && value
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.')),
        "program must be a short executable name, not a path"
    );
    let value = value
        .strip_suffix(".exe")
        .unwrap_or(value)
        .to_ascii_lowercase();
    ensure!(
        matches!(
            value.as_str(),
            "git"
                | "cargo"
                | "rustc"
                | "powershell"
                | "pwsh"
                | "bash"
                | "sh"
                | "python"
                | "python3"
                | "py"
                | "pytest"
                | "node"
                | "dotnet"
                | "go"
                | "java"
                | "javac"
                | "cmake"
                | "ctest"
                | "ninja"
                | "make"
        ),
        "program is not in Bianka's native development allowlist"
    );
    Ok(value)
}

fn unsafe_argument(value: &str) -> bool {
    value.is_empty()
        || value.contains(['\0', '\n', '\r'])
        || value.contains("://")
        || value.starts_with(r"\\")
        || value.contains("../")
        || value.contains(r"..\")
        || Path::new(value).is_absolute()
        || Path::new(value).components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
}

fn first_word(args: &[String]) -> Option<&str> {
    args.iter()
        .find(|arg| !arg.starts_with('-'))
        .map(String::as_str)
}

fn script_path<'a>(workspace: &Workspace, program: &str, args: &'a [String]) -> Result<&'a str> {
    let script = match program {
        "powershell" | "pwsh" => {
            let position = args
                .iter()
                .position(|a| a.eq_ignore_ascii_case("-file"))
                .context("PowerShell requires -File with a workspace-relative .ps1 script")?;
            ensure!(position + 1 < args.len(), "missing PowerShell script path");
            ensure!(
                args[..position].iter().all(|a| matches!(
                    a.to_ascii_lowercase().as_str(),
                    "-noprofile" | "-noninteractive" | "-nologo" | "-executionpolicy" | "bypass"
                )),
                "unsupported PowerShell option; inline commands are not allowed"
            );
            args[position + 1].as_str()
        }
        "bash" | "sh" => {
            ensure!(
                !args.iter().any(|a| a == "-c" || a == "--command"),
                "inline shell commands are not allowed; write a workspace script first"
            );
            first_word(args).context("shell requires a workspace-relative script")?
        }
        "python" | "python3" | "py" => {
            ensure!(
                !args.iter().any(|a| matches!(a.as_str(), "-c" | "-m")),
                "inline Python and module launch are not allowed"
            );
            first_word(args).context("Python requires a workspace-relative script")?
        }
        "node" => {
            ensure!(
                !args
                    .iter()
                    .any(|a| matches!(a.as_str(), "-e" | "--eval" | "-p" | "--print")),
                "inline Node.js code is not allowed"
            );
            first_word(args).context("Node.js requires a workspace-relative script")?
        }
        _ => return Ok(""),
    };
    ensure!(
        !unsafe_argument(script),
        "script path escapes the workspace"
    );
    let path = workspace.regular(script)?;
    let expected = match program {
        "powershell" | "pwsh" => &["ps1"][..],
        "bash" | "sh" => &["sh", "bash"][..],
        "python" | "python3" | "py" => &["py"][..],
        "node" => &["js", "mjs", "cjs"][..],
        _ => &[][..],
    };
    ensure!(
        path.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| expected.iter().any(|x| e.eq_ignore_ascii_case(x))),
        "script extension does not match the selected interpreter"
    );
    let metadata = fs::metadata(&path)?;
    ensure!(metadata.len() <= 256 * 1024, "script exceeds 256 KiB");
    let content = fs::read_to_string(&path).context("script must be UTF-8 text")?;
    let lower = content.to_ascii_lowercase();
    let blocked = [
        "invoke-webrequest",
        "invoke-restmethod",
        "start-bitstransfer",
        "downloadstring",
        "system.net.webclient",
        "curl ",
        "wget ",
        "git push",
        "git fetch",
        "git pull",
        "$env:userprofile",
        "$env:home",
        "/etc/",
        "/proc/",
        r"c:\users\",
        r"c:\windows\",
        "../",
        r"..\",
    ];
    ensure!(
        !blocked.iter().any(|needle| lower.contains(needle)),
        "script contains a blocked network or out-of-workspace construct"
    );
    Ok(script)
}

fn validate(program: &str, args: &[String], workspace: &Workspace) -> Result<()> {
    ensure!(args.len() <= 64, "at most 64 arguments are allowed");
    ensure!(
        args.iter().map(String::len).sum::<usize>() <= 16_384,
        "arguments exceed 16 KiB"
    );
    ensure!(
        args.iter().all(|a| !unsafe_argument(a)),
        "arguments may not contain URLs, absolute paths, parent traversal or control characters"
    );
    let lower: Vec<String> = args.iter().map(|arg| arg.to_ascii_lowercase()).collect();
    let contains = |blocked: &[&str]| lower.iter().any(|arg| blocked.contains(&arg.as_str()));
    match program {
        "git" => ensure!(
            !contains(&[
                "clone",
                "fetch",
                "pull",
                "push",
                "ls-remote",
                "submodule",
                "credential",
                "send-pack",
                "receive-pack",
                "http-fetch",
                "http-push",
                "svn",
            ]) && !lower.iter().any(|arg| arg.starts_with("--remote")),
            "direct Git network or credential operations are blocked"
        ),
        "cargo" => ensure!(
            !contains(&[
                "install", "search", "login", "logout", "publish", "yank", "owner",
            ]),
            "Cargo registry/account operations are blocked"
        ),
        "go" => ensure!(
            !contains(&["get", "install", "download"]),
            "Go dependency download/install operations are blocked"
        ),
        "dotnet" => ensure!(
            !contains(&["restore", "add", "nuget", "tool", "workload"]),
            "dotnet package/tool operations are blocked"
        ),
        _ => {}
    }
    let _ = script_path(workspace, program, args)?;
    Ok(())
}

fn read_output(receiver: mpsc::Receiver<(String, bool)>) -> (String, bool) {
    receiver
        .recv_timeout(Duration::from_secs(2))
        .unwrap_or_else(|_| {
            (
                "Output pipe did not close; a descendant may still be running".into(),
                true,
            )
        })
}

fn run(root: &Path, args: &Value) -> Result<Value> {
    let args: ProcessArgs =
        serde_json::from_value(args.clone()).context("invalid run_process arguments")?;
    let program = normalized_program(&args.program)?;
    let workspace = Workspace::new(root, false)?;
    validate(&program, &args.args, &workspace)?;
    let timeout = Duration::from_secs(args.timeout_seconds.unwrap_or(300));
    ensure!(
        (Duration::from_secs(1)..=Duration::from_secs(900)).contains(&timeout),
        "timeout_seconds must be 1..900"
    );
    let cwd = workspace.resolve(args.cwd.as_deref().unwrap_or("."), false)?;
    ensure!(cwd.is_dir(), "cwd must be a workspace directory");
    let exe = executable(&program, root)?;
    let mut command = Command::new(&exe);
    command
        .args(&args.args)
        .current_dir(&cwd)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for key in [
        "PATH",
        "HOME",
        "USERPROFILE",
        "SystemRoot",
        "WINDIR",
        "TEMP",
        "TMP",
        "TMPDIR",
        "CARGO_HOME",
        "RUSTUP_HOME",
        "RUSTUP_TOOLCHAIN",
        "LD_LIBRARY_PATH",
        "LIB",
        "INCLUDE",
        "LIBPATH",
        "PATHEXT",
    ] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    command
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("CARGO_NET_OFFLINE", "true")
        .env("PIP_NO_INDEX", "1")
        .env("GOPROXY", "off")
        .env("GOSUMDB", "off")
        .env("NUGET_XMLDOC_MODE", "skip")
        .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
        .env("POWERSHELL_TELEMETRY_OPTOUT", "1");
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("launch native process {program}"))?;
    let pid = child.id();
    let stdout = collect(child.stdout.take().context("missing stdout")?);
    let stderr = collect(child.stderr.take().context("missing stderr")?);
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break Some(status);
        }
        if start.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        thread::sleep(Duration::from_millis(50));
    };
    let (out, trunc_out) = read_output(stdout);
    let (err, trunc_err) = read_output(stderr);
    Ok(json!({
        "ok":status.is_some_and(|s|s.success()),
        "program":program,
        "args":args.args,
        "cwd":workspace.relative(&cwd),
        "pid":pid,
        "exit_code":status.and_then(|s|s.code()),
        "timed_out":status.is_none(),
        "stdout":out,
        "stderr":err,
        "output_truncated":trunc_out||trunc_err,
        "elapsed_ms":start.elapsed().as_millis() as u64,
        "note":"Permission-gated native process with a reduced environment and direct network subcommands blocked. This is not an OS sandbox; project code can access resources available to the account. Timeout terminates the direct child; descendants may remain."
    }))
}

pub fn execute(root: &Path, args: &Value) -> Value {
    run(root, args).unwrap_or_else(|e| json!({"ok":false,"error":format!("{e:#}")}))
}

pub fn codex(root: &Path, arg: &str, authorized: bool, local: Option<&str>) -> Result<()> {
    let path = executable("codex", root).context("Install the native Codex CLI on PATH")?;
    let mut child = Command::new(&path);
    child
        .env_remove("OPENAI_API_KEY")
        .env_remove("CODEX_API_KEY");
    match arg {
        "login" | "status" => {
            child.current_dir(path.parent().unwrap()).arg("login");
            if arg == "status" {
                child.arg("status");
            }
        }
        prompt => {
            ensure!(
                authorized,
                "use /profile coding and /auto on, then /codex local or enable /cloud on for hosted Codex"
            );
            child.current_dir(root).args([
                "--sandbox",
                "workspace-write",
                "--ask-for-approval",
                "never",
            ]);
            if let Some(model) = local {
                crate::provider::validate_model_access(model, false)?;
                child.env("OLLAMA_HOST", "http://127.0.0.1:11434");
                child.args(["--oss", "--local-provider", "ollama", "--model", model]);
            } else if !prompt.is_empty() {
                child.arg("--").arg(prompt);
            }
        }
    }
    let status = child.status()?;
    ensure!(status.success(), "Codex exited with {status}");
    Ok(())
}

/// Hands off to the official Claude Code CLI (signed in with the user's own subscription).
/// Claude Code asks for permission interactively; Bianka does not bypass its prompts.
pub fn claude(root: &Path, arg: &str, authorized: bool) -> Result<()> {
    let path = executable("claude", root).context("Install the native Claude Code CLI on PATH")?;
    let mut child = Command::new(&path);
    child
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("ANTHROPIC_AUTH_TOKEN");
    match arg {
        "login" | "status" => {
            child
                .current_dir(path.parent().unwrap())
                .args(["auth", arg]);
        }
        prompt => {
            ensure!(
                authorized,
                "use /profile coding and /cloud on first: Claude Code sends your prompts and files to Anthropic"
            );
            child.current_dir(root);
            if !prompt.is_empty() {
                child.arg("--").arg(prompt);
            }
        }
    }
    let status = child.status()?;
    ensure!(status.success(), "Claude Code exited with {status}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn native_policy_rejects_inline_code_network_and_path_escape() {
        let temp = tempdir().unwrap();
        fs::write(temp.path().join("safe.ps1"), "Write-Output 'safe'\n").unwrap();
        let workspace = Workspace::new(temp.path(), false).unwrap();
        assert!(
            validate(
                "powershell",
                &["-Command".into(), "Write-Output bad".into()],
                &workspace
            )
            .is_err()
        );
        assert!(
            validate(
                "git",
                &["-c".into(), "x=y".into(), "push".into()],
                &workspace
            )
            .is_err()
        );
        assert!(validate("cargo", &["install".into(), "anything".into()], &workspace).is_err());
        assert!(
            validate(
                "powershell",
                &["-File".into(), "../outside.ps1".into()],
                &workspace
            )
            .is_err()
        );
    }
}
