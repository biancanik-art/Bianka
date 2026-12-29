//! One explicitly connected local stdio server. Grants never enter checkpoints.
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, SyncSender},
    time::Duration,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Server {
    command: PathBuf,
    #[serde(default)]
    args: Vec<String>,
}

type Job = (Value, SyncSender<Result<Value>>);

pub struct Client {
    child: RefCell<Child>,
    tx: SyncSender<Job>,
    tools: BTreeMap<String, Value>,
    allowed: BTreeSet<String>,
    name: String,
}

impl Drop for Client {
    fn drop(&mut self) {
        let child = self.child.get_mut();
        let _ = child.kill();
        let _ = child.wait();
    }
}

fn exchange(input: &mut impl Write, output: &mut impl BufRead, req: Value) -> Result<Value> {
    writeln!(input, "{req}")?;
    input.flush()?;
    if req.get("id").is_none() {
        return Ok(Value::Null);
    }
    for _ in 0..64 {
        let mut line = Vec::new();
        let n = output.by_ref().take(262145).read_until(b'\n', &mut line)?;
        ensure!(n > 0 && n <= 262144, "MCP closed or frame too large");
        let msg: Value = serde_json::from_slice(&line)?;
        ensure!(msg["jsonrpc"] == "2.0", "invalid MCP message");
        if msg.get("method").is_some() {
            if let Some(id) = msg.get("id") {
                let reply = if msg["method"] == "ping" {
                    json!({"jsonrpc":"2.0","id":id,"result":{}})
                } else {
                    json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Unsupported"}})
                };
                writeln!(input, "{reply}")?;
                input.flush()?;
            }
            continue;
        }
        ensure!(msg["id"] == req["id"], "wrong MCP response id");
        ensure!(msg.get("error").is_none(), "server rejected MCP request");
        return msg.get("result").cloned().context("missing MCP result");
    }
    bail!("too many MCP notifications")
}

impl Client {
    pub fn connect(base: &Path, workspace: &Path, name: &str) -> Result<Self> {
        let path = base
            .join("mcp.json")
            .canonicalize()
            .context("configure mcp.json in Bianka state directory")?;
        ensure!(!path.starts_with(workspace), "untrusted config path");
        let cfg: Value = serde_json::from_reader(std::fs::File::open(path)?)?;
        let server: Server = serde_json::from_value(cfg["mcpServers"][name].clone())
            .context("check server name, command and args")?;
        ensure!(server.command.is_absolute(), "use absolute executable path");
        let exe = server.command.canonicalize()?;
        ensure!(
            exe.is_file() && !exe.starts_with(workspace),
            "executable must be outside workspace"
        );
        #[cfg(windows)]
        ensure!(
            exe.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("exe")),
            "use an exe"
        );
        let mut cmd = Command::new(&exe);
        cmd.current_dir(exe.parent().context("missing parent")?)
            .env_clear();
        for key in ["SystemRoot", "WINDIR", "TEMP", "TMP", "TMPDIR"] {
            if let Some(value) = std::env::var_os(key) {
                cmd.env(key, value);
            }
        }
        let mut child = cmd
            .args(server.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut input = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let (tx, rx) = mpsc::sync_channel::<Job>(1);
        std::thread::spawn(move || {
            while let Ok((req, reply)) = rx.recv() {
                let result = exchange(&mut input, &mut output, req);
                let failed = result.is_err();
                if reply.send(result).is_err() || failed {
                    break;
                }
            }
        });
        let mut client = Self {
            child: RefCell::new(child),
            tx,
            tools: BTreeMap::new(),
            allowed: BTreeSet::new(),
            name: name.into(),
        };
        let hello = client.request(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"bianka","version":env!("CARGO_PKG_VERSION")}
        }}))?;
        ensure!(
            matches!(
                hello["protocolVersion"].as_str(),
                Some("2025-11-25" | "2025-06-18" | "2025-03-26" | "2024-11-05")
            ) && hello["capabilities"]["tools"].is_object(),
            "incompatible MCP server"
        );
        client.request(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))?;
        let mut params = json!({});
        for id in 2..=9 {
            let page = client
                .request(json!({"jsonrpc":"2.0","id":id,"method":"tools/list","params":params}))?;
            for tool in page["tools"].as_array().context("missing tools")? {
                let key = tool["name"].as_str().context("missing name")?;
                if key.is_empty()
                    || key.len() > 60
                    || !key
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
                    || tool["inputSchema"]["type"] != "object"
                    || tool.to_string().len() > 16384
                {
                    continue;
                }
                ensure!(
                    client.tools.len() < 256
                        && client.tools.insert(key.into(), tool.clone()).is_none(),
                    "duplicate or excessive tools"
                );
            }
            let Some(cursor) = page["nextCursor"].as_str() else {
                return Ok(client);
            };
            params = json!({"cursor":cursor});
        }
        bail!("too many pages")
    }

    fn request(&self, req: Value) -> Result<Value> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.tx
            .try_send((req, tx))
            .map_err(|_| anyhow::anyhow!("MCP disconnected or busy"))?;
        match rx.recv_timeout(Duration::from_secs(30)) {
            Ok(result) => result,
            Err(_) => {
                let _ = self.child.borrow_mut().kill();
                bail!("MCP timeout or disconnect, outcome unknown")
            }
        }
    }

    pub fn status(&self) -> String {
        format!(
            "{} tools (* allowed): {}",
            self.name,
            self.tools
                .keys()
                .map(|n| if self.allowed.contains(n) {
                    format!("*{n}")
                } else {
                    n.clone()
                })
                .collect::<Vec<_>>()
                .join(", ")
        )
    }

    pub fn allow(&mut self, key: &str) -> Result<()> {
        ensure!(
            self.tools.contains_key(key) && self.allowed.len() < 16,
            "unknown tool or grant limit"
        );
        self.allowed.insert(key.into());
        Ok(())
    }

    pub fn definitions(&self) -> Vec<Value> {
        self.allowed.iter().map(|key| {
            let t = &self.tools[key];
            json!({"type":"function","function":{"name":format!("mcp_{key}"),"description":t["description"].as_str().unwrap_or(key),"parameters":t["inputSchema"]}})
        }).collect()
    }

    pub fn call(&self, key: &str, args: &Value) -> Result<Value> {
        ensure!(
            self.allowed.contains(key) && args.is_object() && args.to_string().len() <= 32768,
            "unapproved MCP tool or invalid arguments"
        );
        let r = self.request(json!({"jsonrpc":"2.0","id":uuid::Uuid::new_v4().to_string(),"method":"tools/call","params":{"name":key,"arguments":args}}))?;
        ensure!(
            r["content"].is_array() && r.to_string().len() <= 32768,
            "invalid or oversized MCP result, check outcome"
        );
        Ok(
            json!({"ok":r["isError"].as_bool()!=Some(true),"content":r["content"],"structuredContent":r["structuredContent"]}),
        )
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};

    #[test]
    fn local_server_requires_grant() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let exe = root.join("mock");
        fs::write(
            &exe,
            r#"#!/bin/sh
read -r init
echo '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-11-25","capabilities":{"tools":{}}}}'
read -r initialized
read -r list
echo '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"echo","inputSchema":{"type":"object"}}]}}'
read -r call
id=${call#*\"id\":\"}
id=${id%%\"*}
printf '{"jsonrpc":"2.0","id":"%s","result":{"content":[{"type":"text","text":"ok"}]}}\n' "$id"
"#,
        )?;
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o700))?;
        fs::write(
            root.join("mcp.json"),
            json!({"mcpServers":{"local":{"command":exe}}}).to_string(),
        )?;
        assert!(Client::connect(&root, &root, "local").is_err());
        let mut client = Client::connect(&root, &root.join("workspace"), "local")?;
        assert!(client.definitions().is_empty());
        assert!(client.call("echo", &json!({})).is_err());
        client.allow("echo")?;
        assert_eq!(client.definitions()[0]["function"]["name"], "mcp_echo");
        assert_eq!(client.call("echo", &json!({}))?["content"][0]["text"], "ok");
        Ok(())
    }
}
