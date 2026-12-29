use crate::{
    art::{self, ArtMode},
    compat,
};
use anyhow::{Context, Result, bail, ensure};
use clap::ValueEnum;
use reqwest::{StatusCode, Url, blocking::Client, redirect::Policy};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
};
use std::{io::Read, sync::mpsc, thread, time::Duration};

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

/// Requested effort, independently of any particular provider's capabilities.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum Reasoning {
    #[default]
    Default,
    #[value(alias = "none")]
    Off,
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}
impl Reasoning {
    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Off => "off",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Xhigh => "xhigh",
            Self::Max => "max",
        }
    }
    fn rank(self) -> u8 {
        match self {
            Self::Default | Self::Off => 0,
            Self::Low => 1,
            Self::Medium => 2,
            Self::High => 3,
            Self::Xhigh => 4,
            Self::Max => 5,
        }
    }
}
/// Use only explicitly advertised values. Some older servers advertise the
/// thinking capability but not its detailed control values; then use on/off.
fn resolve_ollama_reasoning(requested: Reasoning, metadata: &Value) -> Option<Value> {
    if requested == Reasoning::Default {
        return None;
    }
    if let Some(values) = metadata["thinking"]["values"].as_array() {
        if values.iter().any(|v| v.as_str() == Some(requested.label())) {
            return Some(json!(requested.label()));
        }
        if requested == Reasoning::Off && values.contains(&json!(false)) {
            return Some(json!(false));
        }
        let named = [
            Reasoning::Low,
            Reasoning::Medium,
            Reasoning::High,
            Reasoning::Xhigh,
            Reasoning::Max,
        ];
        let recognized: Vec<_> = named
            .into_iter()
            .filter(|r| values.iter().any(|v| v.as_str() == Some(r.label())))
            .collect();
        if !recognized.is_empty() {
            // A request above the model's ceiling uses its highest level. If a
            // lower level is unavailable, choose the lowest advertised level.
            let chosen = recognized
                .iter()
                .rev()
                .find(|r| r.rank() <= requested.rank())
                .unwrap_or(&recognized[0]);
            return Some(json!(chosen.label()));
        }
        if requested != Reasoning::Off && values.contains(&json!(true)) {
            return Some(json!(true));
        }
        return None;
    }
    if metadata["capabilities"]
        .as_array()
        .is_some_and(|caps| caps.iter().any(|c| c == "thinking"))
    {
        // Metadata-less older Ollama has no discoverable named levels; don't
        // guess a string. Boolean is the documented generic control.
        return Some(json!(requested != Reasoning::Off));
    }
    None
}

#[derive(Debug)]
struct HttpFailure {
    status: StatusCode,
    detail: String,
}
impl std::fmt::Display for HttpFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Provider HTTP {}: {}", self.status, self.detail)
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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum Backend {
    #[default]
    Ollama,
    Openai,
}

pub struct Ollama {
    base: Url,
    backend: Backend,
    api_key: Option<String>,
    client: Client,
    retries: u8,
    mode: ToolMode,
    allow_cloud: bool,
    reasoning: Reasoning,
    art: ArtMode,
    reasoning_metadata: RefCell<HashMap<String, Value>>,
    text_models: RefCell<HashSet<String>>,
}

pub fn is_cloud_model(model: &str) -> bool {
    let lower = model.to_ascii_lowercase();
    lower.ends_with(":cloud") || lower.ends_with("-cloud")
}

pub fn validate_model_access(model: &str, allow_cloud: bool) -> Result<()> {
    ensure!(
        !model.trim().is_empty()
            && model.len() <= 256
            && !model.chars().any(|c| c.is_whitespace() || c.is_control()),
        "invalid model name"
    );
    ensure!(
        allow_cloud || !is_cloud_model(model),
        "cloud model requires explicit opt-in via --cloud or /cloud on"
    );
    Ok(())
}

#[cfg(test)]
fn validate_model(model: &str) -> Result<()> {
    validate_model_access(model, false)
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
        Self::connect(Backend::Ollama, base, timeout_secs, retries, false)
    }
    pub fn connect(
        backend: Backend,
        base: &str,
        timeout_secs: u64,
        retries: u8,
        cloud: bool,
    ) -> Result<Self> {
        let (base, api_key) = match backend {
            Backend::Ollama => (endpoint(base)?, None),
            Backend::Openai => {
                ensure!(
                    cloud,
                    "OpenAI-compatible endpoint requires --cloud or /cloud on"
                );
                let mut url = Url::parse(base).context("invalid API endpoint")?;
                ensure!(
                    (url.scheme() == "https"
                        || (url.scheme() == "http"
                            && matches!(url.host_str(), Some("127.0.0.1" | "[::1]"))))
                        && url.host_str().is_some(),
                    "cloud endpoint must use HTTPS (HTTP is allowed only on loopback)"
                );
                ensure!(
                    url.username().is_empty()
                        && url.password().is_none()
                        && url.query().is_none()
                        && url.fragment().is_none(),
                    "endpoint may not contain credentials, query or fragment"
                );
                let path = format!("{}/", url.path().trim_end_matches('/'));
                url.set_path(&path);
                let variable = match url.host_str() {
                    Some("api.openai.com") => "OPENAI_API_KEY",
                    Some("generativelanguage.googleapis.com") => "GEMINI_API_KEY",
                    Some("api.anthropic.com") => "ANTHROPIC_API_KEY",
                    Some("opencode.ai") => "OPENCODE_API_KEY",
                    _ => "BIANKA_API_KEY",
                };
                let key = std::env::var(variable)
                    .ok()
                    .filter(|s| !s.trim().is_empty());
                ensure!(
                    key.is_some() || url.scheme() == "http",
                    "set {variable} in the environment before launching Bianka"
                );
                (url, key)
            }
        };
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
            base,
            backend,
            api_key,
            client,
            retries,
            mode: ToolMode::Auto,
            allow_cloud: cloud,
            reasoning: Reasoning::Default,
            art: ArtMode::Off,
            reasoning_metadata: RefCell::new(HashMap::new()),
            text_models: RefCell::new(HashSet::new()),
        })
    }

    pub fn with_mode(mut self, mode: ToolMode) -> Self {
        self.mode = mode;
        self
    }
    pub fn with_reasoning(mut self, effort: Reasoning) -> Self {
        self.reasoning = effort;
        self
    }
    pub fn with_art(mut self, mode: ArtMode) -> Self {
        self.art = mode;
        self
    }
    pub fn set_art(&mut self, mode: ArtMode) {
        self.art = mode;
    }
    pub fn set_reasoning(&mut self, effort: Reasoning) {
        self.reasoning = effort;
    }
    fn apply_reasoning(&self, model: &str, body: &mut Value) -> Value {
        let requested = self.reasoning;
        let applied = if requested == Reasoning::Default {
            None
        } else if self.backend == Backend::Openai {
            Some(json!(if requested == Reasoning::Off {
                "none"
            } else {
                requested.label()
            }))
        } else {
            if !self.reasoning_metadata.borrow().contains_key(model) {
                // Show requests contain only the model name. An unsupported
                // discovery endpoint does not prevent ordinary chat.
                let info = match self.request("api/show", Some(&json!({"model":model}))) {
                    Ok(info) => info,
                    Err(_) => {
                        eprintln!(
                            "[reasoning] model capability discovery unavailable; using model default"
                        );
                        Value::Null
                    }
                };
                self.reasoning_metadata
                    .borrow_mut()
                    .insert(model.to_owned(), info);
            }
            resolve_ollama_reasoning(requested, &self.reasoning_metadata.borrow()[model])
        };
        let field = if self.backend == Backend::Openai {
            "reasoning_effort"
        } else {
            "think"
        };
        if let Some(value) = &applied {
            body[field] = value.clone();
        }
        if requested != Reasoning::Default {
            match &applied {
                Some(Value::Bool(true)) => eprintln!(
                    "[reasoning] requested {}; model supports thinking on/off only; enabled",
                    requested.label()
                ),
                Some(v) => eprintln!(
                    "[reasoning] requested {}; sent {field}={v}",
                    requested.label()
                ),
                None => eprintln!(
                    "[reasoning] requested {}; no matching advertised control; using model default",
                    requested.label()
                ),
            }
        }
        json!({"requested":requested,"parameter":field,"sent":applied})
    }
    pub fn with_cloud(mut self, enabled: bool) -> Self {
        self.allow_cloud = enabled;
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
        ensure!(
            self.backend == Backend::Ollama,
            "remote API models do not need downloading"
        );
        validate_model_access(model, self.allow_cloud)?;
        self.request("api/pull", Some(&json!({"model":model,"stream":false})))
    }
    pub fn models(&self) -> Result<Value> {
        if self.backend == Backend::Ollama {
            return self.request("api/tags", None);
        }
        let value = self.request("models", None)?;
        let data = value["data"]
            .as_array()
            .context("missing models data array")?;
        Ok(
            json!({"models": data.iter().filter_map(|m| m["id"].as_str().map(|name| json!({"name":name}))).collect::<Vec<_>>()}),
        )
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
            let mode = self.art;
            let inference = matches!(path, "api/chat" | "chat/completions");
            let timer = thread::spawn(move || art::heartbeat(heartbeat, mode, inference));
            let result = (|| -> Result<(StatusCode, Vec<u8>)> {
                let request = match body {
                    Some(data) => self.client.post(url.clone()).json(data),
                    None => self.client.get(url.clone()),
                };
                let request = if path == "api/show" {
                    request.timeout(Duration::from_secs(10))
                } else {
                    request
                };
                let request = if let Some(key) = &self.api_key {
                    request.bearer_auth(key)
                } else {
                    request
                };
                let response = request.send().context("provider request failed")?;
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
                        let detail = error.to_string();
                        let redacted = if let Some(key) = &self.api_key {
                            detail.replace(key, "[redacted]")
                        } else {
                            detail
                        };
                        bail!("Provider error: {}", redacted);
                    }
                    return Ok(value);
                }
                Ok((status, bytes)) => {
                    let transient = status.is_server_error()
                        || status == StatusCode::TOO_MANY_REQUESTS
                        || status == StatusCode::REQUEST_TIMEOUT;
                    let raw = String::from_utf8_lossy(&bytes);
                    let redacted = if let Some(key) = &self.api_key {
                        raw.replace(key, "[redacted]")
                    } else {
                        raw.into_owned()
                    };
                    let detail: String = redacted.chars().take(500).collect();
                    if !transient || attempt == self.retries {
                        return Err(HttpFailure { status, detail }.into());
                    }
                    eprintln!("[provider] transient HTTP {status}; retrying");
                }
                Err(error) => {
                    // A timed-out inference may still be running on the server.
                    // Do not immediately send the same long task again.
                    if inference
                        && error.chain().any(|cause| {
                            cause
                                .downcast_ref::<reqwest::Error>()
                                .is_some_and(reqwest::Error::is_timeout)
                        })
                    {
                        return Err(error.context(
                            "model request timed out; inspect the server before resuming",
                        ));
                    }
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

/// Convert persisted canonical tool messages into OpenAI's call-ID protocol.
fn openai_history(messages: &[Value]) -> Result<Vec<Value>> {
    let mut out = Vec::new();
    let mut pending = std::collections::VecDeque::new();
    for (i, m) in messages.iter().enumerate() {
        let role = m["role"].as_str().context("missing message role")?;
        let mut msg = json!({"role":role,"content":m["content"].as_str().unwrap_or("")});
        if role == "assistant" {
            if let Some(calls) = m["tool_calls"].as_array() {
                let mut encoded = Vec::new();
                for (j, call) in calls.iter().enumerate() {
                    let id = call["id"]
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("call_{i}_{j}"));
                    pending.push_back(id.clone());
                    encoded.push(json!({"id":id,"type":"function","function":{"name":call["function"]["name"],"arguments":serde_json::to_string(&call["function"]["arguments"])?}}));
                }
                msg["tool_calls"] = json!(encoded);
            }
        } else if role == "tool" {
            msg["tool_call_id"] = json!(
                pending
                    .pop_front()
                    .context("tool output without matching call")?
            );
        }
        out.push(msg);
    }
    ensure!(pending.is_empty(), "unfinished tool history");
    Ok(out)
}
fn normalize_openai(raw: Value) -> Result<Value> {
    let choice = raw["choices"]
        .as_array()
        .and_then(|a| a.first())
        .context("missing chat completion choice")?;
    let finish = choice["finish_reason"]
        .as_str()
        .context("missing completion finish_reason")?;
    let mut msg = choice["message"].clone();
    ensure!(msg.is_object(), "missing completion message");
    if msg["content"].is_null() {
        msg["content"] = json!("");
    }
    Ok(
        json!({"done":true,"done_reason": if matches!(finish,"stop"|"tool_calls") { finish } else { "length" }, "message":msg,"prompt_eval_count":raw["usage"]["prompt_tokens"],"eval_count":raw["usage"]["completion_tokens"]}),
    )
}
impl Ollama {
    fn openai_chat(&self, model: &str, messages: &[Value], tools: &[Value]) -> Result<Value> {
        let mut body = json!({"model":model,"messages":openai_history(messages)?,"stream":false});
        if self.base.host_str() == Some("api.anthropic.com") {
            body["max_tokens"] = json!(4096);
        }
        let reasoning = self.apply_reasoning(model, &mut body);
        if tools.is_empty() {
            let mut r = normalize_openai(self.request("chat/completions", Some(&body))?)?;
            r["bianka_protocol"] = json!("off");
            r["bianka_reasoning"] = reasoning;
            return Ok(r);
        }
        if self.mode != ToolMode::Text
            && !(self.mode == ToolMode::Auto && self.text_models.borrow().contains(model))
        {
            body["tools"] = json!(tools);
            match self.request("chat/completions", Some(&body)) {
                Ok(raw) => {
                    let mut r = normalize_openai(raw)?;
                    r["bianka_protocol"] = json!("native");
                    r["bianka_reasoning"] = reasoning;
                    return Ok(r);
                }
                Err(e) if self.mode == ToolMode::Auto && tools_rejected(&e) => {
                    self.text_models.borrow_mut().insert(model.to_owned());
                    eprintln!("[provider] using JSON text compatibility");
                }
                Err(e) => return Err(e),
            }
        }
        body.as_object_mut().unwrap().remove("tools");
        body["messages"] = json!(compat::encode_history(messages, tools));
        body["response_format"] = json!({"type":"json_object"});
        let mut r = compat::normalize(normalize_openai(
            self.request("chat/completions", Some(&body))?,
        )?);
        r["bianka_reasoning"] = reasoning;
        Ok(r)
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
        validate_model_access(model, self.allow_cloud)?;
        if self.backend == Backend::Openai {
            return self.openai_chat(model, messages, tools);
        }
        let mut body = json!({"model":model, "messages":messages, "stream":false});
        let reasoning = self.apply_reasoning(model, &mut body);
        if let Some(ctx) = num_ctx {
            body["options"] = json!({"num_ctx": ctx});
        }
        if tools.is_empty() {
            let mut response = self.request("api/chat", Some(&body))?;
            response["bianka_protocol"] = json!("off");
            response["bianka_reasoning"] = reasoning;
            return Ok(response);
        }
        let text_mode = self.mode == ToolMode::Text
            || (self.mode == ToolMode::Auto && self.text_models.borrow().contains(model));
        if !text_mode {
            body["tools"] = json!(tools);
            match self.request("api/chat", Some(&body)) {
                Ok(mut response) => {
                    response["bianka_protocol"] = json!("native");
                    response["bianka_reasoning"] = reasoning;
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
        let mut response = compat::normalize(self.request("api/chat", Some(&body))?);
        response["bianka_reasoning"] = reasoning;
        Ok(response)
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
