use crate::compat;
use anyhow::{Context, Result, bail, ensure};
use clap::ValueEnum;
use reqwest::{StatusCode, Url, blocking::Client, redirect::Policy};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{cell::RefCell, collections::HashSet};
use std::{
    io::Read,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const MAX_RESPONSE: u64 = 16 * 1024 * 1024;

pub trait Provider {
    fn chat(
        &self,
        model: &str,
        messages: &[Value],
        tools: &[Value],
        num_ctx: Option<u32>,
    ) -> Result<Value>;
}

/// The HTTP layer does not use proxies or follow redirects. This restricts the
/// harness's own connection, not the Ollama server's downstream networking.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum ToolMode {
    #[default]
    Auto,
    Native,
    Text,
}

#[derive(Debug)]
struct HttpFailure {
    status: StatusCode,
    detail: String,
}
impl std::fmt::Display for HttpFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Ollama HTTP {}: {}", self.status, self.detail)
    }
}
impl std::error::Error for HttpFailure {}
fn tools_rejected(error: &anyhow::Error) -> bool {
    error.downcast_ref::<HttpFailure>().is_some_and(|failure| {
        failure.status == StatusCode::BAD_REQUEST && {
            let detail = failure.detail.to_ascii_lowercase();
            detail.contains("does not support tools")
                || detail.contains("tools are not supported")
                || detail.contains("tool calling is not supported")
        }
    })
}

pub struct Ollama {
    base: Url,
    client: Client,
    retries: u8,
    mode: ToolMode,
    text_models: RefCell<HashSet<String>>,
}

pub fn validate_model(model: &str) -> Result<()> {
    ensure!(
        !model.trim().is_empty()
            && model.len() <= 256
            && !model.chars().any(|c| c.is_whitespace() || c.is_control()),
        "invalid model name"
    );
    let lower = model.to_ascii_lowercase();
    ensure!(
        !lower.ends_with(":cloud") && !lower.ends_with("-cloud"),
        "cloud model names are disabled"
    );
    Ok(())
}

fn endpoint(base: &str) -> Result<Url> {
    let url = Url::parse(base).context("invalid Ollama URL")?;
    ensure!(
        url.scheme() == "http" && matches!(url.host_str(), Some("127.0.0.1" | "[::1]")),
        "only http://127.0.0.1 or http://[::1] local Ollama endpoints are allowed"
    );
    ensure!(
        url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "credentials, queries and fragments are not allowed in the endpoint"
    );
    ensure!(
        url.path() == "/",
        "Ollama endpoint must be the server origin, without an API path"
    );
    Ok(url)
}

impl Ollama {
    pub fn new(base: &str, timeout_secs: u64, retries: u8) -> Result<Self> {
        ensure!(
            (1..=86400).contains(&timeout_secs),
            "timeout must be 1..86400 seconds"
        );
        ensure!(retries <= 5, "at most 5 retries are supported");
        let client = Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(timeout_secs))
            .build()
            .context("create HTTP client")?;
        Ok(Self {
            base: endpoint(base)?,
            client,
            retries,
            mode: ToolMode::Auto,
            text_models: RefCell::new(HashSet::new()),
        })
    }

    pub fn with_mode(mut self, mode: ToolMode) -> Self {
        self.mode = mode;
        self
    }
    pub fn protocol(&self, model: &str) -> &'static str {
        match self.mode {
            ToolMode::Text => "text",
            ToolMode::Native => "native",
            ToolMode::Auto if self.text_models.borrow().contains(model) => "text",
            ToolMode::Auto => "auto (native first)",
        }
    }
    pub fn pull(&self, model: &str) -> Result<Value> {
        validate_model(model)?;
        self.request("api/pull", Some(&json!({"model":model,"stream":false})))
    }
    pub fn models(&self) -> Result<Value> {
        self.request("api/tags", None)
    }

    fn request(&self, path: &str, body: Option<&Value>) -> Result<Value> {
        let url = self.base.join(path)?;
        for attempt in 0..=self.retries {
            eprintln!(
                "[provider] {} (attempt {}/{})",
                path,
                attempt + 1,
                self.retries + 1
            );
            let (stop, heartbeat) = mpsc::channel::<()>();
            let timer = thread::spawn(move || {
                let begin = Instant::now();
                while matches!(
                    heartbeat.recv_timeout(Duration::from_secs(15)),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ) {
                    eprintln!("[provider] waiting: {}s", begin.elapsed().as_secs());
                }
            });
            let result = (|| -> Result<(StatusCode, Vec<u8>)> {
                let request = match body {
                    Some(data) => self.client.post(url.clone()).json(data),
                    None => self.client.get(url.clone()),
                };
                let response = request.send().context("Ollama request failed")?;
                let status = response.status();
                let mut bytes = Vec::new();
                response
                    .take(MAX_RESPONSE + 1)
                    .read_to_end(&mut bytes)
                    .context("reading Ollama response failed")?;
                ensure!(
                    bytes.len() as u64 <= MAX_RESPONSE,
                    "Ollama response exceeds 16 MiB"
                );
                Ok((status, bytes))
            })();
            drop(stop);
            let _ = timer.join();
            match result {
                Ok((status, bytes)) if status.is_success() => {
                    let value: Value =
                        serde_json::from_slice(&bytes).context("invalid JSON from Ollama")?;
                    if let Some(error) = value.get("error") {
                        bail!("Ollama error: {}", error);
                    }
                    return Ok(value);
                }
                Ok((status, bytes)) => {
                    let transient = status.is_server_error()
                        || status == StatusCode::TOO_MANY_REQUESTS
                        || status == StatusCode::REQUEST_TIMEOUT;
                    let detail: String =
                        String::from_utf8_lossy(&bytes).chars().take(500).collect();
                    if !transient || attempt == self.retries {
                        return Err(HttpFailure { status, detail }.into());
                    }
                    eprintln!("[provider] transient HTTP {status}; retrying");
                }
                Err(error) => {
                    if attempt == self.retries {
                        return Err(error);
                    }
                    eprintln!("[provider] transport/read failure; retrying");
                }
            }
            thread::sleep(Duration::from_secs(1u64 << attempt));
        }
        unreachable!()
    }
}

impl Provider for Ollama {
    fn chat(
        &self,
        model: &str,
        messages: &[Value],
        tools: &[Value],
        num_ctx: Option<u32>,
    ) -> Result<Value> {
        validate_model(model)?;
        let mut body = json!({"model":model, "messages":messages, "stream":false});
        if let Some(ctx) = num_ctx {
            body["options"] = json!({"num_ctx": ctx});
        }
        if tools.is_empty() {
            let mut response = self.request("api/chat", Some(&body))?;
            response["bianka_protocol"] = json!("off");
            return Ok(response);
        }
        let text_mode = self.mode == ToolMode::Text
            || (self.mode == ToolMode::Auto && self.text_models.borrow().contains(model));
        if !text_mode {
            body["tools"] = json!(tools);
            match self.request("api/chat", Some(&body)) {
                Ok(mut response) => {
                    response["bianka_protocol"] = json!("native");
                    return Ok(response);
                }
                Err(error) if self.mode == ToolMode::Auto && tools_rejected(&error) => {
                    eprintln!(
                        "[provider] model lacks native tools; using Bianka JSON compatibility protocol"
                    );
                    self.text_models.borrow_mut().insert(model.to_string());
                }
                Err(error) => return Err(error),
            }
        }
        // No native `tools` or role:tool messages are sent in compatibility mode.
        body.as_object_mut()
            .expect("request object")
            .remove("tools");
        body["messages"] = json!(compat::encode_history(messages, tools));
        body["format"] = json!("json");
        Ok(compat::normalize(self.request("api/chat", Some(&body))?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_endpoint_policy() {
        for good in ["http://127.0.0.1:11434", "http://[::1]:11434/"] {
            assert!(endpoint(good).is_ok(), "{good}");
        }
        for bad in [
            "https://127.0.0.1",
            "http://example.com",
            "http://localhost",
            "http://127.0.0.1.evil.example",
            "http://user@127.0.0.1",
            "http://127.0.0.1/api",
            "http://127.0.0.1/?x=y",
        ] {
            assert!(endpoint(bad).is_err(), "{bad}");
        }
        assert!(validate_model("a:cloud").is_err());
    }
}
