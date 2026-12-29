use anyhow::{Context, Result, ensure};
use chrono::Utc;
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs::{self, File, OpenOptions},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Running,
    Paused,
    Completed,
}

/// Operator policy for tools that can change files or execute project code.
///
/// This is stored in the checkpoint so a resumed session cannot silently gain
/// a broader permission than the operator selected. Interactive launch grants
/// are still held separately and must be re-authorized after a restart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalPolicy {
    ReadOnly,
    OnRequest,
    Auto,
}

// Checkpoints written before approval_policy existed already used allow_write
// and allow_tasks as an unattended grant. Preserve that legacy behavior while
// all newly-created sessions set the policy explicitly.
fn legacy_approval_policy() -> ApprovalPolicy {
    ApprovalPolicy::Auto
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    pub model: String,
    pub endpoint: String,
    #[serde(default)]
    pub backend: crate::provider::Backend,
    pub workspace: PathBuf,
    pub profile: String,
    pub num_ctx: Option<u32>,
    #[serde(default)]
    pub reasoning: crate::provider::Reasoning,
    pub timeout_secs: u64,
    pub retries: u8,
    pub history_bytes: usize,
    pub tools_enabled: bool,
    #[serde(default)]
    pub tool_mode: crate::provider::ToolMode,
    pub allow_write: bool,
    #[serde(default)]
    pub allow_tasks: bool,
    #[serde(default = "legacy_approval_policy")]
    pub approval_policy: ApprovalPolicy,
    #[serde(default)]
    pub cloud_authorized: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingCall {
    pub name: String,
    pub arguments: Value,
    pub started: bool,
    #[serde(default)]
    pub approved: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Session {
    pub schema_version: u32,
    pub id: Uuid,
    pub created_utc: String,
    pub updated_utc: String,
    pub settings: Settings,
    pub status: Status,
    pub pause_reason: Option<String>,
    pub messages: Vec<Value>,
    pub pending: Vec<PendingCall>,
    pub model_turns: u64,
    pub tool_calls: u64,
    pub prompt_tokens_reported: u64,
    pub generated_tokens_reported: u64,
}

pub fn now() -> String {
    Utc::now().to_rfc3339()
}

fn private_dir(path: &Path) -> Result<()> {
    fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn open_private(path: &Path, append: bool) -> Result<File> {
    let mut options = OpenOptions::new();
    options
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .append(append);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    Ok(options.open(path)?)
}

pub struct Store {
    pub path: PathBuf,
    _lock: File,
}

impl Store {
    pub fn create(
        base: &Path,
        settings: Settings,
        system: String,
        prompt: String,
    ) -> Result<(Self, Session)> {
        let id = Uuid::new_v4();
        let session_path = base.join("sessions").join(id.to_string());
        private_dir(&session_path).context("create session directory")?;
        let store = Self::lock(session_path)?;
        let time = now();
        let mut session = Session {
            schema_version: 1,
            id,
            created_utc: time.clone(),
            updated_utc: time,
            settings,
            status: Status::Running,
            pause_reason: None,
            messages: vec![
                json!({"role":"system", "content":system}),
                json!({"role":"user", "content":prompt}),
            ],
            pending: vec![],
            model_turns: 0,
            tool_calls: 0,
            prompt_tokens_reported: 0,
            generated_tokens_reported: 0,
        };
        store.save(&mut session)?;
        store.event(
            "session_created",
            json!({"id":id,"settings":session.settings}),
        )?;
        Ok((store, session))
    }

    fn lock(path: PathBuf) -> Result<Self> {
        let lock = open_private(&path.join("session.lock"), false)?;
        FileExt::try_lock_exclusive(&lock)
            .context("session is already open (or locking failed)")?;
        Ok(Self { path, _lock: lock })
    }

    pub fn load(base: &Path, id: Uuid) -> Result<(Self, Session)> {
        let path = base.join("sessions").join(id.to_string());
        ensure!(
            fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink()),
            "session not found or is a symbolic link: {id}"
        );
        let store = Self::lock(path)?;
        let session = read_snapshot(&store.path)?;
        ensure!(session.id == id, "session ID does not match directory");
        Ok((store, session))
    }

    /// Atomic replacement on the same filesystem; the previous checkpoint remains
    /// intact if serialization or temporary-file writing fails.
    pub fn save(&self, session: &mut Session) -> Result<()> {
        session.updated_utc = now();
        let mut temp = NamedTempFile::new_in(&self.path)?;
        {
            let mut writer = BufWriter::new(temp.as_file_mut());
            serde_json::to_writer_pretty(&mut writer, session)?;
            writer.flush()?;
        }
        temp.as_file().sync_all()?;
        temp.persist(self.path.join("session.json"))
            .context("replace session checkpoint")?;
        Ok(())
    }

    pub fn event(&self, event: &str, details: Value) -> Result<()> {
        let mut file = open_private(&self.path.join("events.jsonl"), true)?;
        let mut bytes =
            serde_json::to_vec(&json!({"utc": now(), "event": event, "details": details}))?;
        bytes.push(b'\n');
        file.write_all(&bytes)?;
        file.sync_data()?;
        Ok(())
    }
}

pub fn read_snapshot(path: &Path) -> Result<Session> {
    let reader = std::io::BufReader::new(File::open(path.join("session.json"))?);
    let session: Session = serde_json::from_reader(reader).context("read session checkpoint")?;
    ensure!(
        session.schema_version == 1,
        "unsupported checkpoint format: {}",
        session.schema_version
    );
    Ok(session)
}

pub fn init_base(base: &Path) -> Result<PathBuf> {
    // Avoid changing permissions on an existing user-supplied parent directory.
    if !base.exists() {
        private_dir(base)?;
    }
    let base = base.canonicalize().context("resolve session directory")?;
    ensure!(base.is_dir(), "state path is not a directory");
    let sessions = base.join("sessions");
    if !sessions.exists() {
        private_dir(&sessions)?;
    }
    let metadata = fs::symlink_metadata(&sessions)?;
    ensure!(
        metadata.is_dir()
            && !metadata.file_type().is_symlink()
            && sessions.canonicalize()?.starts_with(&base),
        "invalid sessions subdirectory"
    );
    Ok(base)
}
