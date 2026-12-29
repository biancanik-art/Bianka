use anyhow::{Result, bail};
use bianka::{
    engine::run,
    provider::Provider,
    session::{ApprovalPolicy, PendingCall, Settings, Status, Store, init_base},
};
use serde_json::{Value, json};
use std::{cell::RefCell, collections::VecDeque, fs, path::Path};
use tempfile::tempdir;

struct Fake {
    responses: RefCell<VecDeque<Result<Value>>>,
    histories: RefCell<Vec<Vec<Value>>>,
}
impl Fake {
    fn new(responses: Vec<Result<Value>>) -> Self {
        Self {
            responses: RefCell::new(responses.into()),
            histories: RefCell::new(vec![]),
        }
    }
}
impl Provider for Fake {
    fn chat(&self, _: &str, messages: &[Value], _: &[Value], _: Option<u32>) -> Result<Value> {
        self.histories.borrow_mut().push(messages.to_vec());
        self.responses
            .borrow_mut()
            .pop_front()
            .expect("unexpected model request")
    }
}
fn settings(workspace: &Path) -> Settings {
    Settings {
        model: "mock".into(),
        endpoint: "http://127.0.0.1:11434".into(),
        backend: Default::default(),
        workspace: workspace.canonicalize().unwrap(),
        profile: "dfir".into(),
        num_ctx: None,
        reasoning: Default::default(),
        timeout_secs: 30,
        retries: 0,
        history_bytes: 100000,
        tools_enabled: true,
        tool_mode: Default::default(),
        allow_write: false,
        allow_tasks: false,
        approval_policy: ApprovalPolicy::ReadOnly,
        cloud_authorized: false,
    }
}
fn tool_message() -> Value {
    json!({"done":true,"message":{"role":"assistant","content":"","tool_calls":[{"function":{"name":"read_file","arguments":{"path":"a.log"}}}]},"prompt_eval_count":10,"eval_count":3})
}
fn final_message() -> Value {
    json!({"done":true,"message":{"role":"assistant","content":"Found evidence in a.log line 1."},"prompt_eval_count":20,"eval_count":4})
}
fn setup() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
    let t = tempdir().unwrap();
    let w = t.path().join("evidence");
    fs::create_dir(&w).unwrap();
    fs::write(w.join("a.log"), "evidence\n").unwrap();
    let state = init_base(&t.path().join("state")).unwrap();
    (t, w, state)
}

#[test]
fn checkpoint_resume_after_model_failure_preserves_completed_tools() {
    let (_t, w, state) = setup();
    let (store, mut session) =
        Store::create(&state, settings(&w), "system".into(), "investigate".into()).unwrap();
    let id = session.id;
    let failure: Result<Value> = (|| bail!("mock timeout"))();
    let first = Fake::new(vec![Ok(tool_message()), failure]);
    run(&store, &mut session, &first, 3).unwrap();
    assert!(matches!(session.status, Status::Paused));
    assert_eq!(session.tool_calls, 1);
    assert!(session.pending.is_empty());
    let msg = session.messages.last().unwrap();
    assert_eq!(msg["role"], "tool");
    let output: Value = serde_json::from_str(msg["content"].as_str().unwrap()).unwrap();
    assert_eq!(output["lines"][0]["text"], "evidence");
    assert!(
        Store::load(&state, id).is_err(),
        "lock should reject second writer"
    );
    drop(store);
    let (store, mut session) = Store::load(&state, id).unwrap();
    let second = Fake::new(vec![Ok(final_message())]);
    run(&store, &mut session, &second, 3).unwrap();
    assert!(matches!(session.status, Status::Completed));
    assert_eq!(session.tool_calls, 1);
    assert_eq!(session.model_turns, 2);
    assert_eq!(session.prompt_tokens_reported, 30);
    assert_eq!(session.generated_tokens_reported, 7);
    let journal = fs::read_to_string(store.path.join("events.jsonl")).unwrap();
    assert_eq!(
        journal
            .lines()
            .filter(|l| serde_json::from_str::<Value>(l).unwrap()["event"] == "tool_started")
            .count(),
        1
    );
}
#[test]
fn marked_started_operation_is_not_replayed() {
    let (_t, w, state) = setup();
    let mut cfg = settings(&w);
    cfg.profile = "coding".into();
    cfg.allow_write = true;
    let (store, mut session) = Store::create(&state, cfg, "system".into(), "edit".into()).unwrap();
    session.messages.push(json!({"role":"assistant","content":"","tool_calls":[{"function":{"name":"write_file","arguments":{"path":"never.txt","content":"danger of replay"}}}]}));
    session.pending.push(PendingCall {
        name: "write_file".into(),
        arguments: json!({"path":"never.txt","content":"danger of replay"}),
        started: true,
        approved: false,
    });
    store.save(&mut session).unwrap();
    let provider = Fake::new(vec![Ok(final_message())]);
    run(&store, &mut session, &provider, 2).unwrap();
    assert!(!w.join("never.txt").exists());
    let last_tool = session
        .messages
        .iter()
        .find(|m| m["role"] == "tool")
        .unwrap();
    let output: Value = serde_json::from_str(last_tool["content"].as_str().unwrap()).unwrap();
    assert_eq!(output["outcome_unknown"], true);
}
#[test]
fn history_cap_does_not_trim_or_call_provider() {
    let (_t, w, state) = setup();
    let mut cfg = settings(&w);
    cfg.history_bytes = 64;
    let (store, mut session) =
        Store::create(&state, cfg, "system".into(), "x".repeat(256)).unwrap();
    let original = session.messages.clone();
    let fake = Fake::new(vec![]);
    run(&store, &mut session, &fake, 2).unwrap();
    assert!(matches!(session.status, Status::Paused));
    assert_eq!(session.messages, original);
    assert!(fake.histories.borrow().is_empty());
}
#[test]
fn turn_budget_persists_results_for_resumption() {
    let (_t, w, state) = setup();
    let (store, mut session) =
        Store::create(&state, settings(&w), "system".into(), "investigate".into()).unwrap();
    let fake = Fake::new(vec![Ok(tool_message())]);
    run(&store, &mut session, &fake, 1).unwrap();
    assert!(matches!(session.status, Status::Paused));
    assert_eq!(session.tool_calls, 1);
    assert!(session.pending.is_empty());
}

#[test]
fn on_request_write_pauses_until_the_exact_pending_call_is_approved() {
    let (_t, w, state) = setup();
    let mut cfg = settings(&w);
    cfg.profile = "coding".into();
    cfg.allow_write = true;
    cfg.allow_tasks = true;
    cfg.approval_policy = ApprovalPolicy::OnRequest;
    let (store, mut session) =
        Store::create(&state, cfg, "system".into(), "create a file".into()).unwrap();
    let proposal = json!({"done":true,"message":{"role":"assistant","content":"","tool_calls":[{"function":{"name":"write_file","arguments":{"path":"approved.txt","content":"yes"}}}]}});
    let first = Fake::new(vec![Ok(proposal)]);
    run(&store, &mut session, &first, 2).unwrap();
    assert!(matches!(session.status, Status::Paused));
    assert_eq!(session.tool_calls, 0);
    assert!(!w.join("approved.txt").exists());
    assert_eq!(session.pending.len(), 1);
    assert!(!session.pending[0].started);
    assert!(!session.pending[0].approved);

    session.pending[0].approved = true;
    store.save(&mut session).unwrap();
    let second = Fake::new(vec![Ok(final_message())]);
    run(&store, &mut session, &second, 2).unwrap();
    assert_eq!(fs::read_to_string(w.join("approved.txt")).unwrap(), "yes");
    assert!(matches!(session.status, Status::Completed));
    assert_eq!(session.tool_calls, 1);
}
