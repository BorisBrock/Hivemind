use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, specta::Type, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: i64,
    pub name: String,
    pub path: String,
    pub color_index: i64,
    pub hidden: bool,
    /// Position in the sidebar. Ordered across all groups, so it is also the order within one.
    pub sort_order: i64,
    pub created_at: DateTime<Utc>,
    /// `None` for projects that are in no group.
    pub group_id: Option<i64>,
}

#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct NewProject {
    pub name: String,
    pub path: String,
    /// Picks the next unused palette slot when omitted.
    pub color_index: Option<i64>,
    #[serde(default)]
    pub group_id: Option<i64>,
}

#[derive(Debug, Clone, Default, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ProjectPatch {
    pub name: Option<String>,
    pub path: Option<String>,
    pub color_index: Option<i64>,
    pub hidden: Option<bool>,
    /// `Some(None)` takes the project out of its group.
    #[serde(default, deserialize_with = "double_option")]
    #[specta(optional, type = Option<i64>)]
    pub group_id: Option<Option<i64>>,
}

/// Lets a patch tell "leave unchanged" (missing) from "set to null".
fn double_option<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

/// Where a project goes when the sidebar is rearranged.
#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ProjectPlacement {
    pub id: i64,
    pub group_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize, specta::Type, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ProjectGroup {
    pub id: i64,
    pub name: String,
    /// Collapsed in the sidebar.
    pub collapsed: bool,
    pub sort_order: i64,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct GroupPatch {
    pub name: Option<String>,
    pub collapsed: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "TEXT", rename_all = "snake_case")]
pub enum TicketStatus {
    Planning,
    Ready,
    InProgress,
    NeedsInput,
    Done,
}

impl TicketStatus {
    /// Moves the user may make on the board. Everything else goes through the agent manager
    /// (sending a Done ticket straight to Ready needs a comment, so it is not a plain move).
    /// Done → Planning keeps the agent session, so feedback can be written there at leisure
    /// (as does cancelling an active ticket).
    pub fn user_can_move_to(self, to: TicketStatus) -> bool {
        use TicketStatus::*;
        self == to || matches!((self, to), (Planning, Ready) | (Ready, Planning) | (Done, Planning))
    }

    /// The agent is running or waiting for the user.
    pub fn is_active(self) -> bool {
        matches!(self, TicketStatus::InProgress | TicketStatus::NeedsInput)
    }
}

#[derive(Debug, Clone, Serialize, specta::Type, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Ticket {
    pub id: i64,
    pub project_id: i64,
    pub title: String,
    pub body: String,
    pub status: TicketStatus,
    pub position: f64,
    /// Runs as soon as it is Ready, alongside the project's sequential queue. Meant for
    /// tickets that change nothing (questions, analysis).
    pub parallel: bool,
    pub agent_session_id: Option<String>,
    /// The agent that owns `agent_session_id`.
    pub agent: Option<String>,
    pub pending_prompt: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// When the ticket was closed and moved to the trash; `None` while it is on the board.
    pub archived_at: Option<DateTime<Utc>>,
    /// Model picked for this ticket and the agent it was picked for. Only used when that agent
    /// runs the ticket; otherwise (and when `None`) the agent's default from the settings applies.
    pub model: Option<String>,
    pub model_agent: Option<String>,
}

/// A model for one agent, e.g. `opus` for `claude` or `opencode/big-pickle` for `opencode`.
#[derive(Debug, Clone, PartialEq, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ModelChoice {
    pub agent: String,
    pub model: String,
}

/// An entry of the model picker.
#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ModelOption {
    /// Passed to the agent's `--model`.
    pub id: String,
    pub label: String,
}

/// One entry of a ticket's transcript.
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TicketEvent {
    pub id: i64,
    pub ticket_id: i64,
    pub seq: i64,
    pub created_at: DateTime<Utc>,
    pub data: EventData,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum EventData {
    /// A prompt sent to the agent: the ticket body, a reply or a comment.
    UserPrompt {
        text: String,
    },
    AssistantText {
        text: String,
    },
    Thinking {
        text: String,
    },
    /// `summary` is a short human-readable form (command, file path, …); `input` is pretty JSON.
    ToolUse {
        id: String,
        name: String,
        summary: String,
        input: String,
    },
    ToolResult {
        tool_use_id: String,
        content: String,
        is_error: bool,
    },
    /// The agent asked the user via the `ask_user` tool, or ended its turn blocked on the user.
    Question {
        question: String,
        options: Vec<String>,
    },
    /// End of an agent turn.
    TurnResult {
        is_error: bool,
        text: Option<String>,
        cost_usd: f64,
        input_tokens: i64,
        output_tokens: i64,
        duration_ms: i64,
    },
    Error {
        message: String,
    },
    /// Notes from Hivemind itself (started, cancelled, interrupted, …).
    System {
        message: String,
    },
}

#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct NewTicket {
    pub project_id: i64,
    pub title: String,
    pub body: String,
    #[serde(default)]
    pub parallel: bool,
    /// `None` runs the agent's default model.
    #[serde(default)]
    pub model: Option<ModelChoice>,
}

#[derive(Debug, Clone, Default, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TicketPatch {
    pub title: Option<String>,
    pub body: Option<String>,
    pub parallel: Option<bool>,
    /// `Some(None)` goes back to the agent's default model. Can change at any time; a running
    /// agent picks it up with its next turn.
    #[serde(default, deserialize_with = "double_option")]
    #[specta(optional, type = Option<ModelChoice>)]
    pub model: Option<Option<ModelChoice>>,
    /// Feedback for the agent of a ticket sent back from Done to Planning; it becomes the next
    /// prompt of the same session. Only in Planning, only with a session; empty clears it.
    pub feedback: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub theme: String,
    pub palette: String,
    /// Agent for new sessions: `claude`, `opencode` or `vibe`.
    pub agent: String,
    /// Paths of the agent executables; empty means "find it on PATH".
    pub claude_path: String,
    pub opencode_path: String,
    pub vibe_path: String,
    /// Models passed to the agents (e.g. `sonnet`, `opencode/big-pickle`, a Vibe model alias);
    /// empty means the agent's own default.
    pub claude_model: String,
    pub opencode_model: String,
    pub vibe_model: String,
    /// Where projects without a group are listed in the sidebar: `top` or `bottom`.
    pub ungrouped_projects: String,
    /// Whether the transcript shows each entry's local time and the gap to the previous entry.
    pub transcript_timestamps: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "midnight".into(),
            palette: "vivid".into(),
            agent: "claude".into(),
            claude_path: String::new(),
            opencode_path: String::new(),
            vibe_path: String::new(),
            claude_model: String::new(),
            opencode_model: String::new(),
            vibe_model: String::new(),
            ungrouped_projects: "top".into(),
            transcript_timestamps: true,
        }
    }
}

/// Plan usage window reported by Claude Code (`rate_limit_event`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct UsageWindow {
    /// Share of the window's limit used, 0.0–1.0.
    pub utilization: f64,
    pub resets_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct UsageLimits {
    /// Claude's 5-hour session window.
    pub five_hour: Option<UsageWindow>,
    pub seven_day: Option<UsageWindow>,
    /// When Claude last reported these numbers.
    pub reported_at: Option<DateTime<Utc>>,
    /// Set when Claude reported the limit as reached: when it lifts again.
    #[serde(default)]
    pub rejected_until: Option<DateTime<Utc>>,
}

/// The Vibe Code monthly allowance, read from Mistral's billing API the same way
/// Vibe's own `/usage` view reads it (via the helper in `agent::vibe_usage`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct VibeBudget {
    /// Share of the monthly allowance used, 0.0–1.0.
    pub utilization: f64,
    pub resets_at: Option<DateTime<Utc>>,
    /// The plan's name, e.g. "INDIVIDUAL".
    pub plan: Option<String>,
    /// Usage past 100% is billed instead of paused.
    pub payg: bool,
    /// When we last read these numbers.
    pub reported_at: Option<DateTime<Utc>>,
}

/// What the status bar shows.
#[derive(Debug, Clone, Default, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub limits: UsageLimits,
    /// Mistral Vibe's monthly allowance; None when there is nothing to show.
    pub vibe_budget: Option<VibeBudget>,
    /// Totals of the last 7 days, summed from finished agent turns.
    pub week_input_tokens: i64,
    pub week_output_tokens: i64,
    pub week_cost_usd: f64,
    /// An agent hit its usage limit: Ready tickets wait until then and start by themselves.
    pub paused_until: Option<DateTime<Utc>>,
}

/// How to run an agent, taken from the settings at the start of each run.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AgentOptions {
    pub agent: String,
    pub binary: Option<std::path::PathBuf>,
    pub model: Option<String>,
}

impl AgentOptions {
    pub fn for_agent(s: &Settings, agent: &str) -> Self {
        let set = |v: &str| Some(v.trim()).filter(|v| !v.is_empty()).map(String::from);
        let (path, model) = match agent {
            "opencode" => (&s.opencode_path, &s.opencode_model),
            "vibe" => (&s.vibe_path, &s.vibe_model),
            _ => (&s.claude_path, &s.claude_model),
        };
        Self { agent: agent.into(), binary: set(path).map(Into::into), model: set(model) }
    }

    /// Options for running `ticket` with `agent`: the ticket's own model wins over the default
    /// if it was picked for that agent.
    pub fn for_ticket(s: &Settings, agent: &str, ticket: &Ticket) -> Self {
        let mut options = Self::for_agent(s, agent);
        if ticket.model_agent.as_deref() == Some(agent)
            && let Some(model) = ticket.model.as_deref().map(str::trim).filter(|m| !m.is_empty())
        {
            options.model = Some(model.into());
        }
        options
    }
}
