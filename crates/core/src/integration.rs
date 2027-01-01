//! Overseer's optional connections to Claude Code, all documented features:
//!   * hooks       → `overseer hook` appends each event to ~/.overseer/events/<session>.jsonl (async, prints nothing, exits 0)
//!   * status line → `overseer statusline` saves the status JSON and prints a short line
//!   * permission prompts → `overseer permission`, see [`crate::permissions`]
//!
//! The same program is used for all of them, so there is nothing extra to install.

use crate::models::StatusSnapshot;
use crate::settings::{self, Object};
use crate::time::{self, Ms};
use crate::{paths, text, ActionResult};
use serde_json::{json, Value};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;

pub const HOOK_EVENTS: [&str; 9] = [
    "SessionStart",
    "UserPromptSubmit",
    "PreToolUse",
    "PostToolUse",
    "PermissionRequest",
    "Notification",
    "Stop",
    "SubagentStop",
    "SessionEnd",
];
const MAX_EVENTS_FILE: u64 = 2_000_000;

/// The command Claude Code runs. Hooks go through bash on Windows when Git Bash exists, so forward slashes and quotes keep it portable.
pub fn command_for(exe: &Path, mode: &str) -> String {
    format!("\"{}\" {mode}", exe.to_string_lossy().replace('\\', "/"))
}

fn is_ours(command: &str, mode: &str) -> bool {
    command.to_lowercase().contains("overseer") && command.strip_suffix(mode).is_some_and(|c| c.ends_with(' '))
}

// ---------- called by Claude Code ----------

/// `overseer hook`. Never fails and never prints, so Claude Code is never affected.
pub fn run_hook(mut stdin: impl Read) {
    let mut raw = vec![];
    let _ = stdin.read_to_end(&mut raw);
    let Ok(Value::Object(mut o)) = serde_json::from_slice(&raw) else { return };
    let Some(id) = o.get("session_id").and_then(Value::as_str).filter(|s| paths::safe_file_name(s)).map(str::to_string) else { return };
    // keep events small: drop large tool payloads, keep what the app shows
    o.shift_remove("tool_response");
    o.shift_remove("last_assistant_message");
    if let Some(input) = o.get_mut("tool_input").and_then(Value::as_object_mut) {
        for v in input.values_mut() {
            if let Value::String(s) = v {
                if let Some((cut, _)) = s.char_indices().nth(400) {
                    s.truncate(cut);
                }
            }
        }
    }
    o.insert("_overseer_time".into(), time::to_iso_utc(time::now()).into());
    let file = paths::events_dir().join(id + ".jsonl");
    // one write call, so events from hooks running at the same time don't mix
    let line = Value::Object(o).to_string() + "\n";
    let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&file) else { return };
    let _ = f.write_all(line.as_bytes());
    if f.metadata().is_ok_and(|m| m.len() >= MAX_EVENTS_FILE) {
        drop(f);
        keep_newer_half(&file);
    }
}

fn keep_newer_half(file: &Path) {
    let Ok(bytes) = fs::read(file) else { return };
    let half = bytes.len() / 2;
    if let Some(nl) = bytes[half..].iter().position(|b| *b == b'\n') {
        let _ = paths::write_atomic(file, &bytes[half + nl + 1..], ".tmp");
    }
}

/// `overseer statusline`. Saves the JSON and prints one short line for Claude Code to show.
pub fn run_status_line(mut stdin: impl Read, mut stdout: impl Write) {
    let mut raw = vec![];
    let _ = stdin.read_to_end(&mut raw);
    let Ok(Value::Object(o)) = serde_json::from_slice(&raw) else { return };
    if let Some(id) = o.get("session_id").and_then(Value::as_str).filter(|s| paths::safe_file_name(s)) {
        let _ = paths::write_atomic(&paths::status_line_dir().join(format!("{id}.json")), &raw, ".tmp");
    }
    let _ = stdout.write_all(render_status(&status_from(&o)).as_bytes());
    let _ = stdout.flush();
}

pub fn parse_status(raw: &[u8]) -> Option<StatusSnapshot> {
    serde_json::from_slice::<Object>(raw).ok().map(|o| status_from(&o))
}

fn status_from(o: &Object) -> StatusSnapshot {
    let at = |path: &[&str]| settings::get_in(o, path);
    let text = |path: &[&str]| at(path).and_then(Value::as_str).map(str::to_string);
    let number = |path: &[&str]| match at(path)? {
        Value::String(s) => s.trim().parse::<f64>().ok(),
        v => v.as_f64(),
    };
    let epoch = |path: &[&str]| number(path).filter(|n| *n > 0.0).map(|n| n as Ms * time::SEC);
    StatusSnapshot {
        updated: 0,
        model_id: text(&["model", "id"]),
        model_name: text(&["model", "display_name"]),
        cost_usd: number(&["cost", "total_cost_usd"]),
        context_used_percent: number(&["context_window", "used_percentage"]),
        context_window_size: number(&["context_window", "context_window_size"]).map(|n| n as i64),
        five_hour_used_percent: number(&["rate_limits", "five_hour", "used_percentage"]),
        five_hour_resets_at: epoch(&["rate_limits", "five_hour", "resets_at"]),
        weekly_used_percent: number(&["rate_limits", "seven_day", "used_percentage"]),
        weekly_resets_at: epoch(&["rate_limits", "seven_day", "resets_at"]),
    }
}

/// "Opus 5.5 · ctx 42% · 5h 63% · 7d 13% · $1.23"
pub fn render_status(s: &StatusSnapshot) -> String {
    let mut parts = vec![s.model_name.clone().unwrap_or_else(|| text::pretty_model(s.model_id.as_deref()))];
    for (label, v) in [("ctx", s.context_used_percent), ("5h", s.five_hour_used_percent), ("7d", s.weekly_used_percent)] {
        parts.extend(v.map(|v| format!("{label} {}", text::percent(v))));
    }
    parts.extend(s.cost_usd.filter(|c| *c > 0.0).map(|c| format!("${c:.2}")));
    parts.join(" · ")
}

// ---------- what is installed ----------

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Installed {
    /// Every event has Overseer's hook.
    pub hooks: bool,
    /// At least one event does (also after a partial install).
    pub any_hook: bool,
    pub permission: bool,
    pub status_line: bool,
    /// The status line command, whoever added it.
    pub status_line_command: Option<String>,
}

pub fn installed(root: &Object) -> Installed {
    let rows = settings::hook_rows(root);
    let has = |event: &str| rows.iter().any(|r| r.event == event && is_ours(&r.command, "hook"));
    let command = settings::get_in(root, &["statusLine", "command"]).and_then(Value::as_str).map(str::to_string);
    Installed {
        hooks: HOOK_EVENTS.iter().all(|e| has(e)),
        any_hook: rows.iter().any(|r| is_ours(&r.command, "hook")),
        permission: rows.iter().any(|r| r.event == "PermissionRequest" && is_ours(&r.command, "permission")),
        status_line: command.as_deref().is_some_and(|c| is_ours(c, "statusline")),
        status_line_command: command,
    }
}

pub fn installed_now() -> Installed {
    installed(&settings::read().unwrap_or_default())
}

// ---------- install / uninstall ----------

pub fn install_hooks(exe: &Path) -> ActionResult {
    settings::update(
        |root| {
            for event in HOOK_EVENTS {
                settings::remove_hooks_in(root, event, |c| is_ours(c, "hook"));
                let handler = json!({ "type": "command", "command": command_for(exe, "hook"), "async": true, "timeout": 10 });
                let mut group = json!({ "hooks": [handler] });
                if matches!(event, "PreToolUse" | "PostToolUse" | "PermissionRequest") {
                    group["matcher"] = "*".into();
                }
                settings::array_at(settings::object_at(root, "hooks"), event).push(group);
            }
        },
        "Live events turned on. New sessions will report what they're doing to Overseer.",
    )
}

pub fn uninstall_hooks() -> ActionResult {
    settings::update(
        |root| {
            let events: Vec<String> = root.get("hooks").and_then(Value::as_object).into_iter().flatten().map(|(k, _)| k.clone()).collect();
            for e in events {
                settings::remove_hooks_in(root, &e, |c| is_ours(c, "hook"));
            }
        },
        "Live events turned off.",
    )
}

/// `wait_seconds`: how long a prompt waits for an answer in Overseer before Claude Code asks in the terminal.
pub fn install_permission_hook(exe: &Path, wait_seconds: u64) -> ActionResult {
    settings::update(
        |root| {
            settings::remove_hooks_in(root, "PermissionRequest", |c| is_ours(c, "permission"));
            let handler = json!({ "type": "command", "command": command_for(exe, "permission"), "timeout": wait_seconds + 15 });
            settings::array_at(settings::object_at(root, "hooks"), "PermissionRequest").push(json!({ "matcher": "*", "hooks": [handler] }));
        },
        "New sessions will send permission prompts here while Overseer is open.",
    )
}

pub fn uninstall_permission_hook() -> ActionResult {
    settings::update(
        |root| settings::remove_hooks_in(root, "PermissionRequest", |c| is_ours(c, "permission")),
        "Permission prompts will only be asked in the terminal.",
    )
}

pub fn install_status_line(exe: &Path, replace_existing: bool) -> ActionResult {
    let now = installed_now();
    if let Some(c) = now.status_line_command.filter(|_| !now.status_line && !replace_existing) {
        return ActionResult::bad(format!("You already have a status line ({c}). Overseer won't replace it unless you confirm."));
    }
    settings::set(Some(json!({ "type": "command", "command": command_for(exe, "statusline"), "padding": 0 })), &["statusLine"])
        .say("Status line turned on. Exact context use and plan limits will show for terminal sessions.")
}

pub fn uninstall_status_line() -> ActionResult {
    if !installed_now().status_line {
        return ActionResult::good("Overseer's status line isn't installed.");
    }
    settings::set(None, &["statusLine"]).say("Status line removed.")
}

/// Takes out everything Overseer added to settings.json (used by the uninstaller).
pub fn remove_all() -> Vec<ActionResult> {
    let now = installed_now();
    vec![
        if now.any_hook { uninstall_hooks() } else { ActionResult::good("No Overseer hooks installed.") },
        uninstall_status_line(),
        if now.permission { uninstall_permission_hook() } else { ActionResult::good("No permission hook installed.") },
    ]
}
