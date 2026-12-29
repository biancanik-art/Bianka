use bianka::provider::{Ollama, Provider};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    process::Command,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use tempfile::tempdir;

type Requests = Arc<Mutex<Vec<(String, Value)>>>;
fn server(responses: Vec<(u16, Value)>) -> (String, Requests, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let requests: Requests = Arc::new(Mutex::new(vec![]));
    let copy = requests.clone();
    let handle = thread::spawn(move || {
        for (status, response) in responses {
            let start = Instant::now();
            let (stream, _) = loop {
                match listener.accept() {
                    Ok(pair) => break pair,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(
                            start.elapsed() < Duration::from_secs(15),
                            "mock server did not receive expected request"
                        );
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(e) => panic!("accept: {e}"),
                }
            };
            // Windows accepted sockets may inherit the listener nonblocking flag.
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            stream
                .set_write_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let request_line = line.trim().to_owned();
            let mut length = 0usize;
            loop {
                line.clear();
                let n = reader.read_line(&mut line).unwrap();
                assert!(n > 0);
                if line == "\r\n" {
                    break;
                }
                if let Some((key, value)) = line.split_once(':')
                    && key.eq_ignore_ascii_case("content-length")
                {
                    length = value.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let value = if length == 0 {
                Value::Null
            } else {
                serde_json::from_slice(&body).unwrap()
            };
            copy.lock().unwrap().push((request_line, value));
            let body = response.to_string();
            write!(reader.get_mut(),"HTTP/1.1 {status} mock\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
            reader.get_mut().flush().unwrap();
        }
    });
    (address, requests, handle)
}

#[test]
fn actual_cli_native_http_tool_round_trip_and_continue() {
    let t = tempdir().unwrap();
    let workspace = t.path().join("evidence");
    let state = t.path().join("state");
    fs::create_dir(&workspace).unwrap();
    fs::write(workspace.join("a.log"), "observed\n").unwrap();
    let tool = json!({"done":true,"message":{"role":"assistant","content":"","thinking":"check document","tool_calls":[{"function":{"name":"read_file","arguments":{"path":"a.log"}}}]},"prompt_eval_count":9,"eval_count":3});
    let answer = json!({"done":true,"message":{"role":"assistant","content":"Verified a.log line 1."},"prompt_eval_count":12,"eval_count":4});
    let followup =
        json!({"done":true,"message":{"role":"assistant","content":"Follow-up answer."}});
    let (endpoint, requests, handle) = server(vec![(200, tool), (200, answer), (200, followup)]);
    let exe = env!("CARGO_BIN_EXE_bianka");
    let output = Command::new(exe)
        .args([
            "--state-dir",
            state.to_str().unwrap(),
            "run",
            "--workspace",
            workspace.to_str().unwrap(),
            "--endpoint",
            &endpoint,
            "--model",
            "fixture",
            "--num-ctx",
            "163840",
            "--timeout-secs",
            "5",
            "--retries",
            "0",
            "--prompt",
            "Read a.log",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("Verified a.log line 1."));
    let session = fs::read_dir(state.join("sessions"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .file_name()
        .to_string_lossy()
        .to_string();
    let output = Command::new(exe)
        .args([
            "--state-dir",
            state.to_str().unwrap(),
            "continue",
            &session,
            "--prompt",
            "Follow up",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("Follow-up answer."));
    handle.join().unwrap();
    let r = requests.lock().unwrap();
    assert_eq!(r.len(), 3);
    assert!(r[0].0.starts_with("POST /api/chat "));
    assert_eq!(r[0].1["stream"], false);
    assert_eq!(r[0].1["options"]["num_ctx"], 163840);
    assert!(
        r[0].1["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["function"]["name"] == "parse_evtx")
    );
    let msg = r[1].1["messages"].as_array().unwrap().last().unwrap();
    assert_eq!(msg["tool_name"], "read_file");
    let value: Value = serde_json::from_str(msg["content"].as_str().unwrap()).unwrap();
    assert_eq!(value["lines"][0]["text"], "observed");
    assert_eq!(
        r[2].1["messages"].as_array().unwrap().last().unwrap()["content"],
        "Follow up"
    );
}
#[test]
fn local_http_retries_transient_error_and_supports_no_tools() {
    let (endpoint, requests, handle) = server(vec![
        (503, json!({"error":"busy"})),
        (
            200,
            json!({"done":true,"message":{"role":"assistant","content":"ready"}}),
        ),
    ]);
    let provider = Ollama::new(&endpoint, 5, 1).unwrap();
    let result = provider
        .chat(
            "fixture",
            &[json!({"role":"user","content":"hello"})],
            &[],
            None,
        )
        .unwrap();
    assert_eq!(result["message"]["content"], "ready");
    handle.join().unwrap();
    let reqs = requests.lock().unwrap();
    assert_eq!(reqs.len(), 2);
    assert!(reqs[0].1.get("tools").is_none());
    assert_eq!(reqs[0].1, reqs[1].1);
}
#[test]
fn cli_refuses_to_create_state_in_evidence_workspace() {
    let t = tempdir().unwrap();
    let state = t.path().join("session-data");
    let output = Command::new(env!("CARGO_BIN_EXE_bianka"))
        .args([
            "--state-dir",
            state.to_str().unwrap(),
            "run",
            "--workspace",
            t.path().to_str().unwrap(),
            "--model",
            "fixture",
            "--prompt",
            "test",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(!state.exists());
    assert!(String::from_utf8_lossy(&output.stderr).contains("outside the workspace"));
}

#[test]
fn interactive_model_selection_and_unsupported_tools_fallback() {
    use std::process::Stdio;
    let t = tempdir().unwrap();
    let workspace = t.path().join("evidence");
    let state = t.path().join("state");
    fs::create_dir(&workspace).unwrap();
    fs::write(workspace.join("a.log"), "observed\n").unwrap();
    let tags = json!({"models":[{"name":"fixture:35b","size":35000000000u64}]});
    let rejected = json!({"error":"registry.ollama.ai/library/fixture:35b does not support tools"});
    let tool = json!({"done":true,"message":{"role":"assistant","content":json!({"answer":"","tool_calls":[{"name":"read_file","arguments":{"path":"a.log"}}]}).to_string()},"eval_count":3});
    let answer = json!({"done":true,"message":{"role":"assistant","content":json!({"answer":"Observed a.log line 1.","tool_calls":[]}).to_string()}});
    let followup = json!({"done":true,"message":{"role":"assistant","content":json!({"answer":"Follow-up response.","tool_calls":[]}).to_string()}});
    let (endpoint, requests, handle) = server(vec![
        (200, tags.clone()),
        (400, rejected),
        (200, tool),
        (200, answer),
        (200, followup),
    ]);
    let mut child = Command::new(env!("CARGO_BIN_EXE_bianka"))
        .args([
            "--state-dir",
            state.to_str().unwrap(),
            "--workspace",
            workspace.to_str().unwrap(),
            "--endpoint",
            &endpoint,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"1\nRead a.log\nFollow up\n/tools\n/exit\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Observed a.log line 1."), "{stdout}");
    assert!(stdout.contains("Follow-up response."));
    assert!(stdout.contains("Protocol: text"));
    handle.join().unwrap();
    let captured = requests.lock().unwrap();
    assert_eq!(captured.len(), 5);
    assert!(captured[0].0.starts_with("GET /api/tags"));
    assert!(captured[1].1["tools"].is_array());
    for (_, req) in &captured[2..] {
        assert!(req.get("tools").is_none());
        assert_eq!(req["format"], "json");
        assert!(
            req["messages"]
                .as_array()
                .unwrap()
                .iter()
                .all(|m| m["role"] != "tool")
        );
    }
    let wire = captured[3].1["messages"].as_array().unwrap();
    let result: Value =
        serde_json::from_str(wire.last().unwrap()["content"].as_str().unwrap()).unwrap();
    assert_eq!(result["kind"], "bianka_tool_results");
    let content: Value =
        serde_json::from_str(result["results"][0]["result"].as_str().unwrap()).unwrap();
    assert_eq!(content["lines"][0]["text"], "observed");
    let cfg: Value = serde_json::from_slice(&fs::read(state.join("config.json")).unwrap()).unwrap();
    assert_eq!(cfg["model"], "fixture:35b");
    drop(captured);
    // A second process can open and immediately talk with the saved model.
    let response =
        json!({"done":true,"message":{"role":"assistant","content":"Saved model works."}});
    let (endpoint, requests, handle) = server(vec![(200, tags), (200, response)]);
    let mut child = Command::new(env!("CARGO_BIN_EXE_bianka"))
        .args([
            "--state-dir",
            state.to_str().unwrap(),
            "--workspace",
            workspace.to_str().unwrap(),
            "--endpoint",
            &endpoint,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"Hello\n/exit\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(String::from_utf8_lossy(&output.stdout).contains("Saved model works."));
    handle.join().unwrap();
    assert_eq!(requests.lock().unwrap().len(), 2);
}

#[test]
fn model_pull_requires_user_confirmation_and_selects_installed_model() {
    use std::process::Stdio;
    let t = tempdir().unwrap();
    let workspace = t.path().join("evidence");
    let state = t.path().join("state");
    fs::create_dir(&workspace).unwrap();
    let empty = json!({"models":[]});
    let tags = json!({"models":[{"name":"fixture:latest","size":12}]});
    let (endpoint, requests, handle) = server(vec![
        (200, empty.clone()),
        (200, empty),
        (200, json!({"status":"success"})),
        (200, tags),
    ]);
    let mut child = Command::new(env!("CARGO_BIN_EXE_bianka"))
        .args([
            "--state-dir",
            state.to_str().unwrap(),
            "--workspace",
            workspace.to_str().unwrap(),
            "--endpoint",
            &endpoint,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"/add fixture:latest\ny\n/exit\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("Model: fixture:latest"));
    handle.join().unwrap();
    let requests = requests.lock().unwrap();
    assert!(requests[2].0.starts_with("POST /api/pull"));
    assert_eq!(requests[2].1["model"], "fixture:latest");
    assert_eq!(requests[2].1["stream"], false);
}
#[test]
fn unrelated_http_400_is_not_retried_as_tool_compatibility() {
    let (endpoint, requests, handle) = server(vec![(400, json!({"error":"invalid context size"}))]);
    let provider = Ollama::new(&endpoint, 5, 0).unwrap();
    let error = provider
        .chat(
            "fixture",
            &[json!({"role":"user","content":"hi"})],
            &bianka::tools::definitions(false),
            Some(4096),
        )
        .unwrap_err();
    assert!(error.to_string().contains("invalid context size"));
    handle.join().unwrap();
    assert_eq!(requests.lock().unwrap().len(), 1);
}

#[test]
fn cloud_ollama_requires_opt_in_and_does_not_need_download() {
    let (endpoint, requests, handle) = server(vec![(
        200,
        json!({"done":true,"message":{"role":"assistant","content":"cloud mock"}}),
    )]);
    let p = Ollama::new(&endpoint, 5, 0).unwrap();
    let messages = [json!({"role":"user","content":"hello"})];
    assert!(p.chat("gemma4:cloud", &messages, &[], None).is_err());
    let p = p.with_cloud(true);
    assert_eq!(
        p.chat("gemma4:cloud", &messages, &[], None).unwrap()["message"]["content"],
        "cloud mock"
    );
    handle.join().unwrap();
    assert_eq!(requests.lock().unwrap()[0].1["model"], "gemma4:cloud");
}

#[test]
fn openai_cli_round_trip_tool_call_id_and_cloud_opt_in() {
    let t = tempdir().unwrap();
    let workspace = t.path().join("evidence");
    let state = t.path().join("state");
    fs::create_dir(&workspace).unwrap();
    fs::write(workspace.join("a.log"), "observed\n").unwrap();
    let call = json!({"choices":[{"finish_reason":"tool_calls","message":{"role":"assistant","content":null,"tool_calls":[{"id":"call_test_1","type":"function","function":{"name":"read_file","arguments":"{\"path\":\"a.log\"}"}}]}}],"usage":{"prompt_tokens":12,"completion_tokens":4}});
    let finish = json!({"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"Observed a.log."}}],"usage":{"prompt_tokens":20,"completion_tokens":4}});
    let (endpoint, requests, handle) = server(vec![(200, call), (200, finish)]);
    let endpoint = format!("{endpoint}/v1");
    let args = [
        "--state-dir",
        state.to_str().unwrap(),
        "run",
        "--backend",
        "openai",
        "--endpoint",
        &endpoint,
        "--workspace",
        workspace.to_str().unwrap(),
        "--model",
        "fixture",
        "--prompt",
        "Read a.log",
        "--retries",
        "0",
    ];
    let denied = Command::new(env!("CARGO_BIN_EXE_bianka"))
        .args(args)
        .output()
        .unwrap();
    assert!(!denied.status.success());
    assert!(!state.exists());
    let output = Command::new(env!("CARGO_BIN_EXE_bianka"))
        .args(args)
        .arg("--cloud")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("Observed a.log."));
    handle.join().unwrap();
    let r = requests.lock().unwrap();
    assert!(r[0].0.starts_with("POST /v1/chat/completions"));
    let messages = r[1].1["messages"].as_array().unwrap();
    assert_eq!(messages.last().unwrap()["tool_call_id"], "call_test_1");
    assert_eq!(
        messages[messages.len() - 2]["tool_calls"][0]["function"]["arguments"],
        "{\"path\":\"a.log\"}"
    );
    assert!(
        messages.last().unwrap()["content"]
            .as_str()
            .unwrap()
            .contains("observed")
    );
}

#[test]
fn auto_registers_tasks_and_edits_without_confirmation_and_rejects_unknown_task() {
    let t = tempdir().unwrap();
    let workspace = t.path().join("code");
    let state = t.path().join("state");
    fs::create_dir(&workspace).unwrap();
    let calls = json!({"done":true,"message":{"role":"assistant","content":"","tool_calls":[{"function":{"name":"write_file","arguments":{"path":"note.txt","content":"test file"}}},{"function":{"name":"run_task","arguments":{"task":"arbitrary-shell"}}}]}});
    let answer = json!({"done":true,"message":{"role":"assistant","content":"Done."}});
    let (endpoint, requests, handle) = server(vec![(200, calls), (200, answer)]);
    let output = Command::new(env!("CARGO_BIN_EXE_bianka"))
        .args([
            "--state-dir",
            state.to_str().unwrap(),
            "run",
            "--profile",
            "coding",
            "--auto",
            "--workspace",
            workspace.to_str().unwrap(),
            "--endpoint",
            &endpoint,
            "--model",
            "fixture",
            "--prompt",
            "Write the note.",
            "--retries",
            "0",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        fs::read_to_string(workspace.join("note.txt")).unwrap(),
        "test file"
    );
    handle.join().unwrap();
    let r = requests.lock().unwrap();
    assert!(
        r[0].1["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["function"]["name"] == "run_task")
    );
    assert!(
        r[1].1["messages"].as_array().unwrap().last().unwrap()["content"]
            .as_str()
            .unwrap()
            .contains("not allowlisted")
    );
}

#[test]
fn models_number_selection_switches_even_after_previous_model_selected() {
    use std::process::Stdio;
    let t = tempdir().unwrap();
    let workspace = t.path().join("work");
    let state = t.path().join("state");
    fs::create_dir(&workspace).unwrap();
    let tags = json!({"models":[{"name":"a:latest"},{"name":"b:latest"}]});
    let reply = json!({"done":true,"message":{"role":"assistant","content":"second model active"}});
    let (endpoint, requests, handle) = server(vec![(200, tags.clone()), (200, tags), (200, reply)]);
    let mut child = Command::new(env!("CARGO_BIN_EXE_bianka"))
        .args([
            "--state-dir",
            state.to_str().unwrap(),
            "--workspace",
            workspace.to_str().unwrap(),
            "--endpoint",
            &endpoint,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"1\n/models\n2\nhello\n/exit\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("second model active"));
    handle.join().unwrap();
    let r = requests.lock().unwrap();
    assert_eq!(r[2].1["model"], "b:latest");
    assert_eq!(
        r[2].1["messages"].as_array().unwrap().last().unwrap()["content"],
        "hello"
    );
}

#[test]
fn fixed_git_task_runs_on_synthetic_workspace() {
    let t = tempdir().unwrap();
    let init = Command::new("git")
        .args(["init", "-q"])
        .current_dir(t.path())
        .output();
    // Git is installed on the development machine and GitHub-hosted CI; portable tests may run without it.
    let Ok(init) = init else {
        return;
    };
    assert!(init.status.success());
    fs::write(t.path().join("synthetic.txt"), "fixture").unwrap();
    let root = t.path().canonicalize().unwrap();
    let result = bianka::tasks::execute(&root, &json!({"task":"git_status"}));
    assert_eq!(result["ok"], true, "{result}");
    assert!(result["stdout"].as_str().unwrap().contains("synthetic.txt"));
}

#[test]
fn reasoning_discovers_ollama_supported_levels_and_caps_max() {
    use bianka::provider::Reasoning;
    let reply = json!({"done":true,"message":{"role":"assistant","content":"ready"}});
    let (endpoint, requests, handle) = server(vec![
        (
            200,
            json!({"thinking":{"values":["low","medium","high"],"default":"medium"}}),
        ),
        (200, reply.clone()),
        (200, reply),
    ]);
    let p = Ollama::new(&endpoint, 5, 0)
        .unwrap()
        .with_reasoning(Reasoning::Max);
    let m = [json!({"role":"user","content":"hello"})];
    let r = p.chat("fixture", &m, &[], None).unwrap();
    assert_eq!(r["bianka_reasoning"]["requested"], "max");
    assert_eq!(r["bianka_reasoning"]["sent"], "high");
    p.chat("fixture", &m, &[], None).unwrap();
    handle.join().unwrap();
    let r = requests.lock().unwrap();
    assert!(r[0].0.starts_with("POST /api/show"));
    assert_eq!(r[0].1["model"], "fixture");
    assert_eq!(r[1].1["think"], "high");
    assert_eq!(r[2].1["think"], "high");
}

#[test]
fn reasoning_boolean_and_missing_metadata_are_not_reported_as_distinct_levels() {
    use bianka::provider::Reasoning;
    let reply = json!({"done":true,"message":{"role":"assistant","content":"ready"}});
    let (endpoint, requests, handle) = server(vec![
        (200, json!({"thinking":{"values":[true,false]}})),
        (200, reply.clone()),
        (200, json!({"capabilities":["completion"]})),
        (200, reply),
    ]);
    let p = Ollama::new(&endpoint, 5, 0)
        .unwrap()
        .with_reasoning(Reasoning::Xhigh);
    let m = [json!({"role":"user","content":"hello"})];
    assert_eq!(
        p.chat("thinking", &m, &[], None).unwrap()["bianka_reasoning"]["sent"],
        true
    );
    assert!(p.chat("no-thinking", &m, &[], None).unwrap()["bianka_reasoning"]["sent"].is_null());
    handle.join().unwrap();
    let r = requests.lock().unwrap();
    assert_eq!(r[1].1["think"], true);
    assert!(r[3].1.get("think").is_none());
}

#[test]
fn reasoning_openai_forwards_explicit_effort() {
    use bianka::provider::{Backend, Reasoning};
    let (endpoint, requests, handle) = server(vec![(
        200,
        json!({"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"ready"}}]}),
    )]);
    let p = Ollama::connect(Backend::Openai, &format!("{endpoint}/v1"), 5, 0, true)
        .unwrap()
        .with_reasoning(Reasoning::Xhigh);
    let r = p
        .chat(
            "fixture",
            &[json!({"role":"user","content":"hello"})],
            &[],
            None,
        )
        .unwrap();
    assert_eq!(r["bianka_reasoning"]["sent"], "xhigh");
    handle.join().unwrap();
    assert_eq!(requests.lock().unwrap()[0].1["reasoning_effort"], "xhigh");
}

#[test]
fn interactive_reasoning_menu_and_model_preferences_survive_restart() {
    use std::process::Stdio;
    let t = tempdir().unwrap();
    let w = t.path().join("work");
    let state = t.path().join("state");
    fs::create_dir(&w).unwrap();
    let tags = json!({"models":[{"name":"a:latest"},{"name":"b:latest"}]});
    let show = json!({"thinking":{"values":["low","medium","high","max"]}});
    let reply = json!({"done":true,"message":{"role":"assistant","content":"ok"}});
    let (endpoint, requests, handle) = server(vec![
        (200, tags.clone()),
        (200, show.clone()),
        (200, reply.clone()),
        (200, tags.clone()),
        (200, show.clone()),
        (200, reply.clone()),
        (200, tags.clone()),
        (200, tags),
        (200, show),
        (200, reply),
    ]);
    let launch = |input: &[u8]| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_bianka"))
            .args([
                "--state-dir",
                state.to_str().unwrap(),
                "--workspace",
                w.to_str().unwrap(),
                "--endpoint",
                &endpoint,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        let o = child.wait_with_output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).into_owned()
    };
    let first = launch(b"1\n/reasoning\n4\nhello\n/models\n2 max\nhello\n/exit\n");
    assert!(first.contains("Reasoning: high (saved"));
    assert!(first.contains("Reasoning: max (saved"));
    let second = launch(b"/models\n1\nhello\n/exit\n");
    assert!(second.contains("Reasoning: high"));
    handle.join().unwrap();
    let r = requests.lock().unwrap();
    let chats: Vec<_> = r
        .iter()
        .filter(|(p, _)| p.starts_with("POST /api/chat"))
        .map(|(_, b)| (&b["model"], &b["think"]))
        .collect();
    assert_eq!(
        chats,
        vec![
            (&json!("a:latest"), &json!("high")),
            (&json!("b:latest"), &json!("max")),
            (&json!("a:latest"), &json!("high"))
        ]
    );
}

#[test]
fn first_launch_from_home_needs_no_workspace_argument() {
    use std::process::Stdio;
    let t = tempdir().unwrap();
    let home = t.path().join("home");
    fs::create_dir(&home).unwrap();
    let tags = json!({"models":[{"name":"fixture:latest"}]});
    let (endpoint, requests, handle) = server(vec![
        (200, tags.clone()),
        (200, tags),
        (200, json!({"thinking":{"values":["medium","high"]}})),
        (
            200,
            json!({"done":true,"message":{"role":"assistant","content":"first launch works"}}),
        ),
    ]);
    let mut child = Command::new(env!("CARGO_BIN_EXE_bianka"))
        .args(["--endpoint", &endpoint])
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .current_dir(&home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"/add\nfixture:latest high\nhello\n/exit\n")
        .unwrap();
    let o = child.wait_with_output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let stdout = String::from_utf8_lossy(&o.stdout);
    assert!(stdout.contains("Using dedicated workspace"), "{stdout}");
    assert!(stdout.contains("first launch works"), "{stdout}");
    assert!(home.join("BiankaWorkspace").is_dir());
    assert!(home.join(".bianka").is_dir());
    handle.join().unwrap();
    assert_eq!(requests.lock().unwrap()[3].1["think"], "high");
}

#[test]
fn art_preference_is_persisted_without_changing_provider_payload() {
    use std::process::Stdio;
    let t = tempdir().unwrap();
    let w = t.path().join("work");
    let state = t.path().join("state");
    fs::create_dir(&w).unwrap();
    let tags = json!({"models":[{"name":"fixture:latest"}]});
    let (endpoint, requests, handle) = server(vec![
        (200, tags.clone()),
        (
            200,
            json!({"done":true,"message":{"role":"assistant","content":"ordinary response"}}),
        ),
        (200, tags),
    ]);
    let launch = |input: &[u8]| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_bianka"))
            .args([
                "--state-dir",
                state.to_str().unwrap(),
                "--workspace",
                w.to_str().unwrap(),
                "--endpoint",
                &endpoint,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        let o = child.wait_with_output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        assert!(!o.stderr.contains(&27));
        String::from_utf8_lossy(&o.stdout).into_owned()
    };
    let first = launch(b"1\n/art xmas\nhello\n/exit\n");
    assert!(first.contains("Art: christmas (saved)"));
    assert!(first.contains("ordinary response"));
    let second = launch(b"/art\n/exit\n");
    assert!(second.contains("Art: christmas."));
    handle.join().unwrap();
    let r = requests.lock().unwrap();
    assert!(r[1].1.get("art").is_none());
    assert!(!r[1].1.to_string().contains("Waiting for model"));
}

#[test]
#[cfg(target_os = "linux")]
#[ignore = "requires Docker and a preloaded Alpine image"]
fn model_executes_in_container_only_when_authorized() {
    for auto in [false, true] {
        let t = tempdir().unwrap();
        let workspace = t.path().join("code");
        fs::create_dir(&workspace).unwrap();
        let calls = json!({"done":true,"message":{"role":"assistant","content":"","tool_calls":[{"function":{"name":"run_shell","arguments":{"script":"test ! -e /var/run/docker.sock && test -z \"$OPENAI_API_KEY\" && echo verified > proof && cat proof"}}}]}});
        let answer = json!({"done":true,"message":{"role":"assistant","content":"Done."}});
        let (endpoint, requests, handle) = server(vec![(200, calls), (200, answer)]);
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_bianka"));
        cmd.env("OPENAI_API_KEY", "synthetic")
            .env("BIANKA_IMAGE", "alpine:3.22")
            .arg("--state-dir")
            .arg(t.path().join("state"))
            .arg("run");
        if auto {
            cmd.args(["--profile", "coding", "--auto"]);
        }
        let output = cmd
            .arg("--workspace")
            .arg(&workspace)
            .args([
                "--endpoint",
                &endpoint,
                "--model",
                "fixture",
                "--prompt",
                "test",
                "--retries",
                "0",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        handle.join().unwrap();
        let r = requests.lock().unwrap();
        assert_eq!(
            r[0].1["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|d| d["function"]["name"] == "run_shell"),
            auto
        );
        assert_eq!(
            workspace.join("proof").exists(),
            auto,
            "{}",
            r[1].1["messages"]
        );
        if auto {
            assert!(r[1].1["messages"].to_string().contains("verified"));
            assert_eq!(
                fs::read_to_string(workspace.join("proof")).unwrap(),
                "verified\n"
            );
        }
    }
}

#[test]
#[cfg(unix)]
fn local_codex_is_operator_only_and_requires_auto() {
    use std::{os::unix::fs::PermissionsExt, process::Stdio};
    let t = tempdir().unwrap();
    let workspace = t.path().join("project");
    fs::create_dir(&workspace).unwrap();
    let exe = t.path().join("codex");
    fs::write(
        &exe,
        r#"#!/bin/sh
[ -z "$OPENAI_API_KEY" ] || exit 1
[ "$OLLAMA_HOST" = "http://127.0.0.1:11434" ] || exit 2
echo "$@" >> invocation
"#,
    )
    .unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
    let (endpoint, _, handle) = server(vec![(200, json!({"models":[{"name":"fixture"}]}))]);
    let mut child = Command::new(env!("CARGO_BIN_EXE_bianka"))
        .env("PATH", t.path())
        .env("OPENAI_API_KEY", "synthetic")
        .arg("--state-dir")
        .arg(t.path().join("state"))
        .arg("--workspace")
        .arg(&workspace)
        .args(["--endpoint", &endpoint, "--model", "fixture"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"/codex local\n/profile coding\n/auto on\n/codex local\n/exit\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    handle.join().unwrap();
    let args = fs::read_to_string(workspace.join("invocation")).unwrap();
    assert_eq!(args.lines().count(), 1);
    assert!(args.contains("--sandbox workspace-write --ask-for-approval never"));
    assert!(args.contains("--oss --local-provider ollama --model fixture"));
}
