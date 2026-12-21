//! Mistral Vibe backend: drives `vibe -p` (programmatic/headless mode), one process per turn.
//!
//! The prompt goes in via `--prompt-file` (no shell quoting, no argv length limit), the run
//! streams newline-delimited JSON on stdout (`--output streaming`), and `--output-dir` makes
//! Vibe write an `export.json` at the end with token usage, cost and outcome.
//! `--resume <session>` continues a conversation; `--auto-approve` runs unattended like the
//! other backends' permission bypasses, and `--trust` lets Vibe read the project's own
//! `.vibe/` config, like the other agents do.
//!
//! Streamed lines are session history entries: `{"type":"message","role":"assistant",...}`
//! with content blocks, `{"type":"reasoning","text":...}`, and `{"type":"effect",...}` for a
//! settled tool call (title, toolCallId, detail.input, detail.state). Every entry carries the
//! `sessionId`, so we take it from the stream; usage and cost come from the export.
//!
//! Our `ask_user` MCP server is injected through the `VIBE_MCP_SERVERS` environment variable
//! (any config field can be overridden with a `VIBE_` env var; the list merges with the user's
//! own `[[mcp_servers]]` by name, it does not replace them). Vibe exposes the tool to the model
//! as `mcp_hivemind_ask_user`. Messages sent while a run is going cannot reach it mid-turn;
//! they become the next turn (`--resume`), like with OpenCode.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::{mpsc, oneshot};

use super::process::{self, Spawned};
use super::{
    AgentBackend, AgentEvent, INSTRUCTIONS, MAX_SUMMARY, MAX_TOOL_OUTPUT, Run, RunRequest, mcp, truncate,
};
use crate::attachments;
use crate::error::AppResult;
use crate::models::EventData;

const LABEL: &str = "Mistral Vibe";
/// Name under which Vibe exposes our MCP tool to the model (`mcp_<server>_<tool>`).
const ASK_TOOL: &str = "mcp_hivemind_ask_user";

/// How long the CLI may stay silent once the agent has asked its question. An agent that
/// waits for the answer inside the CLI (Vibe has a `self.wait` tool) instead of ending its
/// turn keeps the process alive, and the ticket would stay In Progress with dead answer
/// buttons all that time. Past this grace without new output the run is over and its process
/// tree stopped; the question stands, so the run ends as finished, not failed.
const EXIT_GRACE: Duration = Duration::from_secs(10);

pub struct VibeBackend {
    /// Our own binary, serving `ask_user` as an MCP server.
    mcp_exe: PathBuf,
    /// Per-run directories for the prompt file and Vibe's `export.json`.
    runs_dir: PathBuf,
    /// How long a silent CLI may take to exit once the agent asked its question.
    exit_grace: Duration,
}

impl VibeBackend {
    pub fn new(data_dir: &Path, mcp_exe: &Path) -> std::io::Result<Self> {
        let runs_dir = data_dir.join("vibe-runs");
        std::fs::create_dir_all(&runs_dir)?;
        Ok(Self { mcp_exe: mcp_exe.to_path_buf(), runs_dir, exit_grace: EXIT_GRACE })
    }

    fn command(&self, request: &RunRequest) -> AppResult<(tokio::process::Command, PathBuf)> {
        let run_dir = self.run_dir();
        std::fs::create_dir_all(&run_dir).map_err(|e| crate::error::AppError::Invalid {
            message: format!("could not create {}: {e}", run_dir.display()),
        })?;

        // Standing instructions plus the prompt, plus `@path` mentions so pasted screenshots
        // reach the model as image attachments.
        let mut prompt = format!("{INSTRUCTIONS}\n\n{}", request.prompt);
        let images = attachments::referenced_images(&request.prompt);
        if !images.is_empty() {
            let mentions: Vec<String> = images
                .iter()
                .map(|p| {
                    let s = p.to_string_lossy();
                    if s.contains(char::is_whitespace) { format!("@\"{s}\"") } else { format!("@{s}") }
                })
                .collect();
            prompt.push_str("\n\n");
            prompt.push_str(&mentions.join("\n"));
        }
        let prompt_file = run_dir.join("prompt.md");
        std::fs::write(&prompt_file, prompt).map_err(|e| crate::error::AppError::Invalid {
            message: format!("could not write the prompt: {e}"),
        })?;

        let mut cmd = process::base_command(&find(request.options.binary.as_deref())?);
        cmd.current_dir(&request.cwd)
            .args(["-p", "--prompt-file"])
            .arg(&prompt_file)
            .args(["--output", "streaming", "--output-dir"])
            .arg(&run_dir)
            // Headless runs never prompt; without this, every tool call would be denied.
            .arg("--auto-approve")
            // Let Vibe read the project's own .vibe/ config and skills, like the other agents.
            .arg("--trust")
            // Our ask_user MCP server, merged into the user's own mcp_servers by name.
            .env(
                "VIBE_MCP_SERVERS",
                json!([{
                    "name": mcp::SERVER_NAME,
                    "transport": "stdio",
                    "command": self.mcp_exe,
                    "args": [mcp::SUBCOMMAND],
                }])
                .to_string(),
            );
        if let Some(model) =
            request.options.model.clone().or_else(|| std::env::var("HIVEMIND_VIBE_MODEL").ok())
        {
            cmd.args(["--model", &model]);
        }
        if let Some(session) = &request.resume {
            cmd.args(["--resume", session]);
        }
        Ok((cmd, run_dir))
    }

    /// A fresh directory for one run's prompt and export.
    fn run_dir(&self) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        self.runs_dir.join(format!("{}-{}", std::process::id(), n))
    }
}

/// The configured path, else `HIVEMIND_VIBE_BIN`, else `vibe` from PATH, else common install spots.
pub(crate) fn find(configured: Option<&Path>) -> AppResult<PathBuf> {
    let installed: Vec<PathBuf> = std::env::home_dir()
        .map(|h| [h.join(".local").join("bin"), h.join(".cargo").join("bin")])
        .into_iter()
        .flatten()
        .flat_map(|dir| [dir.join("vibe"), dir.join("vibe.exe")])
        .collect();
    process::find_binary(
        LABEL,
        configured,
        "HIVEMIND_VIBE_BIN",
        "vibe",
        &installed,
        "https://mistral.ai/vibe",
    )
}

/// Runs `vibe --version` to check the setup; returns the version line.
pub async fn check(configured: Option<&Path>) -> AppResult<String> {
    process::version(&find(configured)?).await
}

/// Models the user can pick for Vibe tickets.
///
/// Vibe has no CLI to list its models, so we read the catalog it last fetched into
/// `$VIBE_HOME/model_catalog_cache.json` (Vibe refreshes it whenever it updates its own
/// model picker) and offer its models by canonical id, which `--model` accepts. The cache
/// format is Vibe-internal, so parsing is defensive: unexpected shapes skip entries, and a
/// missing or unusable cache falls back to a few well-known aliases.
pub fn models() -> Vec<crate::models::ModelOption> {
    catalog_models().unwrap_or_else(fallback_models)
}

/// The newest usable catalog snapshot in Vibe's cache, in catalog order.
fn catalog_models() -> Option<Vec<crate::models::ModelOption>> {
    let home = std::env::var_os("VIBE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|h| h.join(".vibe")))?;
    let text = std::fs::read_to_string(home.join("model_catalog_cache.json")).ok()?;
    parse_catalog(&text)
}

/// Parses Vibe's catalog cache; `None` when nothing usable is in it.
fn parse_catalog(text: &str) -> Option<Vec<crate::models::ModelOption>> {
    let cache: Value = serde_json::from_str(text).ok()?;
    let mut snapshots: Vec<&Value> = cache.as_object()?.values().collect();
    snapshots.sort_by_key(|s| s.get("stored_at_timestamp").and_then(Value::as_i64).unwrap_or(0));
    for snapshot in snapshots.into_iter().rev() {
        let Some(entries) = snapshot.pointer("/payload/models").and_then(Value::as_array) else {
            continue;
        };
        let mut models: Vec<crate::models::ModelOption> = Vec::new();
        for entry in entries {
            // Models locked behind a plan Vibe itself would not offer.
            if entry.get("requires").is_some_and(|r| !r.is_null()) {
                continue;
            }
            let Some(id) = entry.get("id").and_then(Value::as_str).filter(|id| !id.is_empty()) else {
                continue;
            };
            if models.iter().any(|m| m.id == id) {
                continue;
            }
            let label = entry.get("label").and_then(Value::as_str).unwrap_or(id);
            models.push(crate::models::ModelOption { id: id.into(), label: label.into() });
        }
        if !models.is_empty() {
            return Some(models);
        }
    }
    None
}

/// Well-known aliases when Vibe's catalog cache is missing or unreadable; `--model` accepts
/// any alias.
fn fallback_models() -> Vec<crate::models::ModelOption> {
    [
        ("mistral-5-flash", "Mistral 5 Flash (Preview)"),
        ("mistral-5-nano", "Mistral 5 Nano (Preview)"),
        ("mistral-large-4", "Mistral Large 4"),
        ("mistral-medium-3.5", "Mistral Medium 3.5"),
        ("devstral", "Devstral"),
    ]
    .into_iter()
    .map(|(id, label)| crate::models::ModelOption { id: id.into(), label: label.into() })
    .collect()
}

impl AgentBackend for VibeBackend {
    fn start(&self, request: RunRequest) -> AppResult<Run> {
        let (cmd, run_dir) = self.command(&request)?;
        let spawned = process::spawn(LABEL, &request.cwd, cmd)?;
        let (tx, rx) = mpsc::channel(256);
        let (cancel_tx, cancel_rx) = oneshot::channel();
        tokio::spawn(drive(spawned, run_dir, tx, cancel_rx, self.exit_grace));
        // One prompt per process: messages sent while it works become the next turn.
        Ok(Run { events: rx, cancel: cancel_tx, messages: None })
    }
}

async fn drive(
    spawned: Spawned,
    run_dir: PathBuf,
    tx: mpsc::Sender<AgentEvent>,
    mut cancel: oneshot::Receiver<oneshot::Sender<()>>,
    exit_grace: Duration,
) {
    let Spawned { mut child, stdout, stderr, .. } = spawned;
    let started = Instant::now();

    let mut parser = StreamParser::default();
    // Set once the agent asked a question: when a silent CLI must have exited by.
    let mut exit_by: Option<tokio::time::Instant> = None;
    let mut stopped_lingering = false;
    let mut lines = BufReader::new(stdout).lines();
    loop {
        tokio::select! {
            ack = &mut cancel => {
                process::kill_tree(&mut child).await;
                if let Ok(ack) = ack {
                    let _ = ack.send(());
                }
                return; // a cancelled run reports nothing more
            }
            _ = tokio::time::sleep_until(exit_by.unwrap_or_else(tokio::time::Instant::now)), if exit_by.is_some() => {
                // Silent since the question: the agent waits inside the CLI instead of having
                // ended its turn. Its work is done all the same; stop the tree and end the run.
                process::kill_tree(&mut child).await;
                stopped_lingering = true;
                break;
            }
            line = lines.next_line() => match line {
                Ok(Some(line)) => {
                    if let Ok(debug) = std::env::var("HIVEMIND_VIBE_DEBUG") {
                        use std::io::Write;
                        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&debug) {
                            let _ = writeln!(f, "{line}");
                        }
                    }
                    let Ok(value) = serde_json::from_str::<Value>(&line) else { continue };
                    for event in parser.parse(&value) {
                        // Once the agent has asked, its turn should be over. New output means it
                        // is still going, so the grace starts over; silence past it ends the run.
                        if exit_by.is_some()
                            || matches!(event, AgentEvent::Transcript(EventData::Question { .. }))
                        {
                            exit_by = Some(tokio::time::Instant::now() + exit_grace);
                        }
                        let _ = tx.send(event).await;
                    }
                }
                Ok(None) | Err(_) => break,
            }
        }
    }
    let status = child.wait().await;

    // The export holds the session id, usage, cost and outcome; it is written on every exit.
    let export = std::fs::read_to_string(run_dir.join("export.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok());
    let _ = std::fs::remove_dir_all(&run_dir);

    if parser.session.is_none()
        && let Some(id) = export.as_ref().and_then(|e| e["session_id"].as_str()).filter(|s| !s.is_empty())
    {
        let _ = tx.send(AgentEvent::Session(id.into())).await;
    }
    let _ =
        tx.send(parser.turn_result(&export, started.elapsed().as_millis() as i64, stopped_lingering)).await;
    // A run we stopped past its question's grace ended normally: the question stands.
    let success = stopped_lingering
        || (matches!(&status, Ok(s) if s.success())
            && export
                .as_ref()
                .is_none_or(|e| e["outcome"].as_str() == Some("finished") && e["error"].is_null()));
    let error = if success {
        None
    } else {
        let mut message = stderr.failure(LABEL, status);
        if let Some(e) = &export {
            let outcome = e["outcome"].as_str().unwrap_or("unknown");
            let detail = e["error"]["message"].as_str().unwrap_or_default();
            message = format!(
                "Vibe run ended as {outcome}{}{message}",
                if detail.is_empty() { String::new() } else { format!(": {detail}") }
            );
        }
        Some(message)
    };
    let _ = tx.send(AgentEvent::Exited { error }).await;
}

/// Turns Vibe's streamed history entries into agent events; the export (when present) is the
/// authoritative source for the turn summary.
#[derive(Default)]
pub struct StreamParser {
    /// Entry ids already turned into events (entries repeat on updates).
    seen: HashSet<String>,
    session: Option<String>,
    last_text: Option<String>,
}

impl StreamParser {
    pub fn parse(&mut self, v: &Value) -> Vec<AgentEvent> {
        let mut out = Vec::new();
        if self.session.is_none()
            && let Some(id) =
                ["sessionId", "session_id"].iter().find_map(|k| v[k].as_str()).filter(|s| !s.is_empty())
        {
            self.session = Some(id.into());
            out.push(AgentEvent::Session(id.into()));
        }
        let id = str_of(&v["id"]);
        match v["type"].as_str().unwrap_or_default() {
            // Assistant answer: content blocks, usually one text block. User messages are our
            // own prompt echo and are skipped.
            "message" if v["role"] == "assistant" => {
                if self.seen.insert(id) {
                    for block in v["content"].as_array().into_iter().flatten() {
                        if block["type"] == "text" {
                            let text = str_of(&block["text"]);
                            if !text.trim().is_empty() {
                                self.last_text = Some(text.clone());
                                out.push(AgentEvent::Transcript(EventData::AssistantText { text }));
                            }
                        }
                    }
                }
            }
            "reasoning" => {
                if self.seen.insert(id) {
                    let text = str_of(&v["text"]);
                    if !text.trim().is_empty() {
                        out.push(AgentEvent::Transcript(EventData::Thinking { text }));
                    }
                }
            }
            // A tool call, streamed once settled: title + toolCallId + input + state. Depending
            // on the entry variant, `state`/`toolCallId` sit inside `detail` or beside it.
            "effect" => {
                let detail = &v["detail"];
                let state = if v["state"].is_object() { &v["state"] } else { &detail["state"] };
                let status = str_of(&state["status"]);
                // Not settled yet: the updated entry arrives later with the same id.
                if matches!(status.as_str(), "" | "running" | "pending" | "in_progress") {
                    return out;
                }
                if self.seen.insert(id) {
                    out.extend(self.effect(v, detail, state));
                }
            }
            _ => {}
        }
        out
    }

    /// One settled tool call: our `ask_user` becomes a question, anything else a call plus result.
    fn effect(&mut self, v: &Value, detail: &Value, state: &Value) -> Vec<AgentEvent> {
        let tool_call_id = first_str(&[&v["toolCallId"], &detail["toolCallId"]]);
        let name = first_str(&[&v["title"], &detail["toolName"]]);
        let input = if detail["input"].is_object() { detail["input"].clone() } else { v["input"].clone() };
        let normalized = normalize_name(&name);
        if normalized == ASK_TOOL || normalized == "hivemind_ask_user" {
            let options = input["options"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|o| o.as_str())
                .map(String::from);
            return vec![AgentEvent::Transcript(EventData::Question {
                question: str_of(&input["question"]),
                options: options.collect(),
            })];
        }
        let summary = first_str(&[&detail["display"]["summary"], &state["display"]["summary"], &v["title"]]);
        let is_error = state["status"] == "error"
            || detail["display"]["success"] == json!(false)
            || state["display"]["success"] == json!(false);
        // `outputText` holds the text the model sees; structured output sits in `output`.
        let output = match state["outputText"].as_str() {
            Some(t) if !t.is_empty() => Value::String(t.to_string()),
            _ => state["output"].clone(),
        };
        vec![
            AgentEvent::Transcript(EventData::ToolUse {
                id: tool_call_id.clone(),
                name,
                summary: truncate(summary.lines().next().unwrap_or_default(), MAX_SUMMARY),
                input: serde_json::to_string_pretty(&input).unwrap_or_default(),
            }),
            AgentEvent::Transcript(EventData::ToolResult {
                tool_use_id: tool_call_id,
                content: truncate(&tool_result_text(&output), MAX_TOOL_OUTPUT),
                is_error,
            }),
        ]
    }

    /// The turn summary: from the export when there is one (always written on a normal exit).
    /// A run we stopped ourselves past its question's grace counts as finished, not failed.
    fn turn_result(&self, export: &Option<Value>, duration_ms: i64, stopped: bool) -> AgentEvent {
        let (is_error, cost_usd, input_tokens, output_tokens) = match export {
            Some(e) => {
                let usage = &e["usage"];
                let n = |v: &Value| v.as_i64().unwrap_or(0);
                (
                    e["outcome"].as_str() != Some("finished") || !e["error"].is_null(),
                    e["cost_usd"].as_f64().unwrap_or(0.0),
                    n(&usage["input_tokens"]) + n(&usage["cached_input_tokens"]),
                    n(&usage["output_tokens"]),
                )
            }
            // Killed outright (SIGKILL): no export, count the turn as failed — unless we
            // stopped it deliberately past the grace after its question.
            None => (!stopped, 0.0, 0, 0),
        };
        AgentEvent::Transcript(EventData::TurnResult {
            is_error,
            text: self.last_text.clone(),
            cost_usd,
            input_tokens,
            output_tokens,
            duration_ms,
        })
    }
}

/// `mcp_<server>.<tool>` with everything but letters, digits, `_` and `$` replaced by `_`.
fn normalize_name(name: &str) -> String {
    name.to_lowercase().replace(|c: char| !c.is_alphanumeric() && c != '_' && c != '$', "_")
}

fn str_of(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

/// The first non-empty string among the given values.
fn first_str(vals: &[&Value]) -> String {
    vals.iter().find_map(|v| v.as_str()).unwrap_or_default().to_string()
}

fn tool_result_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p["text"].as_str().or(p["output"].as_str()))
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_all(lines: &[&str]) -> Vec<AgentEvent> {
        let mut p = StreamParser::default();
        lines.iter().flat_map(|l| p.parse(&serde_json::from_str(l).unwrap())).collect()
    }

    // Shape captured from a real model_catalog_cache.json (vibe 3.2.4): a map of snapshots,
    // newest first wins; plan-locked, duplicate and id-less entries are skipped.
    #[test]
    fn parses_the_newest_catalog_snapshot() {
        let cache = r#"{
            "older": {"stored_at_timestamp": 100, "payload": {"models": [
                {"id": "old-model", "label": "Old", "requires": null}
            ]}},
            "newer": {"stored_at_timestamp": 200, "payload": {"models": [
                {"id": "mistral-5-0-flash", "label": "Mistral 5 Flash (Preview)",
                 "aliases": ["mistral-5-flash"], "requires": null},
                {"id": "locked", "label": "Locked", "requires": {"kind": "higher_plan"}},
                {"id": "mistral-5-0-flash", "label": "Duplicate"},
                {"label": "No id"},
                {"id": "no-label"}
            ]}}
        }"#;
        assert_eq!(
            parse_catalog(cache),
            Some(vec![
                crate::models::ModelOption {
                    id: "mistral-5-0-flash".into(),
                    label: "Mistral 5 Flash (Preview)".into(),
                },
                crate::models::ModelOption { id: "no-label".into(), label: "no-label".into() },
            ])
        );
    }

    #[test]
    fn unusable_catalog_cache_yields_none() {
        assert_eq!(parse_catalog("not json"), None);
        assert_eq!(parse_catalog("{}"), None);
        assert_eq!(parse_catalog(r#"{"a": {"stored_at_timestamp": 1, "payload": {"models": []}}}"#), None);
        assert_eq!(
            parse_catalog(r#"{"a": {"payload": {"models": [{"requires": {"kind": "higher_plan"}}]}}}"#),
            None
        );
    }

    // Shapes captured from real `vibe -p --output streaming` output (vibe 3.1.4).
    #[test]
    fn parses_messages_reasoning_and_effects() {
        let events = parse_all(&[
            r#"{"id":"user-turn-a-1","sessionId":"s-1","type":"message","role":"user","content":[{"type":"text","text":"Read probe.txt"}]}"#,
            r#"{"id":"reasoning-b-0","sessionId":"s-1","type":"reasoning","text":"Need to read it."}"#,
            r##"{"id":"effect-c","sessionId":"s-1","type":"effect","title":"file_system.read_file","toolCallId":"PXiRvvPhT","detail":{"toolName":"file_system.read_file","display":{"summary":"Reading probe.txt"},"input":{"filePath":"probe.txt"},"state":{"status":"completed","outputText":"","output":{"content":"# Probe\n"},"display":{"success":true}}}}"##,
            r#"{"id":"effect-d","sessionId":"s-1","type":"effect","title":"mcp_hivemind_ask_user","toolCallId":"Q1","detail":{"toolName":"mcp_hivemind_ask_user","display":{"summary":"Asking"},"input":{"question":"A or B?","options":["A","B"]},"state":{"status":"completed","outputText":"Question delivered","display":{"success":true}}}}"#,
            r#"{"id":"assistant-e","sessionId":"s-1","type":"message","role":"assistant","content":[{"type":"text","text":"READ-OK"}]}"#,
            // An update of an already-seen entry must not produce events again.
            r#"{"id":"assistant-e","sessionId":"s-1","type":"message","role":"assistant","content":[{"type":"text","text":"READ-OK"}]}"#,
        ]);
        assert_eq!(
            events,
            vec![
                AgentEvent::Session("s-1".into()),
                AgentEvent::Transcript(EventData::Thinking { text: "Need to read it.".into() }),
                AgentEvent::Transcript(EventData::ToolUse {
                    id: "PXiRvvPhT".into(),
                    name: "file_system.read_file".into(),
                    summary: "Reading probe.txt".into(),
                    input: "{\n  \"filePath\": \"probe.txt\"\n}".into(),
                }),
                AgentEvent::Transcript(EventData::ToolResult {
                    tool_use_id: "PXiRvvPhT".into(),
                    content: "{\"content\":\"# Probe\\n\"}".into(),
                    is_error: false,
                }),
                AgentEvent::Transcript(EventData::Question {
                    question: "A or B?".into(),
                    options: vec!["A".into(), "B".into()],
                }),
                AgentEvent::Transcript(EventData::AssistantText { text: "READ-OK".into() }),
            ]
        );
    }

    #[test]
    fn running_effects_wait_for_the_settled_update() {
        let mut p = StreamParser::default();
        let running: Value = serde_json::from_str(
            r#"{"id":"effect-f","sessionId":"s-2","type":"effect","title":"bash","toolCallId":"c9","detail":{"toolName":"bash","input":{"command":"sleep 5"},"state":{"status":"running"}}}"#,
        )
        .unwrap();
        // Only the session id comes out of a not-yet-settled effect.
        assert!(p.parse(&running).iter().all(|e| matches!(e, AgentEvent::Session(_))));
        let done: Value = serde_json::from_str(
            r#"{"id":"effect-f","sessionId":"s-2","type":"effect","title":"bash","toolCallId":"c9","detail":{"toolName":"bash","input":{"command":"sleep 5"},"state":{"status":"completed","outputText":"done","display":{"success":true}}}}"#,
        )
        .unwrap();
        let events = p.parse(&done);
        assert_eq!(events.len(), 2, "tool use plus result once settled");
        assert!(
            matches!(&events[0], AgentEvent::Transcript(EventData::ToolUse { name, .. }) if name == "bash")
        );
        assert!(matches!(
            &events[1],
            AgentEvent::Transcript(EventData::ToolResult { content, is_error, .. }) if content == "done" && !is_error
        ));
        // And the settled entry is not repeated.
        assert!(p.parse(&done).is_empty());
    }

    // Captured from a real run with `--auto-approve`: here `state` and `toolCallId` sit beside
    // `detail`, not inside it.
    #[test]
    fn effect_with_top_level_state() {
        let line = r#"{"id":"effect-cbc28fdf-7912-52a7-9395-0e6e02f9d328","sessionId":"s-3","type":"effect","title":"file_system.write_file","detail":{"toolName":"file_system.write_file","display":{"summary":"Writing hello.txt"},"kind":"file_write","input":{"filePath":"/tmp/x/hello.txt","content":"hello"}},"state":{"status":"completed","outputText":"","display":{"success":true},"output":{"filePath":"/tmp/x/hello.txt","content":"hello"}},"toolCallId":"PFxKozLEQ"}"#;
        let events = parse_all(&[line]);
        assert_eq!(
            events,
            vec![
                AgentEvent::Session("s-3".into()),
                AgentEvent::Transcript(EventData::ToolUse {
                    id: "PFxKozLEQ".into(),
                    name: "file_system.write_file".into(),
                    summary: "Writing hello.txt".into(),
                    input: "{\n  \"content\": \"hello\",\n  \"filePath\": \"/tmp/x/hello.txt\"\n}".into(),
                }),
                AgentEvent::Transcript(EventData::ToolResult {
                    tool_use_id: "PFxKozLEQ".into(),
                    content: "{\"content\":\"hello\",\"filePath\":\"/tmp/x/hello.txt\"}".into(),
                    is_error: false,
                }),
            ]
        );
    }

    #[test]
    fn turn_result_comes_from_the_export() {
        let mut p = StreamParser::default();
        p.parse(&serde_json::from_str(
            r#"{"id":"assistant-g","sessionId":"s-9","type":"message","role":"assistant","content":[{"type":"text","text":"done"}]}"#,
        )
        .unwrap());
        let export = serde_json::from_str::<Value>(
            r#"{"outcome":"finished","session_id":"s-9","usage":{"input_tokens":100,"output_tokens":7,"cached_input_tokens":50,"total_tokens":157},"cost_usd":0.01}"#,
        )
        .unwrap();
        let AgentEvent::Transcript(EventData::TurnResult {
            is_error,
            text,
            cost_usd,
            input_tokens,
            output_tokens,
            duration_ms,
        }) = p.turn_result(&Some(export), 1500, false)
        else {
            panic!("expected a turn result");
        };
        assert!(!is_error);
        assert_eq!(text.as_deref(), Some("done"));
        assert!((cost_usd - 0.01).abs() < 1e-9);
        assert_eq!((input_tokens, output_tokens, duration_ms), (150, 7, 1500));

        // Without an export (killed outright) the turn counts as failed.
        let AgentEvent::Transcript(EventData::TurnResult { is_error, .. }) = p.turn_result(&None, 10, false)
        else {
            panic!("expected a turn result");
        };
        assert!(is_error);

        // A run we stopped past its question's grace counts as finished, not failed.
        let AgentEvent::Transcript(EventData::TurnResult { is_error, .. }) = p.turn_result(&None, 10, true)
        else {
            panic!("expected a turn result");
        };
        assert!(!is_error);
    }

    // A fake vibe that streams a settled ask_user call and then lingers silently, like an
    // agent waiting in `self.wait` instead of ending its turn.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_silent_cli_after_its_question_is_stopped() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("hivemind-vibe-linger-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("fake-vibe.sh");
        std::fs::write(
            &fake,
            "#!/bin/sh\n\
             echo '{\"id\":\"m1\",\"sessionId\":\"s-fake\",\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"working\"}]}'\n\
             echo '{\"id\":\"e1\",\"sessionId\":\"s-fake\",\"type\":\"effect\",\"title\":\"mcp_hivemind_ask_user\",\"toolCallId\":\"Q1\",\"detail\":{\"toolName\":\"mcp_hivemind_ask_user\",\"input\":{\"question\":\"A or B?\",\"options\":[\"A\",\"B\"]},\"state\":{\"status\":\"completed\",\"outputText\":\"Question delivered\",\"display\":{\"success\":true}}}}'\n\
             sleep 60\n",
        )
        .unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();

        let backend = VibeBackend {
            mcp_exe: fake.clone(),
            runs_dir: dir.join("runs"),
            exit_grace: Duration::from_millis(300),
        };
        std::fs::create_dir_all(&backend.runs_dir).unwrap();
        let run = backend
            .start(RunRequest {
                cwd: dir.clone(),
                prompt: "ask".into(),
                resume: None,
                options: crate::models::AgentOptions {
                    agent: "vibe".into(),
                    binary: Some(fake.clone()),
                    model: None,
                },
            })
            .unwrap();

        let mut events = Vec::new();
        let mut rx = run.events;
        let collect = async {
            while let Some(event) = rx.recv().await {
                events.push(event);
            }
        };
        tokio::time::timeout(Duration::from_secs(15), collect)
            .await
            .expect("the lingering CLI is stopped after the grace");

        assert!(events.iter().any(|e| matches!(e, AgentEvent::Session(id) if id == "s-fake")));
        assert!(
            events.iter().any(
                |e| matches!(e, AgentEvent::Transcript(EventData::Question { question, .. }) if question == "A or B?")
            ),
            "the question is delivered: {events:?}"
        );
        // The run ends as finished, not failed: the question stands and the ticket moves to
        // Needs Input, where its answer buttons work.
        assert!(
            events
                .iter()
                .any(|e| matches!(e, AgentEvent::Transcript(EventData::TurnResult { is_error: false, .. }))),
            "a successful turn result: {events:?}"
        );
        assert!(
            events.iter().any(|e| matches!(e, AgentEvent::Exited { error: None })),
            "a clean exit: {events:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
