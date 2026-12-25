use anyhow::{Context, Result};
use serde_json::Value;
use std::collections::HashMap;
use std::process::Stdio;
use tokio::io::{AsyncWriteExt, BufReader};

const CODEX_STDOUT_BUF_CAPACITY: usize = 64 * 1024;

use crate::backend::{
    AgentEvent, IdleWatch, LossyLines, MemoryHandle, PidGuard, PoolState, PumpEnd, StageClock,
    StageInvocation, StageOutcome, build_cli_command, format_idle_notice, format_idle_timeout, kill_process_tree,
    pump_stdout, reap_child, spawn_stderr_drain,
};
use crate::model::{AgentRoleKind, HandoffTrigger, SandboxMode, TokenUsage};

pub fn format_codex_prompt(inv: &StageInvocation<'_>) -> String {
    if inv.node.ultracode {
        format!(
            "[ULTRACODE MODE: Perform deep verification, edge-case audit, and full correctness checks.]\n\n{}",
            inv.prompt
        )
    } else {
        inv.prompt.to_string()
    }
}

pub fn build_codex_args(
    inv: &StageInvocation<'_>,
) -> Vec<String> {
    let mut args = vec!["exec".to_string()];

    let is_review_mode = inv.node.kind == AgentRoleKind::Reviewer
        && inv.node.trigger == HandoffTrigger::AutoOnDiff;
    let resume_thread_id = if !is_review_mode {
        inv.memory.and_then(|m| m.codex_thread_id.as_deref())
    } else {
        None
    };

    // Parent `codex exec` options that are not repeated on `resume` / `review` subcommands.
    args.extend(["--color".to_string(), "never".to_string()]);
    match inv.node.sandbox {
        _ if inv.node.chat => args.extend(crate::chat::codex_exec_args()),
        SandboxMode::ReadOnly => {
            args.extend(["-s".to_string(), "read-only".to_string()]);
        }
        SandboxMode::GitWorktree | SandboxMode::MainWorkspace => {
            if inv.config.safety.bypass_permissions {
                args.push("--dangerously-bypass-approvals-and-sandbox".to_string());
            } else {
                args.extend(["-s".to_string(), "workspace-write".to_string()]);
            }
        }
    }

    if resume_thread_id.is_some() {
        args.push("resume".to_string());
    } else if is_review_mode {
        args.push("review".to_string());
    }

    if inv.memory.is_none() {
        args.push("--ephemeral".to_string());
    }

    args.push("--json".to_string());
    if inv.node.chat {
        args.extend(crate::chat::codex_turn_args(inv.images));
    }
    args.extend(["-m".to_string(), inv.node.model.cli_model_id.clone()]);

    let effort_val = if inv.node.ultracode {
        "xhigh"
    } else {
        inv.node.effort.cli_value()
    };
    args.extend([
        "-c".to_string(),
        format!("model_reasoning_effort=\"{effort_val}\""),
    ]);

    if inv.config.providers.codex_fast_mode {
        args.extend(["-c".to_string(), "service_tier=\"fast\"".to_string()]);
    }

    for flag in super::split_cli_flags(&inv.config.providers.extra_codex_flags) {
        args.push(flag.to_string());
    }

    if let Some(tid) = resume_thread_id {
        args.push(tid.to_string());
    }

    // Pass `-` so `codex exec` / `exec resume` / `exec review` reads the prompt from stdin,
    // avoiding Windows 32KB command-line limits on large prompts.
    args.push("-".to_string());
    args
}

/// `-c` overrides that give Codex Mu's computer-use server. Codex itself auto-approves its
/// tools: it cannot ask anyone under `exec`, and Mu's gate inside the server asks the user.
fn codex_mcp_args(cu: &super::computer_use::StageComputerUse) -> Vec<String> {
    let key = format!("mcp_servers.{}", super::computer_use::MCP_NAME);
    let q = |v: &str| serde_json::Value::from(v).to_string();
    let env: Vec<String> = cu.env.iter().map(|(k, v)| format!("{k} = {}", q(v))).collect();
    let args = serde_json::Value::from(cu.args.clone()).to_string();
    [
        format!("{key}.command={}", q(&cu.command)),
        format!("{key}.args={args}"),
        format!("{key}.env={{ {} }}", env.join(", ")),
        format!("{key}.default_tools_approval_mode=\"approve\""),
    ]
    .into_iter()
    .flat_map(|kv| ["-c".to_string(), kv])
    .collect()
}

pub async fn run_codex_stage(mut inv: StageInvocation<'_>) -> Result<StageOutcome> {
    let bin = inv.config.providers.codex_bin.trim();
    let mut cmd = build_cli_command(bin);

    cmd.current_dir(inv.working_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut args = build_codex_args(&inv);
    // Computer use: Mu's gated MCP server for this stage (kept alive until the stage ends).
    let computer_use = super::computer_use::for_stage(&inv, None, None);
    if let Some(cu) = &computer_use {
        let at = args.iter().position(|a| a == "--json").map_or(args.len(), |i| i + 1);
        args.splice(at..at, codex_mcp_args(cu));
    }
    cmd.args(args);

    let mut clock = StageClock::new();
    let since = std::time::SystemTime::now();
    let mut child = cmd
        .spawn()
        .with_context(|| format!("Failed to spawn Codex CLI (`{}`)", bin))?;
    clock.mark_spawned();
    let pid = child.id();
    // Unregisters the pid on every exit path (and tree-kills it on error exits).
    let mut pid_guard = PidGuard::new(inv.pool.clone(), pid);

    if let Some(mut stdin) = child.stdin.take() {
        let mut prompt = format_codex_prompt(&inv);
        if computer_use.is_some() {
            prompt = format!("{}\n\n{prompt}", super::computer_use::AGENT_NOTE);
        }
        let prompt_bytes = prompt.into_bytes();
        tokio::spawn(async move {
            let _ = stdin.write_all(&prompt_bytes).await;
            let _ = stdin.shutdown().await;
        });
    }

    let stdout = child.stdout.take().context("Missing stdout from Codex CLI")?;
    let mut stderr_task = spawn_stderr_drain(child.stderr.take());
    let mut stdout_lines = LossyLines::new(BufReader::with_capacity(
        CODEX_STDOUT_BUF_CAPACITY,
        stdout,
    ));
    let mut idle = IdleWatch::from_config(inv.config).held_by(computer_use.as_ref().map(|cu| cu.gate.waiting()));

    let session_id = inv.session_id.to_string();
    let node_id = inv.node.id.clone();
    let mut stream_state = CodexStreamState::default();

    let end = {
        let memory_on = inv.memory.is_some();
        let tx = &inv.tx;
        let role = inv.node.role.as_str();
        pump_stdout(
            &mut child,
            &mut stdout_lines,
            &mut inv.cancel_rx,
            &mut idle,
            |line| {
                clock.mark_line();
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    return;
                }
                if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
                    parse_codex_jsonl_with_state(
                        &val,
                        &session_id,
                        &node_id,
                        memory_on,
                        &mut stream_state,
                        tx,
                    );
                    if stream_state.saw_text {
                        clock.mark_text();
                    }
                } else if !trimmed.starts_with("WARNING:") {
                    clock.mark_text();
                    let _ = tx.send(AgentEvent::TextDelta {
                        session_id: session_id.clone(),
                        node_id: node_id.clone(),
                        delta: format!("{trimmed}\n"),
                    });
                }
            },
            |silent| {
                let _ = tx.send(AgentEvent::SystemNotice {
                    session_id: session_id.clone(),
                    text: format_idle_notice(role, silent),
                    is_error: false,
                });
            },
        )
        .await
    };

    if stdout_lines.take_first_dropped() {
        let _ = inv.tx.send(AgentEvent::SystemNotice {
            session_id: session_id.clone(),
            text: crate::backend::format_dropped_line_notice(inv.node.role.as_str()),
            is_error: true,
        });
    }
    let status = match end {
        Ok(PumpEnd::Cancelled) => {
            kill_process_tree(&mut child).await;
            pid_guard.disarm();
            stderr_task.abort();
            return Ok(StageOutcome {
                timing: Some(clock.finish(PoolState::NotPooled, None, (None, None))),
                ..StageOutcome::default()
            });
        }
        Ok(PumpEnd::Idle(silent)) => {
            kill_process_tree(&mut child).await;
            pid_guard.disarm();
            stderr_task.abort();
            let _ = inv.tx.send(AgentEvent::StageError {
                session_id,
                node_id,
                message: format_idle_timeout(silent),
            });
            return Ok(StageOutcome {
                timing: Some(clock.finish(PoolState::NotPooled, None, (None, None))),
                ..StageOutcome::default()
            });
        }
        Err(e) => {
            kill_process_tree(&mut child).await;
            pid_guard.disarm();
            stderr_task.abort();
            return Err(e.into());
        }
        Ok(PumpEnd::Exited(st)) => Some(st),
        Ok(PumpEnd::Eof) => reap_child(&mut child).await,
    };
    pid_guard.disarm();
    if stream_state.made_image
        && let Some(text) = crate::pictures::note_since(crate::pictures::Maker::Gpt, &stream_state.thread_id, false, since)
    {
        let _ = inv.tx.send(AgentEvent::SystemNotice { session_id: session_id.clone(), text, is_error: false });
    }
    let stderr_text = stderr_task
        .finish(std::time::Duration::from_millis(500))
        .await;
    if let Some(status) = status {
        if let Some(message) = codex_exit_error(
            status.success(),
            *inv.cancel_rx.borrow(),
            &status.to_string(),
            &stderr_text,
            &stream_state,
        ) {
            let _ = inv.tx.send(AgentEvent::StageError {
                session_id,
                node_id,
                message,
            });
        }
    }
    Ok(StageOutcome {
        timing: Some(clock.finish(PoolState::NotPooled, None, (None, None))),
        ..StageOutcome::default()
    })
}

#[derive(Default)]
struct CodexStreamState {
    run: String,
    emitted_agent_text: HashMap<String, usize>,
    emitted_reasoning_text: HashMap<String, usize>,
    /// `turn.failed` already produced a `StageError`.
    error_emitted: bool,
    /// Last top-level `error` event message (possibly a non-fatal notice).
    last_error: Option<String>,
    /// A `TextDelta` has been emitted (timing mark only).
    saw_text: bool,
    thread_id: String,
    /// The turn used Codex's image tool.
    made_image: bool,
}

/// Message for a non-zero Codex exit, or `None` when it must not be reported (cancelled, success,
/// or a `turn.failed` error was already emitted). Prefers the stream's last `error` message over
/// the generic status text.
fn codex_exit_error(
    success: bool,
    cancelled: bool,
    status_display: &str,
    stderr_text: &str,
    state: &CodexStreamState,
) -> Option<String> {
    if success || cancelled || state.error_emitted {
        return None;
    }
    let last = state.last_error.as_deref();
    Some(match (stderr_text.is_empty(), last) {
        (true, None) => format!("Codex CLI exited with status {status_display}"),
        (true, Some(e)) => format!("Codex CLI exited with status {status_display}: {e}"),
        (false, None) => format!("Codex CLI exited with status {status_display}: {stderr_text}"),
        (false, Some(e)) => format!(
            "Codex CLI exited with status {status_display}: {stderr_text} (last error: {e})"
        ),
    })
}

fn next_text_delta<'a>(
    emitted_lens: &mut HashMap<String, usize>,
    item_id: &str,
    text: &'a str,
) -> &'a str {
    if item_id.is_empty() {
        return text;
    }
    let prev_len = emitted_lens.get(item_id).copied().unwrap_or(0);
    if text.len() <= prev_len || !text.is_char_boundary(prev_len) {
        return "";
    }
    emitted_lens.insert(item_id.to_string(), text.len());
    &text[prev_len..]
}

#[allow(dead_code)]
pub fn parse_codex_jsonl(
    val: &Value,
    session_id: &str,
    node_id: &str,
    persist_memory: bool,
    tx: &tokio::sync::mpsc::UnboundedSender<AgentEvent>,
) {
    let mut state = CodexStreamState::default();
    parse_codex_jsonl_with_state(val, session_id, node_id, persist_memory, &mut state, tx);
}

impl CodexStreamState {
    /// Tells this turn's items from the next one's, which count from zero again.
    fn run(&mut self) -> &str {
        if self.run.is_empty() {
            self.run = uuid::Uuid::new_v4().to_string();
        }
        &self.run
    }
}

/// One command, from its start on; later news of the same one updates it.
fn send_command(item: &Value, run: &str, session_id: &str, node_id: &str, tx: &tokio::sync::mpsc::UnboundedSender<AgentEvent>) {
    let text = |k: &str| item[k].as_str().unwrap_or_default();
    let target = if text("command").is_empty() { "shell" } else { text("command") };
    let (session_id, node_id, target) = (session_id.to_string(), node_id.to_string(), target.to_string());
    let preview: Vec<String> = text("aggregated_output").lines().take(6).map(str::to_string).collect();
    let _ = tx.send(match text("id") {
        "" => AgentEvent::ToolActivity { session_id, node_id, verb: "Shell".into(), target, preview },
        id => AgentEvent::ToolUpsert { tool_id: format!("codex-{run}-{id}"), session_id, node_id, verb: "Shell".into(), target, preview, auto_expand: false },
    });
}

fn parse_codex_jsonl_with_state(
    val: &Value,
    session_id: &str,
    node_id: &str,
    persist_memory: bool,
    state: &mut CodexStreamState,
    tx: &tokio::sync::mpsc::UnboundedSender<AgentEvent>,
) {
    let etype = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
    if etype == "thread.started" {
        state.thread_id = val["thread_id"].as_str().unwrap_or_default().to_string();
    }
    state.made_image |= val["item"]["tool"].as_str() == Some("image_generation");
    if etype == "thread.started" && persist_memory {
        if let Some(tid) = val.get("thread_id").and_then(|v| v.as_str()) {
            if !tid.is_empty() {
                let _ = tx.send(AgentEvent::MemoryBound {
                    session_id: session_id.to_string(),
                    handle: MemoryHandle::Codex(tid.to_string()),
                });
            }
        }
    } else if etype == "turn.completed" {
        if let Some(usage) = val.get("usage") {
            let input = usage
                .get("input_tokens")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let output = usage
                .get("output_tokens")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let cache = usage
                .get("cached_input_tokens")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            if input > 0 || output > 0 {
                let _ = tx.send(AgentEvent::TokenUsage {
                    session_id: session_id.to_string(),
                    node_id: node_id.to_string(),
                    usage: TokenUsage {
                        input_tokens: input,
                        output_tokens: output,
                        cache_read_tokens: cache,
                    },
                });
                // No `ContextSize`: this usage adds up every request of the run, and Codex reports no
                // other. It compacts its own conversation.
            }
        }
    } else if etype == "turn.failed" {
        let message = val
            .pointer("/error/message")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| state.last_error.as_deref())
            .unwrap_or("Codex turn failed")
            .to_string();
        state.error_emitted = true;
        let _ = tx.send(AgentEvent::StageError {
            session_id: session_id.to_string(),
            node_id: node_id.to_string(),
            message,
        });
    } else if etype == "error" {
        // Top-level `error` events can be non-fatal (e.g. reconnect notices), so only remember
        // the message; it is surfaced at a non-zero exit if nothing else was reported.
        if let Some(m) = val
            .get("message")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            state.last_error = Some(m.to_string());
        }
    } else if etype == "item.started" && val["item"]["type"] == "command_execution" {
        send_command(&val["item"], state.run(), session_id, node_id, tx);
    } else if etype == "item.completed" || etype == "item.updated" {
        let is_completed = etype == "item.completed";
        if let Some(item) = val.get("item") {
            let itype = item.get("type").and_then(|v| v.as_str()).unwrap_or("");
            let item_id = item.get("id").and_then(|v| v.as_str()).unwrap_or("");
            match itype {
                "reasoning" => {
                    if let Some(text) = item.get("text").and_then(|t| t.as_str()) {
                        if is_completed {
                            let had_emitted = !item_id.is_empty()
                                && state
                                    .emitted_reasoning_text
                                    .get(item_id)
                                    .copied()
                                    .unwrap_or(0)
                                    > 0;
                            if !text.trim().is_empty() || had_emitted {
                                let suffix = next_text_delta(
                                    &mut state.emitted_reasoning_text,
                                    item_id,
                                    text,
                                );
                                let suffix_or_none =
                                    (!suffix.is_empty()).then(|| suffix.to_string());
                                let _ = tx.send(AgentEvent::ThinkingState {
                                    session_id: session_id.to_string(),
                                    node_id: node_id.to_string(),
                                    active: false,
                                    delta: suffix_or_none,
                                });
                            }
                        } else if !text.trim().is_empty() {
                            let suffix =
                                next_text_delta(&mut state.emitted_reasoning_text, item_id, text);
                            if !suffix.is_empty() {
                                let _ = tx.send(AgentEvent::ThinkingState {
                                    session_id: session_id.to_string(),
                                    node_id: node_id.to_string(),
                                    active: true,
                                    delta: Some(suffix.to_string()),
                                });
                            }
                        }
                    }
                }
                "agent_message" => {
                    if let Some(text) = item.get("text").and_then(|t| t.as_str()) {
                        let suffix =
                            next_text_delta(&mut state.emitted_agent_text, item_id, text);
                        let emitted_any = !text.is_empty()
                            && (!suffix.is_empty()
                                || (!item_id.is_empty()
                                    && state
                                        .emitted_agent_text
                                        .get(item_id)
                                        .copied()
                                        .unwrap_or(0)
                                        > 0));
                        let mut delta = suffix.to_string();
                        if is_completed && emitted_any && !text.ends_with('\n') {
                            delta.push('\n');
                        }
                        if !delta.is_empty() {
                            state.saw_text = true;
                            let _ = tx.send(AgentEvent::TextDelta {
                                session_id: session_id.to_string(),
                                node_id: node_id.to_string(),
                                delta,
                            });
                        }
                    }
                }
                "command_execution" => {
                    send_command(item, state.run(), session_id, node_id, tx);
                    if is_completed {
                        // The command is over and the model is thinking again.
                        let _ = tx.send(AgentEvent::ThinkingState {
                            session_id: session_id.to_string(),
                            node_id: node_id.to_string(),
                            active: true,
                            delta: None,
                        });
                    }
                }
                "todo_list" => {
                    if let Some(arr) = item.get("items").and_then(|v| v.as_array()) {
                        let items: Vec<crate::model::ChecklistItem> = arr
                            .iter()
                            .filter_map(|it| {
                                let title = it
                                    .get("text")
                                    .or_else(|| it.get("title"))
                                    .and_then(|v| v.as_str())?
                                    .trim()
                                    .to_string();
                                if title.is_empty() {
                                    return None;
                                }
                                let status = if let Some(done) =
                                    it.get("completed").and_then(|v| v.as_bool())
                                {
                                    if done {
                                        crate::model::ChecklistStatus::Done
                                    } else {
                                        crate::model::ChecklistStatus::Pending
                                    }
                                } else {
                                    it.get("status")
                                        .and_then(|v| v.as_str())
                                        .map(crate::model::ChecklistStatus::from_str_loose)
                                        .unwrap_or(crate::model::ChecklistStatus::Pending)
                                };
                                Some(crate::model::ChecklistItem { title, status })
                            })
                            .collect();
                        if !items.is_empty() {
                            let _ = tx.send(AgentEvent::ChecklistUpdated {
                                session_id: session_id.to_string(),
                                items,
                            });
                        }
                    }
                }
                "file_change" => {
                    let changes = item
                        .get("changes")
                        .and_then(|c| c.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|x| x.get("path").and_then(|p| p.as_str()))
                                .map(|s| s.to_string())
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                    let target = changes.first().cloned().unwrap_or_else(|| "files".into());
                    let _ = tx.send(AgentEvent::ToolActivity {
                        session_id: session_id.to_string(),
                        node_id: node_id.to_string(),
                        verb: "Edited".into(),
                        target,
                        preview: changes,
                    });
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{DetectedClis, MuConfig};
    use crate::model::{AgentNode, EffortLevel, ModelSpec, Provider, SessionMemory};
    use serde_json::json;
    use std::path::Path;

    fn sample_codex_node() -> AgentNode {
        let model = ModelSpec::catalog()
            .into_iter()
            .find(|m| m.provider == Provider::OpenAI)
            .expect("openai model in catalog");
        let mut node = AgentNode::new_subagent();
        node.role = "Lead".into();
        node.kind = AgentRoleKind::Lead;
        node.model = model;
        node.effort = EffortLevel::High;
        node.sandbox = SandboxMode::MainWorkspace;
        node
    }

    #[test]
    fn builds_codex_args_for_fresh_resume_and_review() {
        let cfg = MuConfig::default_with_detected(&DetectedClis::scan());
        let node = sample_codex_node();
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let (_cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);

        // Fresh persistent session (no thread_id yet, no --ephemeral)
        let empty_mem = SessionMemory::default();
        let inv_fresh = StageInvocation {
            session_id: "s1",
            node: &node,
            downstream_nodes: &[],
            prompt: "hello",
            images: &[],
            working_dir: Path::new("."),
            config: &cfg,
            memory: Some(&empty_mem),
            pool: None,
            worktree_already_provisioned: false,
            lead_delegates: false,
            lead_duties: None,
            recent_recap: None,
            tx: tx.clone(),
            approval_rx: None,
            rpc_cmd_rx: None,
            workers: None,
            pre_turn_gate: None,
            cancel_rx: cancel_rx.clone(),
        };
        let fresh_args = build_codex_args(&inv_fresh);
        assert_eq!(fresh_args[0], "exec");
        assert!(!fresh_args.iter().any(|a| a == "resume"));
        assert!(!fresh_args.iter().any(|a| a == "--ephemeral"));
        assert!(!fresh_args.iter().any(|a| a == "--worktree"));
        assert!(fresh_args.iter().any(|a| a == "--color"));
        assert!(fresh_args.iter().any(|a| a == "-s"));
        assert_eq!(fresh_args.last().map(String::as_str), Some("-"));

        // Follow-up resume: parent --color and -s MUST come before `resume`, followed by thread id and `-`
        let resume_mem = SessionMemory {
            codex_thread_id: Some("thread-xyz".into()),
            ..SessionMemory::default()
        };
        let inv_resume = StageInvocation {
            session_id: "s1",
            node: &node,
            downstream_nodes: &[],
            prompt: "follow up",
            images: &[],
            working_dir: Path::new("."),
            config: &cfg,
            memory: Some(&resume_mem),
            pool: None,
            worktree_already_provisioned: false,
            lead_delegates: false,
            lead_duties: None,
            recent_recap: None,
            tx: tx.clone(),
            approval_rx: None,
            rpc_cmd_rx: None,
            workers: None,
            pre_turn_gate: None,
            cancel_rx: cancel_rx.clone(),
        };
        let resume_args = build_codex_args(&inv_resume);
        let resume_pos = resume_args.iter().position(|a| a == "resume").expect("resume subcommand");
        let color_pos = resume_args.iter().position(|a| a == "--color").expect("--color");
        let sandbox_pos = resume_args.iter().position(|a| a == "-s").expect("-s");
        assert!(color_pos < resume_pos, "--color must precede `resume`");
        assert!(sandbox_pos < resume_pos, "-s must precede `resume`");
        assert_eq!(resume_args[resume_args.len() - 2], "thread-xyz");
        assert_eq!(resume_args[resume_args.len() - 1], "-");

        // Ephemeral auto-on-diff review (and verify GitWorktree never emits nonexistent --worktree)
        let mut reviewer = sample_codex_node();
        reviewer.kind = AgentRoleKind::Reviewer;
        reviewer.trigger = HandoffTrigger::AutoOnDiff;
        reviewer.sandbox = SandboxMode::ReadOnly;
        let inv_review = StageInvocation {
            session_id: "s1",
            node: &reviewer,
            downstream_nodes: &[],
            prompt: "review diff",
            images: &[],
            working_dir: Path::new("."),
            config: &cfg,
            memory: None,
            pool: None,
            worktree_already_provisioned: false,
            lead_delegates: false,
            lead_duties: None,
            recent_recap: None,
            tx: tx.clone(),
            approval_rx: None,
            rpc_cmd_rx: None,
            workers: None,
            pre_turn_gate: None,
            cancel_rx: cancel_rx.clone(),
        };
        let review_args = build_codex_args(&inv_review);
        let review_pos = review_args.iter().position(|a| a == "review").expect("review subcommand");
        let rev_sandbox_pos = review_args.iter().position(|a| a == "-s").expect("-s");
        assert!(rev_sandbox_pos < review_pos);
        assert!(review_args.iter().any(|a| a == "--ephemeral"));
        assert_eq!(review_args.last().map(String::as_str), Some("-"));

        let mut wt_node = sample_codex_node();
        wt_node.sandbox = SandboxMode::GitWorktree;
        let inv_wt = StageInvocation {
            session_id: "s1",
            node: &wt_node,
            downstream_nodes: &[],
            prompt: "worktree task",
            images: &[],
            working_dir: Path::new("."),
            config: &cfg,
            memory: None,
            pool: None,
            worktree_already_provisioned: true,
            lead_delegates: false,
            lead_duties: None,
            recent_recap: None,
            tx,
            approval_rx: None,
            rpc_cmd_rx: None,
            workers: None,
            pre_turn_gate: None,
            cancel_rx,
        };
        let wt_args = build_codex_args(&inv_wt);
        assert!(!wt_args.iter().any(|a| a == "--worktree"));
        assert_eq!(format_codex_prompt(&inv_wt), "worktree task");

        wt_node.ultracode = true;
        let (_tx2, _rx2) = tokio::sync::mpsc::unbounded_channel();
        let (_cancel_tx2, cancel_rx2) = tokio::sync::watch::channel(false);
        let inv_ultra = StageInvocation {
            session_id: "s1",
            node: &wt_node,
            downstream_nodes: &[],
            prompt: "audit",
            images: &[],
            working_dir: Path::new("."),
            config: &cfg,
            memory: None,
            pool: None,
            worktree_already_provisioned: false,
            lead_delegates: false,
            lead_duties: None,
            recent_recap: None,
            tx: _tx2,
            approval_rx: None,
            rpc_cmd_rx: None,
            workers: None,
            pre_turn_gate: None,
            cancel_rx: cancel_rx2,
        };
        assert!(format_codex_prompt(&inv_ultra).starts_with("[ULTRACODE MODE:"));
    }

    #[test]
    fn codex_fast_mode_arg_defaults_off_and_preserves_model_effort_and_safety() {
        let detected = DetectedClis {
            pi: None,
            claude: None,
            codex: None,
            gemini: None,
            grok: None,
        };
        let mut cfg = MuConfig::default_with_detected(&detected);
        assert!(!cfg.providers.codex_fast_mode);
        let node = sample_codex_node();
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let (_cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);

        fn make_inv<'a>(
            cfg_ref: &'a MuConfig,
            node_ref: &'a AgentNode,
            mem: Option<&'a SessionMemory>,
            tx: tokio::sync::mpsc::UnboundedSender<AgentEvent>,
            cancel_rx: tokio::sync::watch::Receiver<bool>,
        ) -> StageInvocation<'a> {
            StageInvocation {
                session_id: "s1",
                node: node_ref,
                downstream_nodes: &[],
                prompt: "hello",
                images: &[],
                working_dir: Path::new("."),
                config: cfg_ref,
                memory: mem,
                pool: None,
                worktree_already_provisioned: false,
                lead_delegates: false,
                lead_duties: None,
                recent_recap: None,
                tx,
                approval_rx: None,
                rpc_cmd_rx: None,
                workers: None,
                pre_turn_gate: None,
                cancel_rx,
            }
        }

        let empty_mem = SessionMemory::default();
        let resume_mem = SessionMemory {
            codex_thread_id: Some("thread-fast".into()),
            ..SessionMemory::default()
        };
        let mut reviewer = sample_codex_node();
        reviewer.kind = AgentRoleKind::Reviewer;
        reviewer.trigger = HandoffTrigger::AutoOnDiff;
        reviewer.sandbox = SandboxMode::ReadOnly;

        // Default OFF: never emits service_tier on fresh, resume, or review.
        let off_fresh = build_codex_args(&make_inv(
            &cfg,
            &node,
            Some(&empty_mem),
            tx.clone(),
            cancel_rx.clone(),
        ));
        let off_resume = build_codex_args(&make_inv(
            &cfg,
            &node,
            Some(&resume_mem),
            tx.clone(),
            cancel_rx.clone(),
        ));
        let off_review = build_codex_args(&make_inv(
            &cfg,
            &reviewer,
            None,
            tx.clone(),
            cancel_rx.clone(),
        ));
        for args in [&off_fresh, &off_resume, &off_review] {
            assert!(
                !args.iter().any(|a| a.contains("service_tier")),
                "default OFF must not pass service_tier: {args:?}"
            );
        }

        // Enabled ON: emits `-c service_tier="fast"` on fresh, resume, and review,
        // without changing model, reasoning effort, or sandbox/safety flags.
        cfg.providers.codex_fast_mode = true;
        cfg.providers.extra_codex_flags = "--skip-git-repo-check".into();
        let on_fresh = build_codex_args(&make_inv(
            &cfg,
            &node,
            Some(&empty_mem),
            tx.clone(),
            cancel_rx.clone(),
        ));
        let on_resume = build_codex_args(&make_inv(
            &cfg,
            &node,
            Some(&resume_mem),
            tx.clone(),
            cancel_rx.clone(),
        ));
        let on_review = build_codex_args(&make_inv(
            &cfg,
            &reviewer,
            None,
            tx.clone(),
            cancel_rx.clone(),
        ));

        for args in [&on_fresh, &on_resume, &on_review] {
            let tier_pos = args
                .windows(2)
                .position(|w| w[0] == "-c" && w[1] == "service_tier=\"fast\"")
                .unwrap_or_else(|| panic!("missing -c service_tier=\"fast\": {args:?}"));
            let effort_pos = args
                .iter()
                .position(|a| a == "model_reasoning_effort=\"high\"")
                .unwrap_or_else(|| panic!("model_reasoning_effort altered: {args:?}"));
            let extra_pos = args
                .iter()
                .position(|a| a == "--skip-git-repo-check")
                .unwrap_or_else(|| panic!("missing extra flag: {args:?}"));
            assert!(effort_pos < tier_pos, "service_tier must follow effort: {args:?}");
            assert!(tier_pos < extra_pos, "extra_codex_flags must stay after service_tier: {args:?}");
            assert!(
                args.windows(2).any(|w| w[0] == "-m" && w[1] == node.model.cli_model_id),
                "model flag altered: {args:?}"
            );
            assert_eq!(args.last().map(String::as_str), Some("-"));
        }
        // Safety flags stay intact: workspace-write for MainWorkspace (bypass off), read-only for Reviewer.
        assert!(on_fresh.windows(2).any(|w| w[0] == "-s" && w[1] == "workspace-write"));
        assert!(!on_fresh.iter().any(|a| a == "--dangerously-bypass-approvals-and-sandbox"));
        assert!(on_review.windows(2).any(|w| w[0] == "-s" && w[1] == "read-only"));
        // Resume subcommand precedes `-c service_tier="fast"` and thread_id precedes `-`.
        let resume_pos = on_resume.iter().position(|a| a == "resume").unwrap();
        let resume_tier_pos = on_resume
            .iter()
            .position(|a| a == "service_tier=\"fast\"")
            .unwrap();
        assert!(resume_pos < resume_tier_pos);
        assert_eq!(on_resume[on_resume.len() - 2], "thread-fast");
    }

    #[test]
    fn parses_codex_thread_started_message_and_turn_usage() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        parse_codex_jsonl(
            &json!({"type":"thread.started","thread_id":"thr-123"}),
            "s1",
            "n1",
            true,
            &tx,
        );
        parse_codex_jsonl(
            &json!({"type":"item.completed","item":{"type":"agent_message","text":"Done"}}),
            "s1",
            "n1",
            true,
            &tx,
        );
        parse_codex_jsonl(
            &json!({"type":"turn.completed","usage":{"input_tokens":800,"output_tokens":150,"cached_input_tokens":400}}),
            "s1",
            "n1",
            true,
            &tx,
        );
        assert!(matches!(
            rx.try_recv(),
            Ok(AgentEvent::MemoryBound { handle: MemoryHandle::Codex(id), .. }) if id == "thr-123"
        ));
        assert!(matches!(rx.try_recv(), Ok(AgentEvent::TextDelta { delta, .. }) if delta.trim() == "Done"));
        assert!(matches!(rx.try_recv(), Ok(AgentEvent::TokenUsage { usage, .. }) if usage.total() == 950));
    }

    #[test]
    fn turn_failed_emits_stage_error_and_suppresses_exit_error() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut state = CodexStreamState::default();
        parse_codex_jsonl_with_state(
            &json!({"type":"error","message":"reconnecting 1/5"}),
            "s1",
            "n1",
            false,
            &mut state,
            &tx,
        );
        // A top-level error alone is only remembered, never emitted.
        assert!(rx.try_recv().is_err());
        assert!(!state.error_emitted);
        parse_codex_jsonl_with_state(
            &json!({"type":"turn.failed","error":{"message":"quota exceeded"}}),
            "s1",
            "n1",
            false,
            &mut state,
            &tx,
        );
        assert!(state.error_emitted);
        assert!(matches!(
            rx.try_recv(),
            Ok(AgentEvent::StageError { message, .. }) if message == "quota exceeded"
        ));
        assert_eq!(codex_exit_error(false, false, "exit code: 1", "", &state), None);
    }

    #[test]
    fn exit_error_prefers_last_error_event_then_stderr() {
        let mut state = CodexStreamState::default();
        assert_eq!(
            codex_exit_error(false, false, "exit code: 1", "", &state).as_deref(),
            Some("Codex CLI exited with status exit code: 1")
        );
        assert_eq!(
            codex_exit_error(false, false, "exit code: 1", "bad flag", &state).as_deref(),
            Some("Codex CLI exited with status exit code: 1: bad flag")
        );
        state.last_error = Some("auth expired".into());
        assert_eq!(
            codex_exit_error(false, false, "exit code: 1", "bad flag", &state).as_deref(),
            Some("Codex CLI exited with status exit code: 1: bad flag (last error: auth expired)")
        );
        assert_eq!(
            codex_exit_error(false, false, "exit code: 1", "", &state).as_deref(),
            Some("Codex CLI exited with status exit code: 1: auth expired")
        );
        assert_eq!(codex_exit_error(true, false, "exit code: 0", "", &state), None);
        assert_eq!(codex_exit_error(false, true, "exit code: 1", "", &state), None);
    }

    #[test]
    fn deduplicates_item_updated_and_item_completed_by_item_id() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut state = CodexStreamState::default();

        // Reasoning streamed across item.updated then finalized on item.completed
        parse_codex_jsonl_with_state(
            &json!({"type":"item.updated","item":{"id":"rs_1","type":"reasoning","text":"Checking"}}),
            "s1",
            "n1",
            true,
            &mut state,
            &tx,
        );
        parse_codex_jsonl_with_state(
            &json!({"type":"item.updated","item":{"id":"rs_1","type":"reasoning","text":"Checking UTF-8 👋"}}),
            "s1",
            "n1",
            true,
            &mut state,
            &tx,
        );
        parse_codex_jsonl_with_state(
            &json!({"type":"item.completed","item":{"id":"rs_1","type":"reasoning","text":"Checking UTF-8 👋"}}),
            "s1",
            "n1",
            true,
            &mut state,
            &tx,
        );

        // Agent message streamed across item.updated then finalized on item.completed
        parse_codex_jsonl_with_state(
            &json!({"type":"item.updated","item":{"id":"msg_1","type":"agent_message","text":"Hello"}}),
            "s1",
            "n1",
            true,
            &mut state,
            &tx,
        );
        parse_codex_jsonl_with_state(
            &json!({"type":"item.updated","item":{"id":"msg_1","type":"agent_message","text":"Hello 👋"}}),
            "s1",
            "n1",
            true,
            &mut state,
            &tx,
        );
        parse_codex_jsonl_with_state(
            &json!({"type":"item.completed","item":{"id":"msg_1","type":"agent_message","text":"Hello 👋"}}),
            "s1",
            "n1",
            true,
            &mut state,
            &tx,
        );

        let mut thinking_text = String::new();
        let mut thinking_active_states = Vec::new();
        let mut agent_text = String::new();
        while let Ok(ev) = rx.try_recv() {
            match ev {
                AgentEvent::ThinkingState { active, delta, .. } => {
                    thinking_active_states.push(active);
                    if let Some(d) = delta {
                        thinking_text.push_str(&d);
                    }
                }
                AgentEvent::TextDelta { delta, .. } => agent_text.push_str(&delta),
                other => panic!("unexpected event: {:?}", other),
            }
        }
        assert_eq!(thinking_text, "Checking UTF-8 👋");
        assert_eq!(thinking_active_states, vec![true, true, false]);
        assert_eq!(agent_text, "Hello 👋\n");
    }
}
