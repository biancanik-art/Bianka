//! Interactive local CLI. Configuration belongs to the user; changing model,
//! profile, workspace or permission starts a new session instead of silently
//! blending incompatible histories or enlarging an existing conversation's scope.
use super::{
    Profile, check_state_outside_workspace, home_state, system_prompt, validate_ctx,
    validate_history,
};
use anyhow::{Context, Result, bail, ensure};
use bianka::{
    engine::{console_text, run},
    provider::{Ollama, ToolMode, validate_model},
    session::{self, Session, Settings, Status, Store},
    tools::{Workspace, definitions},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, BufRead, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Config {
    model: Option<String>,
    endpoint: String,
    profile: String,
    num_ctx: Option<u32>,
    timeout_secs: u64,
    retries: u8,
    history_bytes: usize,
    max_turns: u32,
    tool_mode: ToolMode,
    tools_enabled: bool,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            model: None,
            endpoint: "http://127.0.0.1:11434".into(),
            profile: "general".into(),
            num_ctx: None,
            timeout_secs: 900,
            retries: 2,
            history_bytes: 1_000_000,
            max_turns: 24,
            tool_mode: ToolMode::Auto,
            tools_enabled: true,
        }
    }
}
impl Config {
    fn load(base: &Path) -> Result<Self> {
        let path = base.join("config.json");
        if !path.exists() {
            return Ok(Self::default());
        }
        let cfg: Self =
            serde_json::from_slice(&fs::read(path)?).context("invalid Bianka config.json")?;
        Ok(cfg)
    }
    fn save(&self, base: &Path) -> Result<()> {
        let mut tmp = NamedTempFile::new_in(base)?;
        serde_json::to_writer_pretty(tmp.as_file_mut(), self)?;
        tmp.as_file_mut().write_all(b"\n")?;
        tmp.as_file().sync_all()?;
        tmp.persist(base.join("config.json"))?;
        Ok(())
    }
    fn profile(&self) -> Result<Profile> {
        match self.profile.as_str() {
            "general" => Ok(Profile::General),
            "dfir" => Ok(Profile::Dfir),
            "coding" => Ok(Profile::Coding),
            _ => bail!("unknown profile: {}", self.profile),
        }
    }
    fn validate(&self) -> Result<()> {
        self.profile()?;
        validate_ctx(self.num_ctx)?;
        validate_history(self.history_bytes)?;
        ensure!(
            (1..=1000).contains(&self.max_turns),
            "turn budget out of range"
        );
        if let Some(model) = &self.model {
            validate_model(model)?;
        }
        Ok(())
    }
    fn provider(&self) -> Result<Ollama> {
        Ok(Ollama::new(&self.endpoint, self.timeout_secs, self.retries)?.with_mode(self.tool_mode))
    }
}
#[derive(Clone, Debug)]
struct Installed {
    name: String,
    bytes: Option<u64>,
}
fn installed(value: Value) -> Result<Vec<Installed>> {
    let array = value["models"]
        .as_array()
        .context("Ollama /api/tags did not contain a model list")?;
    let mut found = Vec::new();
    for m in array {
        if let Some(name) = m["name"].as_str().or_else(|| m["model"].as_str())
            && validate_model(name).is_ok()
        {
            found.push(Installed {
                name: name.into(),
                bytes: m["size"].as_u64(),
            });
        }
    }
    found.sort_by_key(|a| a.name.to_lowercase());
    found.dedup_by(|a, b| a.name == b.name);
    Ok(found)
}
fn read_input(input: &mut impl BufRead, prompt: &str) -> Result<Option<String>> {
    print!("{prompt}");
    io::stdout().flush()?;
    let mut text = String::new();
    if input.read_line(&mut text)? == 0 {
        return Ok(None);
    }
    Ok(Some(text.trim_end_matches(['\r', '\n']).to_string()))
}
fn safe(s: &str) -> String {
    console_text(s)
}
fn help() {
    println!(
        r#"Commands
  /models              List installed Ollama models
  /model [name|number] Choose a model; saved for next launch
  /add <name:tag>      Pull a model using Ollama, after confirmation
  /tools               Show active tools and compatibility protocol
  /protocol <auto|native|text|off>  Select tool handling
  /workspace <path>    Set the directory Bianka may inspect
  /profile <general|dfir|coding>   Choose a skill profile
  /write <on|off>      Authorize workspace edits (coding only; not saved)
  /context <tokens|default>        Set context request; keep history
  /timeout <seconds>   Set model request timeout
  /history <bytes>     Set retained history byte guard
  /new                 Start a fresh conversation
  /sessions            List saved conversations
  /resume [session-id] Resume a paused session or reopen a conversation
  /status              Show current configuration and session
  /paste               Enter a multi-line prompt; finish with /end
  /help                Show this help
  /exit                Exit (sessions are saved automatically)"#
    );
}
struct Chat {
    base: PathBuf,
    workspace: PathBuf,
    cfg: Config,
    provider: Ollama,
    models: Vec<Installed>,
    active: Option<(Store, Session)>,
    allow_write: bool,
    selecting: bool,
}
impl Chat {
    fn model(&self) -> Option<&str> {
        self.cfg.model.as_deref()
    }
    fn refresh(&mut self) -> Result<()> {
        self.models = installed(self.provider.models()?)?;
        Ok(())
    }
    fn list(&self) {
        if self.models.is_empty() {
            println!(
                "No installed local model was returned. Use /add <name:tag> after checking the tag, or /models to refresh."
            );
            return;
        }
        println!("Installed models:");
        for (i, m) in self.models.iter().enumerate() {
            let selected = if self.model() == Some(m.name.as_str()) {
                " *"
            } else {
                "  "
            };
            let size = m
                .bytes
                .map(|bytes| format!("  {:.2} GB", bytes as f64 / 1e9))
                .unwrap_or_default();
            println!("{selected} {:>2}. {}{size}", i + 1, safe(&m.name));
        }
        println!("Choose with /model <number or exact name>.");
    }
    fn select(&mut self, choice: &str) -> Result<()> {
        let choice = choice.trim();
        let entry = if let Ok(n) = choice.parse::<usize>() {
            n.checked_sub(1).and_then(|i| self.models.get(i))
        } else {
            self.models
                .iter()
                .find(|m| m.name.eq_ignore_ascii_case(choice))
                .or_else(|| {
                    self.models
                        .iter()
                        .find(|m| m.name.eq_ignore_ascii_case(&format!("{choice}:latest")))
                })
        };
        let name = entry
            .context("model not found in installed list; use /models or /add")?
            .name
            .clone();
        if self.model() != Some(name.as_str()) {
            self.active = None;
            self.cfg.model = Some(name.clone());
            self.cfg.save(&self.base)?;
        }
        self.selecting = false;
        println!(
            "Model: {}. {}",
            safe(&name),
            if self.cfg.tools_enabled {
                "Tools ready; automatic compatibility is available."
            } else {
                "Tools disabled."
            }
        );
        Ok(())
    }
    fn new_session(&mut self) {
        self.active = None;
        println!("New conversation. Previous session remains saved.");
    }
    fn save_settings(&mut self) -> Result<()> {
        self.cfg.save(&self.base)?;
        self.provider = self.cfg.provider()?;
        Ok(())
    }
    fn settings(&self) -> Result<Settings> {
        Ok(Settings {
            model: self.model().context("select a model first")?.to_string(),
            endpoint: self.cfg.endpoint.clone(),
            workspace: self.workspace.clone(),
            profile: self.cfg.profile.clone(),
            num_ctx: self.cfg.num_ctx,
            timeout_secs: self.cfg.timeout_secs,
            retries: self.cfg.retries,
            history_bytes: self.cfg.history_bytes,
            tools_enabled: self.cfg.tools_enabled,
            tool_mode: self.cfg.tool_mode,
            allow_write: self.allow_write,
        })
    }
    fn describe(&self) {
        println!(
            "\nBianka {}\nModel: {}\nWorkspace: {}\nProfile: {} | {}\nTool protocol: {} | context: {}\n",
            env!("CARGO_PKG_VERSION"),
            safe(self.model().unwrap_or("not selected")),
            safe(&self.workspace.to_string_lossy()),
            self.cfg.profile,
            if self.allow_write {
                "write enabled"
            } else {
                "read only"
            },
            if !self.cfg.tools_enabled {
                "off"
            } else {
                self.provider.protocol(self.model().unwrap_or(""))
            },
            self.cfg
                .num_ctx
                .map(|n| n.to_string())
                .unwrap_or_else(|| "Ollama default".into())
        );
        if let Some((_, s)) = &self.active {
            println!("Session: {} ({:?})\n", s.id, s.status);
        }
    }
    fn submit(&mut self, prompt: String) -> Result<()> {
        ensure!(
            !prompt.trim().is_empty() && prompt.len() <= 1024 * 1024,
            "prompt must be nonempty and <=1 MiB"
        );
        if let Some((store, s)) = &mut self.active {
            ensure!(
                matches!(s.status, Status::Completed),
                "session is paused or unfinished; use /resume or /new"
            );
            s.messages.push(json!({"role":"user","content":prompt}));
            s.status = Status::Running;
            s.pause_reason = None;
            store.save(s)?;
            store.event("user_continued", json!({"message_count":s.messages.len()}))?;
        } else {
            let cfg = self.settings()?;
            let system = system_prompt(self.cfg.profile()?, cfg.tools_enabled, cfg.allow_write);
            let pair = Store::create(&self.base, cfg, system, prompt)?;
            println!("Session: {}", pair.1.id);
            self.active = Some(pair);
        }
        self.execute_active()
    }
    fn execute_active(&mut self) -> Result<()> {
        let (store, s) = self.active.as_mut().context("no active session")?;
        check_state_outside_workspace(&self.base, &s.settings.workspace)?;
        run(store, s, &self.provider, self.cfg.max_turns)?;
        if matches!(s.status, Status::Paused) {
            println!("Paused. /resume continues this task; /new starts a separate one.");
        }
        Ok(())
    }
    fn sessions(&self) -> Result<()> {
        let mut ss = Vec::new();
        for entry in fs::read_dir(self.base.join("sessions"))? {
            let entry = entry?;
            if entry.file_type()?.is_dir()
                && let Ok(s) = session::read_snapshot(&entry.path())
            {
                ss.push(s);
            }
        }
        ss.sort_by(|a, b| b.updated_utc.cmp(&a.updated_utc));
        if ss.is_empty() {
            println!("No saved conversations.");
        }
        for s in ss {
            println!(
                "{}  {:?}  {}  {}",
                s.id,
                s.status,
                safe(&s.settings.model),
                s.updated_utc
            );
        }
        Ok(())
    }
    fn resume(&mut self, id: &str) -> Result<()> {
        if !id.is_empty() {
            let id: Uuid = id.parse().context("invalid session UUID")?;
            if self.active.as_ref().map(|(_, s)| s.id) != Some(id) {
                let pair = Store::load(&self.base, id)?;
                let cfg = &pair.1.settings;
                check_state_outside_workspace(&self.base, &cfg.workspace)?;
                Workspace::new(&cfg.workspace, false)?;
                let provider = Ollama::new(&cfg.endpoint, cfg.timeout_secs, cfg.retries)?
                    .with_mode(cfg.tool_mode);
                self.workspace = cfg.workspace.clone();
                self.cfg.model = Some(cfg.model.clone());
                self.cfg.endpoint = cfg.endpoint.clone();
                self.cfg.profile = cfg.profile.clone();
                self.cfg.num_ctx = cfg.num_ctx;
                self.cfg.timeout_secs = cfg.timeout_secs;
                self.cfg.retries = cfg.retries;
                self.cfg.history_bytes = cfg.history_bytes;
                self.cfg.tool_mode = cfg.tool_mode;
                self.cfg.tools_enabled = cfg.tools_enabled;
                self.allow_write = cfg.allow_write && cfg.profile == "coding";
                self.provider = provider;
                self.active = Some(pair);
                self.selecting = false;
                println!("Reopened session {id}.");
                self.describe();
            }
        }
        let (_, s) = self
            .active
            .as_ref()
            .context("no session selected; use /sessions then /resume <ID>")?;
        if matches!(s.status, Status::Completed) {
            println!("Conversation ready; type your next message.");
            Ok(())
        } else {
            self.execute_active()
        }
    }
    fn update_limits(&mut self) -> Result<()> {
        self.save_settings()?;
        if let Some((store, s)) = &mut self.active {
            s.settings.num_ctx = self.cfg.num_ctx;
            s.settings.history_bytes = self.cfg.history_bytes;
            s.settings.timeout_secs = self.cfg.timeout_secs;
            store.save(s)?;
            store.event("settings_overridden",json!({"num_ctx":s.settings.num_ctx,"history_bytes":s.settings.history_bytes,"timeout_secs":s.settings.timeout_secs}))?;
        }
        Ok(())
    }
    fn command(&mut self, line: &str, input: &mut impl BufRead) -> Result<bool> {
        let (cmd, arg) = line
            .trim()
            .split_once(char::is_whitespace)
            .map(|(a, b)| (a, b.trim()))
            .unwrap_or((line.trim(), ""));
        match cmd {
            "/exit" | "/quit" => return Ok(false),
            "/help" => help(),
            "/status" => self.describe(),
            "/models" => {
                self.refresh()?;
                self.list();
            }
            "/model" => {
                self.refresh()?;
                if arg.is_empty() {
                    self.list();
                    self.selecting = true;
                } else {
                    self.select(arg)?;
                }
            }
            "/add" => {
                ensure!(!arg.is_empty(), "usage: /add <name:tag>");
                validate_model(arg)?;
                self.refresh()?;
                if self.models.iter().any(|m| {
                    m.name.eq_ignore_ascii_case(arg)
                        || m.name.eq_ignore_ascii_case(&format!("{arg}:latest"))
                }) {
                    self.select(arg)?;
                } else {
                    let choice = read_input(
                        input,
                        &format!(
                            "Download {} through Ollama? Model weights may be large. [y/N] ",
                            safe(arg)
                        ),
                    )?;
                    if choice.as_deref().is_some_and(|s| {
                        s.eq_ignore_ascii_case("y") || s.eq_ignore_ascii_case("yes")
                    }) {
                        let puller = Ollama::new(&self.cfg.endpoint, 86_400, 0)?;
                        let response = puller.pull(arg)?;
                        ensure!(
                            response["status"] == "success",
                            "Ollama did not confirm successful pull: {}",
                            response
                        );
                        self.refresh()?;
                        self.select(arg)?;
                    } else {
                        println!("Download cancelled.");
                    }
                }
            }
            "/tools" => {
                if !self.cfg.tools_enabled {
                    println!("Tools disabled. Use /protocol auto to enable.");
                } else {
                    println!(
                        "Protocol: {}",
                        self.provider.protocol(self.model().unwrap_or(""))
                    );
                    for d in definitions(self.allow_write) {
                        println!(
                            "  {} — {}",
                            d["function"]["name"].as_str().unwrap_or(""),
                            d["function"]["description"].as_str().unwrap_or("")
                        );
                    }
                }
            }
            "/protocol" => {
                if arg.is_empty() {
                    println!(
                        "Mode: {:?}; enabled: {}",
                        self.cfg.tool_mode, self.cfg.tools_enabled
                    );
                } else {
                    let (mode, enabled) = match arg {
                        "auto" => (ToolMode::Auto, true),
                        "native" => (ToolMode::Native, true),
                        "text" => (ToolMode::Text, true),
                        "off" => (ToolMode::Auto, false),
                        _ => bail!("usage: /protocol auto|native|text|off"),
                    };
                    self.cfg.tool_mode = mode;
                    self.cfg.tools_enabled = enabled;
                    if !enabled {
                        self.allow_write = false;
                    }
                    self.save_settings()?;
                    self.new_session();
                }
            }
            "/workspace" => {
                if arg.is_empty() {
                    println!("{}", safe(&self.workspace.to_string_lossy()));
                } else {
                    let p = Path::new(arg.trim_matches('"'));
                    let workspace = Workspace::new(p, false)?;
                    check_state_outside_workspace(&self.base, workspace.root())?;
                    self.workspace = workspace.root().to_path_buf();
                    self.allow_write = false;
                    self.new_session();
                    println!("Workspace: {}", safe(&self.workspace.to_string_lossy()));
                }
            }
            "/profile" => {
                if arg.is_empty() {
                    println!("{}", self.cfg.profile);
                } else {
                    ensure!(
                        matches!(arg, "general" | "dfir" | "coding"),
                        "usage: /profile general|dfir|coding"
                    );
                    self.cfg.profile = arg.into();
                    self.allow_write = false;
                    self.cfg.save(&self.base)?;
                    self.new_session();
                }
            }
            "/write" => {
                match arg {
                    "on" => {
                        ensure!(
                            self.cfg.profile == "coding" && self.cfg.tools_enabled,
                            "enable coding profile and tools first"
                        );
                        self.allow_write = true;
                        println!(
                            "Writes enabled for this workspace until reset; existing files require matching SHA-256."
                        );
                    }
                    "off" => self.allow_write = false,
                    _ => bail!("usage: /write on|off"),
                };
                self.new_session();
            }
            "/context" => {
                if arg.is_empty() {
                    println!("{:?}", self.cfg.num_ctx);
                } else {
                    let n = if arg == "default" {
                        None
                    } else {
                        Some(
                            arg.parse::<u32>()
                                .context("context must be a positive number or default")?,
                        )
                    };
                    validate_ctx(n)?;
                    self.cfg.num_ctx = n;
                    self.update_limits()?;
                }
            }
            "/timeout" => {
                let n = arg.parse::<u64>().context("usage: /timeout <seconds>")?;
                ensure!(
                    (1..=86_400).contains(&n),
                    "timeout must be 1..86400 seconds"
                );
                self.cfg.timeout_secs = n;
                self.update_limits()?;
            }
            "/history" => {
                let n = arg.parse::<usize>().context("usage: /history <bytes>")?;
                validate_history(n)?;
                self.cfg.history_bytes = n;
                self.update_limits()?;
            }
            "/new" => self.new_session(),
            "/sessions" => self.sessions()?,
            "/resume" => self.resume(arg)?,
            "/paste" => {
                let mut prompt = String::new();
                println!("Enter your prompt, then /end on its own line.");
                while let Some(line) = read_input(input, "")? {
                    if line == "/end" {
                        self.submit(prompt)?;
                        return Ok(true);
                    }
                    ensure!(
                        prompt.len() + line.len() < 1024 * 1024,
                        "prompt exceeds 1 MiB"
                    );
                    prompt.push_str(&line);
                    prompt.push('\n');
                }
                return Ok(false);
            }
            _ => bail!("unknown command {cmd}; /help lists commands"),
        }
        Ok(true)
    }
}

pub fn start(
    state: Option<PathBuf>,
    model: Option<String>,
    workspace: Option<PathBuf>,
    endpoint: Option<String>,
) -> Result<i32> {
    let state = state.map_or_else(home_state, Ok)?;
    let mut root = Workspace::new(&workspace.map_or_else(std::env::current_dir, Ok)?, false)?
        .root()
        .to_path_buf();
    let stdin = io::stdin();
    let mut input = stdin.lock();
    // Do not write state under evidence; the user can choose a narrower scope.
    while check_state_outside_workspace(&state, &root).is_err() {
        println!(
            "The configured state directory is inside this workspace. Choose a narrower workspace, or restart with --state-dir outside it."
        );
        let path = read_input(&mut input, "Workspace path (empty to exit): ")?.unwrap_or_default();
        if path.trim().is_empty() {
            return Ok(0);
        }
        match Workspace::new(Path::new(path.trim_matches('"')), false) {
            Ok(w) => root = w.root().to_path_buf(),
            Err(e) => eprintln!("{}", safe(&format!("{e:#}"))),
        }
    }
    let base = session::init_base(&state)?;
    let mut cfg = Config::load(&base)?;
    if let Some(endpoint) = endpoint {
        cfg.endpoint = endpoint;
    }
    if let Some(model) = model {
        validate_model(&model)?;
        cfg.model = Some(model);
    }
    cfg.validate()?;
    let provider = cfg.provider()?;
    let mut chat = Chat {
        base,
        workspace: root,
        cfg,
        provider,
        models: vec![],
        active: None,
        allow_write: false,
        selecting: false,
    };
    println!(
        "Bianka {}  |  local model workspace",
        env!("CARGO_PKG_VERSION")
    );
    // Startup should remain usable when the server is offline; /models retries.
    match chat.refresh() {
        Ok(()) => {
            if let Some(selected) = chat.cfg.model.clone() {
                if chat.select(&selected).is_err() {
                    println!("Saved model is not installed. Choose another or /add it.");
                    chat.cfg.model = None;
                    chat.selecting = true;
                    chat.list();
                }
            } else {
                chat.selecting = true;
                chat.list();
            }
        }
        Err(e) => {
            eprintln!(
                "Ollama unavailable: {}. Start Ollama and use /models.",
                safe(&format!("{e:#}"))
            );
            chat.selecting = chat.cfg.model.is_none();
        }
    }
    chat.cfg.save(&chat.base)?;
    chat.describe();
    println!("Type a message. /help for commands, /models to switch models, /exit to quit.");
    while let Some(line) = read_input(
        &mut input,
        if chat.selecting {
            "model > "
        } else {
            "bianka > "
        },
    )? {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let result = if line.starts_with('/') {
            chat.command(line, &mut input)
        } else if chat.selecting || chat.model().is_none() {
            chat.select(line).map(|_| true)
        } else {
            chat.submit(line.to_owned()).map(|_| true)
        };
        match result {
            Ok(true) => {}
            Ok(false) => break,
            Err(e) => eprintln!("[error] {}", safe(&format!("{e:#}"))),
        }
    }
    println!("Goodbye.");
    Ok(0)
}
