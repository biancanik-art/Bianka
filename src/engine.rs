use crate::{
    provider::Provider,
    session::{ApprovalPolicy, PendingCall, Session, Status, Store},
    tools::{Workspace, definitions},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::time::Instant;

const MAX_CALLS_PER_RESPONSE: usize = 16;
const MAX_CALL_ARGUMENT_BYTES: usize = 1024 * 1024 + 64 * 1024;

pub fn console_text(value: &str) -> String {
    value
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}

fn parse_response(response: &Value) -> Result<(Value, Vec<PendingCall>)> {
    if let Some(error) = response["bianka_compat_error"].as_str() {
        anyhow::bail!("{error}");
    }
    ensure!(
        response.get("done").and_then(Value::as_bool) == Some(true),
        "model response did not complete"
    );
    ensure!(
        response.get("done_reason").and_then(Value::as_str) != Some("length"),
        "model response hit its output limit; no partial tool calls executed"
    );
    let mut message = response
        .get("message")
        .cloned()
        .context("missing assistant message")?;
    ensure!(
        message["role"] == "assistant",
        "response role was not assistant"
    );
    if message.get("content").is_none() {
        message["content"] = json!("");
    }
    ensure!(
        message["content"].is_string(),
        "assistant content must be a string"
    );
    let mut pending = Vec::new();
    if let Some(calls) = message.get_mut("tool_calls")
        && !calls.is_null()
    {
        let calls = calls
            .as_array_mut()
            .context("tool_calls was not an array")?;
        ensure!(
            calls.len() <= MAX_CALLS_PER_RESPONSE,
            "too many tool calls in a model turn (maximum {MAX_CALLS_PER_RESPONSE})"
        );
        for call in calls {
            let function = call
                .get_mut("function")
                .and_then(Value::as_object_mut)
                .context("missing function object")?;
            let name = function
                .get("name")
                .and_then(Value::as_str)
                .context("missing function name")?
                .to_string();
            ensure!(!name.is_empty() && name.len() <= 128, "invalid tool name");
            let raw = function
                .get("arguments")
                .context("missing tool arguments")?;
            let arguments = if let Some(s) = raw.as_str() {
                serde_json::from_str::<Value>(s).context("invalid JSON arguments")?
            } else {
                raw.clone()
            };
            ensure!(
                arguments.is_object(),
                "tool arguments must be a JSON object"
            );
            ensure!(
                serde_json::to_vec(&arguments)?.len() <= MAX_CALL_ARGUMENT_BYTES,
                "tool arguments exceed limit"
            );
            function.insert("arguments".to_string(), arguments.clone());
            pending.push(PendingCall {
                name,
                arguments,
                started: false,
                approved: false,
            });
        }
    }
    ensure!(
        !pending.is_empty() || !message["content"].as_str().unwrap_or("").trim().is_empty(),
        "empty model response without tool calls"
    );
    Ok((message, pending))
}

fn pause(store: &Store, session: &mut Session, reason: String) -> Result<()> {
    session.status = Status::Paused;
    session.pause_reason = Some(reason.clone());
    store.save(session)?;
    store.event("session_paused", json!({"reason":reason}))?;
    Ok(())
}

/// A model turn is persisted before any tool executes. An interrupted Started
/// operation is not replayed; its outcome must be verified before proceeding.
fn changes_host(name: &str) -> bool {
    matches!(
        name,
        "write_file" | "replace_text" | "create_directory" | "run_task" | "run_process"
    )
}

fn drain_pending(
    store: &Store,
    session: &mut Session,
    workspace: &Workspace,
    mcp: Option<&crate::mcp::Client>,
) -> Result<bool> {
    while !session.pending.is_empty() {
        let call = session.pending[0].clone();
        let start = Instant::now();
        let output = if call.started {
            store.event("tool_interrupted",json!({"name":call.name,"arguments":call.arguments,"outcome":"unknown; not replayed"}))?;
            json!({"ok":false,"error":"A previous process stopped after this operation was marked started. It may or may not have executed; not replayed. Verify current state before retrying.","outcome_unknown":true})
        } else {
            if changes_host(&call.name)
                && session.settings.approval_policy == ApprovalPolicy::OnRequest
                && !call.approved
            {
                let reason = format!(
                    "approval required for {} with arguments {}; use /approve or /deny",
                    call.name, call.arguments
                );
                pause(store, session, reason.clone())?;
                store.event(
                    "tool_approval_requested",
                    json!({"name":call.name,"arguments":call.arguments}),
                )?;
                eprintln!("[approval] {}", console_text(&reason));
                return Ok(false);
            }
            session.pending[0].started = true;
            store.save(session)?;
            store.event(
                "tool_started",
                json!({"name":call.name,"arguments":call.arguments}),
            )?;
            eprintln!("[tool] {}", console_text(&call.name));
            if session.settings.tools_enabled {
                if let Some(key) = call.name.strip_prefix("mcp_") {
                    mcp.context("MCP unavailable")
                        .and_then(|client| client.call(key, &call.arguments))
                        .unwrap_or_else(|e| json!({"ok":false,"error":e.to_string()}))
                } else if matches!(call.name.as_str(), "run_task" | "run_process")
                    && session.settings.allow_tasks
                    && session.settings.allow_write
                    && session.settings.profile == "coding"
                {
                    if call.name == "run_process" {
                        crate::terminal::execute(workspace.root(), &call.arguments)
                    } else {
                        crate::tasks::execute(workspace.root(), &call.arguments)
                    }
                } else {
                    workspace.execute_with_output(&call.name, &call.arguments, Some(&store.path))
                }
            } else {
                json!({"ok":false,"error":"tool execution is disabled for this session"})
            }
        };
        let ok = output["ok"].as_bool().unwrap_or(false);
        let content = serde_json::to_string(&output)?;
        session
            .messages
            .push(json!({"role":"tool","tool_name":call.name,"content":content}));
        session.pending.remove(0);
        session.tool_calls += 1;
        store.save(session)?;
        // The snapshot is authoritative for completed tool results; the event log
        // is supplementary and may have a missing tail after sudden power loss.
        store.event("tool_finished",json!({"name":call.name,"ok":ok,"elapsed_ms":start.elapsed().as_millis() as u64,"result":output}))?;
        eprintln!(
            "[tool] {} {} ({} ms)",
            console_text(&call.name),
            if ok { "ok" } else { "error" },
            start.elapsed().as_millis()
        );
    }
    Ok(true)
}

/// Run until final answer, a configured budget, or a recoverable provider error.
/// No session compaction/truncation is performed by this harness.
pub fn run<P: Provider>(
    store: &Store,
    session: &mut Session,
    provider: &P,
    max_turns: u32,
) -> Result<()> {
    run_with_mcp(store, session, provider, max_turns, None)
}

pub fn run_with_mcp<P: Provider>(
    store: &Store,
    session: &mut Session,
    provider: &P,
    max_turns: u32,
    mcp: Option<&crate::mcp::Client>,
) -> Result<()> {
    ensure!(
        max_turns > 0 && max_turns <= 1000,
        "max_turns must be 1..1000"
    );
    ensure!(
        !matches!(session.status, Status::Completed),
        "session is completed; use continue to add another user message"
    );
    let workspace = Workspace::new(
        &session.settings.workspace,
        session.settings.allow_write && session.settings.profile == "coding",
    )?;
    ensure!(
        workspace.root() == session.settings.workspace,
        "workspace canonical path changed; refusing to run"
    );
    let mcp = mcp.filter(|_| {
        session.settings.tools_enabled
            && session.settings.profile == "coding"
            && !session.settings.cloud_authorized
            && session.settings.backend == crate::provider::Backend::Ollama
    });
    let mut tool_defs = if session.settings.tools_enabled {
        definitions(session.settings.allow_write && session.settings.profile == "coding")
    } else {
        vec![]
    };
    if session.settings.tools_enabled
        && session.settings.allow_tasks
        && session.settings.allow_write
        && session.settings.profile == "coding"
    {
        tool_defs.push(crate::tasks::definition());
        tool_defs.push(crate::terminal::definition());
    }
    if session.settings.tools_enabled && session.settings.profile == "dfir" {
        tool_defs.extend(crate::dfir::definitions());
    }
    if let Some(client) = mcp {
        tool_defs.extend(client.definitions());
    }
    session.status = Status::Running;
    session.pause_reason = None;
    store.save(session)?;
    store.event(
        "run_started",
        json!({"max_turns":max_turns,"history_bytes":session.settings.history_bytes}),
    )?;
    for _ in 0..max_turns {
        if !drain_pending(store, session, &workspace, mcp)? {
            return Ok(());
        }
        let size = serde_json::to_vec(&session.messages)?.len();
        if size > session.settings.history_bytes {
            let reason = format!(
                "history is {size} serialized bytes, exceeding configured {} byte limit; no messages dropped. Resume with a larger --history-bytes or start a focused session.",
                session.settings.history_bytes
            );
            pause(store, session, reason.clone())?;
            eprintln!("[paused] {reason}");
            return Ok(());
        }
        let begin = Instant::now();
        let turn = session.model_turns + 1;
        store.event("model_request",json!({"turn":turn,"model":session.settings.model,"message_count":session.messages.len(),"history_bytes":size}))?;
        eprintln!(
            "[model] turn {turn}; {} messages; {size} history bytes",
            session.messages.len()
        );
        let response = match provider.chat(
            &session.settings.model,
            &session.messages,
            &tool_defs,
            session.settings.num_ctx,
        ) {
            Ok(value) => value,
            Err(error) => {
                let reason = format!("provider error: {error:#}");
                pause(store, session, reason.clone())?;
                eprintln!("[paused] {}", console_text(&reason));
                return Ok(());
            }
        };
        let prompt_tokens = response["prompt_eval_count"].as_u64();
        let generated_tokens = response["eval_count"].as_u64();
        for (label, count, field) in [
            ("prompt", prompt_tokens, "prompt_eval_duration"),
            ("generation", generated_tokens, "eval_duration"),
        ] {
            if let (Some(tokens), Some(ns)) = (count, response[field].as_u64())
                && ns > 0
            {
                let rate = tokens as f64 * 1e9 / ns as f64;
                eprintln!("[speed] {label} {rate:.2} tokens/s ({tokens} tokens)");
            }
        }
        session.prompt_tokens_reported = session
            .prompt_tokens_reported
            .saturating_add(prompt_tokens.unwrap_or(0));
        session.generated_tokens_reported = session
            .generated_tokens_reported
            .saturating_add(generated_tokens.unwrap_or(0));
        session.model_turns += 1;
        store.event("model_response",json!({"turn":turn,"elapsed_ms":begin.elapsed().as_millis() as u64,"prompt_tokens":prompt_tokens,"generated_tokens":generated_tokens,"done_reason":response["done_reason"],"protocol":response["bianka_protocol"],"reasoning":response["bianka_reasoning"]}))?;
        let (message, pending) = match parse_response(&response) {
            Ok(value) => value,
            Err(error) => {
                // Preserve rejected response for diagnostics without executing it or
                // inserting malformed messages into the model's conversation.
                store.event(
                    "model_response_rejected",
                    json!({"response":response,"error":format!("{error:#}")}),
                )?;
                let reason = format!("invalid or incomplete model response: {error:#}");
                pause(store, session, reason.clone())?;
                eprintln!("[paused] {}", console_text(&reason));
                return Ok(());
            }
        };
        let answer = message["content"].as_str().unwrap_or("").to_string();
        if !pending.is_empty() && !session.settings.tools_enabled {
            let reason = "model returned tool calls while tools were disabled".to_string();
            store.event(
                "model_response_rejected",
                json!({"response":response,"error":reason}),
            )?;
            pause(store, session, reason.clone())?;
            eprintln!("[paused] {reason}");
            return Ok(());
        }
        session.messages.push(message);
        session.pending = pending;
        if session.pending.is_empty() {
            session.status = Status::Completed;
            store.save(session)?;
            store.event(
                "session_completed",
                json!({"model_turns":session.model_turns,"tool_calls":session.tool_calls}),
            )?;
            crate::art::assistant_answer(&console_text(&answer), false);
            return Ok(());
        }
        store.save(session)?;
        if !answer.trim().is_empty() {
            crate::art::assistant_answer(&console_text(&answer), true);
        }
    }
    if !drain_pending(store, session, &workspace, mcp)? {
        return Ok(());
    }
    let reason = format!("model turn budget reached ({max_turns}); resume to continue");
    pause(store, session, reason.clone())?;
    eprintln!("[paused] {reason}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parse_calls_preserves_thinking_and_normalizes_arguments() {
        let response = json!({"done":true,"message":{"role":"assistant","content":"","thinking":"plan","tool_calls":[{"function":{"name":"read_file","arguments":"{\"path\":\"a.log\"}"}}]}});
        let (message, pending) = parse_response(&response).unwrap();
        assert_eq!(message["thinking"], "plan");
        assert_eq!(pending[0].arguments["path"], "a.log");
        assert_eq!(
            message["tool_calls"][0]["function"]["arguments"]["path"],
            "a.log"
        );
    }
    #[test]
    fn reject_partial_bad_and_empty() {
        for response in [
            json!({"done":false,"message":{"role":"assistant","content":"a"}}),
            json!({"done":true,"done_reason":"length","message":{"role":"assistant","content":"a"}}),
            json!({"done":true,"message":{"role":"assistant","content":"","tool_calls":[{"function":{"name":"read_file","arguments":"bad"}}]}}),
            json!({"done":true,"message":{"role":"assistant","content":""}}),
        ] {
            assert!(parse_response(&response).is_err());
        }
    }
}
