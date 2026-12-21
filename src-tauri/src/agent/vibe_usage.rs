//! The Vibe Code monthly allowance for the status bar.
//!
//! Vibe's `/usage` view reads Mistral's billing API (`/v1/billing/subscription` and
//! `/v1/billing/budget`) with the user's own Mistral credential, but exposes the
//! numbers only in its terminal UI. The helper `vibe_usage.py` (embedded below) runs
//! the same read with the Python of the Vibe install, so Hivemind needs no
//! credential handling of its own. The helper's imports are Vibe-internal and may
//! move when Vibe updates: then it exits non-zero and we keep the last reading
//! rather than showing nothing or breaking.

use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::Deserialize;

use super::{process, vibe};
use crate::models::VibeBudget;

/// The helper, run as `python -c <source>` with the Vibe install's interpreter.
const HELPER: &str = include_str!("vibe_usage.py");
/// Billing reads time out at 3 s inside Vibe; config loading and Python start add
/// a little, so 30 s is generous.
const TIMEOUT: Duration = Duration::from_secs(30);

/// What a read of the allowance brought back.
#[derive(Debug, Clone, PartialEq)]
pub enum BudgetRead {
    /// The helper ran: the budget, or None when there is nothing to show
    /// (signed out, no Mistral key, no Vibe plan).
    Read(Option<VibeBudget>),
    /// The helper could not run or answer: keep the last reading.
    Failed,
}

/// The helper's JSON answer; unexpected shapes fail the read defensively.
/// Keys are snake_case, as the helper prints them.
#[derive(Debug, Deserialize)]
struct HelperAnswer {
    available: bool,
    usage_percentage: Option<f64>,
    reset_at: Option<String>,
    plan: Option<String>,
    payg: Option<bool>,
}

/// Maps the helper's stdout to what Hivemind does with it. `Ok` means the helper
/// exited 0, so its answer is authoritative; anything else keeps the last reading.
fn parse(result: std::result::Result<String, String>, now: DateTime<Utc>) -> BudgetRead {
    let Ok(stdout) = result else { return BudgetRead::Failed };
    let line = stdout.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or_default();
    let Ok(answer) = serde_json::from_str::<HelperAnswer>(line) else {
        return BudgetRead::Failed;
    };
    if !answer.available {
        return BudgetRead::Read(None);
    }
    let Some(percentage) = answer.usage_percentage else {
        return BudgetRead::Failed;
    };
    let resets_at = answer
        .reset_at
        .as_deref()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|t| t.with_timezone(&Utc));
    BudgetRead::Read(Some(VibeBudget {
        utilization: percentage / 100.0,
        resets_at,
        plan: answer.plan,
        payg: answer.payg.unwrap_or(false),
        reported_at: Some(now),
    }))
}

/// The interpreter of the Vibe install: next to the `vibe` binary (uv and pipx
/// installs), else any `python3` on PATH — the helper itself reports when the
/// `vibe` package is not importable there.
fn python_for(binary: &Path) -> Option<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(resolved) = std::fs::canonicalize(binary)
        && let Some(dir) = resolved.parent()
    {
        dirs.push(dir.to_path_buf());
    }
    if let Some(dir) = binary.parent() {
        dirs.push(dir.to_path_buf());
    }
    for dir in dirs {
        for name in ["python", "python3", "python.exe", "python3.exe"] {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    which::which("python3").ok().or_else(|| which::which("python").ok())
}

/// Reads the allowance once. `configured` is the user's Vibe binary setting.
pub async fn read(configured: Option<&Path>) -> BudgetRead {
    let Ok(binary) = vibe::find(configured) else { return BudgetRead::Failed };
    let Some(python) = python_for(&binary) else { return BudgetRead::Failed };
    let result = process::output(&python, &["-c", HELPER], TIMEOUT).await.map_err(|e| e.to_string());
    parse(result, Utc::now())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> DateTime<Utc> {
        DateTime::from_timestamp(1_800_000_000, 0).unwrap()
    }

    #[test]
    fn a_budget_read_maps_to_the_model() {
        let out = r#"{"available": true, "plan": "INDIVIDUAL", "payg": false, "usage_percentage": 6.25, "reset_at": "2027-01-01T00:00:00Z"}"#;
        let BudgetRead::Read(Some(budget)) = parse(Ok(out.into()), now()) else {
            panic!("expected a budget");
        };
        assert_eq!(budget.utilization, 0.0625);
        assert_eq!(budget.plan.as_deref(), Some("INDIVIDUAL"));
        assert!(!budget.payg);
        assert_eq!(
            budget.resets_at,
            DateTime::parse_from_rfc3339("2027-01-01T00:00:00Z").ok().map(|t| t.with_timezone(&Utc))
        );
        assert_eq!(budget.reported_at, Some(now()));
    }

    #[test]
    fn no_plan_clears_the_budget() {
        assert_eq!(parse(Ok(r#"{"available": false}"#.into()), now()), BudgetRead::Read(None));
    }

    #[test]
    fn a_failed_helper_keeps_the_last_reading() {
        // Exit 2 (Vibe updated, no network): process::output errs.
        assert_eq!(parse(Err("helper failed".into()), now()), BudgetRead::Failed);
        // Garbage on stdout is not an answer either.
        assert_eq!(parse(Ok("traceback ...".into()), now()), BudgetRead::Failed);
        // Available without a percentage is a shape we do not know.
        assert_eq!(parse(Ok(r#"{"available": true}"#.into()), now()), BudgetRead::Failed);
    }

    #[test]
    fn payg_and_a_missing_reset_are_tolerated() {
        let out = r#"{"available": true, "usage_percentage": 120.0, "payg": true}"#;
        let BudgetRead::Read(Some(budget)) = parse(Ok(out.into()), now()) else {
            panic!("expected a budget");
        };
        assert_eq!(budget.utilization, 1.2);
        assert!(budget.payg);
        assert_eq!(budget.resets_at, None);
    }
}
