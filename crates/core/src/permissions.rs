//! Lets you answer permission prompts from Overseer, using Claude Code's documented PermissionRequest hook.
//!
//! `overseer permission` (a synchronous hook) writes the request to ~/.overseer/pending and waits for an
//! answer file from the app. It only waits while Overseer is open (a heartbeat file), and gives up after the
//! configured number of seconds, so Claude Code then asks in the terminal as usual.

use crate::settings::Object;
use crate::time::{self, Ms};
use crate::{paths, text, ActionResult};
use serde_json::{json, Value};
use std::fs;
use std::hash::{BuildHasher, Hasher};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A permission prompt that a running session has handed to Overseer.
#[derive(Debug, Clone, PartialEq)]
pub struct Pending {
    pub id: String,
    pub session_id: String,
    pub cwd: Option<String>,
    pub tool: String,
    /// What the tool wants to do: the command, file path, URL…
    pub detail: String,
    /// Claude's own one-line reason, when the tool has one (Bash's description).
    pub reason: Option<String>,
    /// The rules "Always allow" would add, e.g. Bash(npm test:*).
    pub rules: Vec<String>,
    pub asked: Ms,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    AllowOnce,
    /// localSettings (this project) or userSettings (every project)
    AllowAlways(String),
    Deny(Option<String>),
}

// ---------- app side ----------

/// Tells hooks that the app is open. Call it every few seconds.
pub fn heartbeat() {
    let _ = fs::write(paths::alive_file(), time::to_iso_utc(time::now()));
}

pub fn clear_heartbeat() {
    let _ = fs::remove_file(paths::alive_file());
}

pub fn app_is_running() -> bool {
    time::modified(&paths::alive_file()) > time::now() - 20 * time::SEC
}

/// Requests still waiting for an answer, oldest first.
pub fn pending() -> Vec<Pending> {
    let mut list = vec![];
    for f in fs::read_dir(paths::pending_dir()).into_iter().flatten().flatten().map(|e| e.path()) {
        if f.extension().is_none_or(|e| e != "json") {
            continue;
        }
        if time::modified(&f) < time::now() - 30 * time::MIN {
            let _ = fs::remove_file(&f);
            continue;
        }
        let id = f.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        if let Some(o) = fs::read(&f).ok().and_then(|b| serde_json::from_slice::<Object>(&b).ok()) {
            list.push(from_input(&o, id));
        }
    }
    list.sort_by_key(|p| p.asked);
    list
}

pub fn answer(id: &str, a: &Answer) -> ActionResult {
    if id.is_empty() || id.len() > 64 || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return ActionResult::bad("Unknown request.");
    }
    if !paths::pending_dir().join(format!("{id}.json")).exists() {
        return ActionResult::bad("That request is no longer waiting. It was answered in the terminal or timed out.");
    }
    let o = match a {
        Answer::AllowOnce => json!({ "behavior": "allow" }),
        Answer::AllowAlways(to) => json!({ "behavior": "allow", "always": to }),
        Answer::Deny(None) => json!({ "behavior": "deny" }),
        Answer::Deny(Some(m)) => json!({ "behavior": "deny", "message": m }),
    };
    match paths::write_atomic(&paths::answers_dir().join(format!("{id}.json")), o.to_string(), ".tmp") {
        Ok(()) => ActionResult::good("Sent."),
        Err(e) => ActionResult::bad(format!("Couldn't send the answer: {e}")),
    }
}

fn read_answer(file: &Path) -> Option<Answer> {
    let o: Object = serde_json::from_slice(&fs::read(file).ok()?).ok()?;
    let text = |k: &str| o.get(k).and_then(Value::as_str).filter(|s| !s.trim().is_empty()).map(str::to_string);
    match text("behavior")?.as_str() {
        "allow" => Some(text("always").map_or(Answer::AllowOnce, Answer::AllowAlways)),
        "deny" => Some(Answer::Deny(text("message"))),
        _ => None,
    }
}

// ---------- hook side ----------

/// `overseer permission`. Prints a decision only when you answered in Overseer; otherwise prints nothing.
pub fn run_hook(mut stdin: impl Read, mut stdout: impl Write, wait: Duration, poll: Duration) {
    let mut raw = vec![];
    let _ = stdin.read_to_end(&mut raw);
    let Ok(mut input) = serde_json::from_slice::<Object>(&raw) else { return };
    if !app_is_running() {
        return;
    }
    let id = new_id();
    let files = Files { pending: paths::pending_dir().join(format!("{id}.json")), answer: paths::answers_dir().join(format!("{id}.json")) };
    input.insert("_overseer_time".into(), time::to_iso_utc(time::now()).into());
    if paths::write_atomic(&files.pending, Value::Object(input.clone()).to_string(), ".tmp").is_err() {
        return;
    }
    let start = Instant::now();
    while start.elapsed() < wait {
        if files.answer.exists() {
            if let Some(a) = read_answer(&files.answer) {
                let _ = stdout.write_all(build_output(&input, &a).to_string().as_bytes());
                let _ = stdout.flush();
            }
            return;
        }
        if !files.pending.exists() {
            return; // dismissed in the app
        }
        std::thread::sleep(poll);
    }
}

/// Removes the request and its answer however the hook ends.
struct Files {
    pending: PathBuf,
    answer: PathBuf,
}
impl Drop for Files {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.pending);
        let _ = fs::remove_file(&self.answer);
    }
}

fn new_id() -> String {
    // RandomState is seeded by the operating system; time and pid keep ids apart as well
    let mut h = std::hash::RandomState::new().build_hasher();
    h.write_i64(time::now());
    h.write_u32(std::process::id());
    format!("{:016x}", h.finish())
}

/// The JSON Claude Code expects back from a PermissionRequest hook.
pub fn build_output(input: &Object, a: &Answer) -> Value {
    let decision = match a {
        Answer::AllowOnce => json!({ "behavior": "allow" }),
        Answer::AllowAlways(to) => {
            let mut rules = rule_update(input);
            rules["destination"] = to.as_str().into();
            json!({ "behavior": "allow", "updatedPermissions": [rules] })
        }
        Answer::Deny(m) => json!({ "behavior": "deny", "message": m.as_deref().unwrap_or("The user denied this in Overseer.") }),
    };
    json!({ "hookSpecificOutput": { "hookEventName": "PermissionRequest", "decision": decision } })
}

/// Claude Code's own suggested rule when it gives one, otherwise a rule for exactly this call.
fn rule_update(input: &Object) -> Value {
    let suggested = input
        .get("permission_suggestions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|s| s["type"] == "addRules" && s["rules"].as_array().is_some_and(|r| !r.is_empty()));
    if let Some(s) = suggested {
        return s.clone();
    }
    let tool = input.get("tool_name").and_then(Value::as_str).unwrap_or("");
    let mut rule = json!({ "toolName": tool });
    if tool == "Bash" {
        if let Some(c) = input.get("tool_input").and_then(|t| t["command"].as_str()) {
            rule["ruleContent"] = c.into();
        }
    }
    json!({ "type": "addRules", "rules": [rule], "behavior": "allow" })
}

/// The rules in the form settings.json uses, e.g. Bash(npm test:*).
pub fn rule_texts(input: &Object) -> Vec<String> {
    let update = rule_update(input);
    let rules = update["rules"].as_array().into_iter().flatten();
    rules
        .map(|r| {
            let tool = r["toolName"].as_str().unwrap_or("");
            r["ruleContent"].as_str().map_or(tool.to_string(), |c| format!("{tool}({c})"))
        })
        .collect()
}

pub fn from_input(o: &Object, id: String) -> Pending {
    let text = |k: &str| o.get(k).and_then(Value::as_str).map(str::to_string);
    let input = |k: &str| o.get("tool_input").and_then(|t| t[k].as_str()).filter(|s| !s.trim().is_empty());
    let tool = text("tool_name").unwrap_or_else(|| "a tool".into());
    let detail = ["command", "file_path", "url", "pattern", "query", "prompt"].into_iter().find_map(input).unwrap_or("");
    let asked = text("_overseer_time").map_or(0, |t| time::parse(&t));
    Pending {
        id,
        session_id: text("session_id").unwrap_or_default(),
        cwd: text("cwd"),
        detail: text::one_line(detail, 400),
        reason: if tool == "Bash" { input("description").map(str::to_string) } else { None },
        rules: rule_texts(o),
        asked: if asked == 0 { time::now() } else { asked },
        tool,
    }
}

/// The settings file that "Always allow" writes to.
pub fn file_for(destination: &str, cwd: Option<&str>) -> PathBuf {
    match (destination, cwd) {
        ("userSettings", _) | (_, None) => paths::settings_file(),
        ("projectSettings", Some(d)) => Path::new(d).join(".claude").join("settings.json"),
        (_, Some(d)) => Path::new(d).join(".claude").join("settings.local.json"),
    }
}
