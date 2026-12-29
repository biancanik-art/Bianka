//! Explicitly authorized, fixed coding recipes (not an arbitrary shell).
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
const CAP: usize = 16 * 1024;
const TIMEOUT: Duration = Duration::from_secs(300);

pub fn definition() -> Value {
    json!({"type":"function","function":{"name":"run_task","description":"Run a fixed trusted coding task without a shell or approval prompt. Only git_status, git_diff, cargo_check, cargo_test are available. Cargo may execute project code; requires a trusted coding workspace.","parameters":{"type":"object","required":["task"],"additionalProperties":false,"properties":{"task":{"type":"string","enum":["git_status","git_diff","cargo_check","cargo_test"]}}}}})
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    task: String,
}
fn recipe(task: &str) -> Result<(&'static str, &'static [&'static str])> {
    match task {
        "git_status" => Ok((
            "git",
            &[
                "--no-pager",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.hooksPath=/dev/null",
                "status",
                "--short",
            ],
        )),
        "git_diff" => Ok((
            "git",
            &[
                "--no-pager",
                "-c",
                "core.fsmonitor=false",
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--stat",
            ],
        )),
        "cargo_check" => Ok(("cargo", &["check", "--offline", "--locked"])),
        "cargo_test" => Ok(("cargo", &["test", "--offline", "--locked"])),
        _ => bail!("task is not allowlisted"),
    }
}
pub(crate) fn executable(name: &str, workspace: &Path) -> Result<PathBuf> {
    let path = std::env::var_os("PATH").context("PATH unavailable")?;
    for dir in std::env::split_paths(&path) {
        if !dir.is_absolute() {
            continue;
        }
        let file = dir.join(if cfg!(windows) {
            format!("{name}.exe")
        } else {
            name.into()
        });
        if let Ok(canonical) = file.canonicalize()
            && canonical.is_file()
            && !canonical.starts_with(workspace)
        {
            return Ok(file);
        }
    }
    bail!("trusted executable {name} not found on PATH outside workspace")
}
pub(crate) fn collect(mut input: impl Read + Send + 'static) -> mpsc::Receiver<(String, bool)> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let mut buf = [0; 8192];
        let mut truncated = false;
        loop {
            match input.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    let take = n.min(CAP.saturating_sub(bytes.len()));
                    bytes.extend_from_slice(&buf[..take]);
                    truncated |= take != n;
                }
                Err(_) => {
                    truncated = true;
                    break;
                }
            }
        }
        let _ = tx.send((String::from_utf8_lossy(&bytes).into_owned(), truncated));
    });
    rx
}
fn run(root: &Path, arguments: &Value) -> Result<Value> {
    let args: Args =
        serde_json::from_value(arguments.clone()).context("invalid run_task arguments")?;
    let (program, argv) = recipe(&args.task)?;
    if program == "cargo" {
        ensure!(
            root.join("Cargo.toml").is_file(),
            "Cargo.toml not found at workspace root"
        );
    }
    if program == "git" {
        ensure!(
            root.join(".git").exists(),
            "Git metadata not found at workspace root"
        );
    }
    let program = executable(program, root)?;
    let mut command = Command::new(program);
    command
        .args(argv)
        .current_dir(root)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // Do not pass API keys, access tokens or arbitrary environment overrides.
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
        .env("CARGO_NET_OFFLINE", "true");
    let mut child = command.spawn().context("launch fixed coding task")?;
    let stdout = collect(child.stdout.take().context("missing stdout")?);
    let stderr = collect(child.stderr.take().context("missing stderr")?);
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break Some(status);
        }
        if start.elapsed() >= TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        thread::sleep(Duration::from_millis(50));
    };
    let read = |r: mpsc::Receiver<(String, bool)>| {
        r.recv_timeout(Duration::from_secs(2)).unwrap_or_else(|_| {
            (
                "Output pipe did not close; a descendant may still be running".into(),
                true,
            )
        })
    };
    let (out, trunc_out) = read(stdout);
    let (err, trunc_err) = read(stderr);
    Ok(
        json!({"ok":status.is_some_and(|s|s.success()),"task":args.task,"exit_code":status.and_then(|s|s.code()),"timed_out":status.is_none(),"stdout":out,"stderr":err,"output_truncated":trunc_out || trunc_err,"elapsed_ms":start.elapsed().as_millis() as u64,"note":"Fixed task; not an OS sandbox. Timeout terminates the direct child; descendants may remain."}),
    )
}
pub fn execute(root: &Path, arguments: &Value) -> Value {
    run(root, arguments).unwrap_or_else(|e| json!({"ok":false,"error":format!("{e:#}")}))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_arbitrary_commands_and_extra_fields() {
        assert!(recipe("powershell").is_err());
        assert!(
            serde_json::from_value::<Args>(json!({"task":"git_status","args":["--exec=x"]}))
                .is_err()
        );
    }
}
