//! Model commands run inside an isolated Linux container. Only the operator
//! can select an image, launch the Codex CLI, or configure a local parser.
use crate::tasks::{collect, executable};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub fn definition() -> Value {
    json!({"type":"function","function":{"name":"run_shell","description":"Execute a POSIX shell script inside the local Linux Docker image, offline. /work is the writable project. Only files persist across calls. Check exit status and truncated output. Never use on evidence.","parameters":{"type":"object","required":["script"],"additionalProperties":false,"properties":{"script":{"type":"string","maxLength":16000}}}}})
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Script {
    script: String,
}

fn image() -> Result<String> {
    let name = std::env::var("BIANKA_IMAGE").unwrap_or_else(|_| "alpine:3.22".into());
    ensure!(
        !name.is_empty()
            && !name.starts_with('-')
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"/:._@-".contains(&c)),
        "invalid BIANKA_IMAGE"
    );
    Ok(name)
}

fn docker(path: &Path) -> Command {
    let mut cmd = Command::new(path);
    cmd.env_clear();
    for key in ["SystemRoot", "WINDIR", "HOME", "USERPROFILE", "TEMP", "TMP"] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    cmd.current_dir(path.parent().unwrap()).stdin(Stdio::null());
    cmd
}

fn run(root: &Path, args: &Value) -> Result<Value> {
    let script: Script = serde_json::from_value(args.clone())?;
    ensure!(
        !script.script.trim().is_empty() && script.script.len() <= 16000,
        "invalid script length"
    );
    let exe = executable("docker", root)
        .context("Install Docker with Linux containers and prepare BIANKA_IMAGE")?
        .canonicalize()?;
    let image = image()?;
    let id = format!("bianka-{}", uuid::Uuid::new_v4());
    let path = root.to_str().context("workspace must be UTF-8")?;
    #[cfg(windows)]
    let path = path.strip_prefix(r"\\?\").unwrap_or(path);
    ensure!(
        !path.contains([',', '"', '\n', '\r']) && root.parent().is_some(),
        "unsupported mount path"
    );
    let mount = format!("type=bind,src={path},dst=/work,bind-recursive=disabled");
    let mut command = docker(&exe);
    command.arg("run");
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // Match project owner so generated files remain accessible.
        let metadata = root.metadata()?;
        command
            .arg("--user")
            .arg(format!("{}:{}", metadata.uid(), metadata.gid()));
    }
    command.args([
        "--rm",
        "--pull=never",
        "--network=none",
        "--cap-drop=ALL",
        "--security-opt=no-new-privileges",
        "--pids-limit=256",
        "--memory=2g",
        "--cpus=2",
        "--read-only",
        "--tmpfs",
        "/tmp:rw,nosuid,nodev,size=512m",
        "--env",
        "HOME=/tmp",
        "--name",
        &id,
        "--mount",
        &mount,
        "--workdir",
        "/work",
        "--entrypoint",
        "/bin/sh",
        &image,
        "-c",
        &script.script,
    ]);
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout = collect(child.stdout.take().unwrap());
    let stderr = collect(child.stderr.take().unwrap());
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break Some(status);
        }
        if start.elapsed() >= Duration::from_secs(300) {
            let _ = child.kill();
            let _ = child.wait();
            let mut cleanup = docker(&exe)
                .args(["rm", "-f", &id])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
            for _ in 0..50 {
                if cleanup.try_wait()?.is_some() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            let _ = cleanup.kill();
            let _ = cleanup.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let (out, a) = stdout.recv_timeout(Duration::from_secs(2))?;
    let (err, b) = stderr.recv_timeout(Duration::from_secs(2))?;
    Ok(
        json!({"ok":status.is_some_and(|s|s.success()),"exit_code":status.and_then(|s|s.code()),"timed_out":status.is_none(),"container":id,"image":image,"stdout":out,"stderr":err,"output_truncated":a||b}),
    )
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
