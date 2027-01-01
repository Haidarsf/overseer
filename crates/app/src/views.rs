//! Builds what each page shows, as JSON with finished texts. The pages in `ui/` only draw it.

use crate::state::App;
use overseer_core::config::{self, Config, Preset};
use overseer_core::conversation::{self, Role};
use overseer_core::models::{EventKind, Session, SessionState};
use overseer_core::permissions::Pending;
use overseer_core::redact::Redactor;
use overseer_core::settings::{self, Object};
use overseer_core::store::Snapshot;
use overseer_core::time::{self, Ms};
use overseer_core::{claude_files, integration, paths, reports, text, tools, updates};
use serde::Serialize;
use serde_json::{json, Value};
use std::borrow::Borrow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

const SESSIONS_SHOWN: usize = 80;

pub struct Counts {
    pub needs: usize,
    pub working: usize,
    pub turn: usize,
    pub open: usize,
}

impl Counts {
    pub fn of(snap: &Snapshot, pending: &[Pending]) -> Self {
        let states: Vec<_> = snap.top.iter().map(|s| state_of(s, pending)).collect();
        let n = |x| states.iter().filter(|s| **s == x).count();
        Self {
            needs: n(SessionState::Needs),
            working: n(SessionState::Working),
            turn: n(SessionState::Idle),
            open: snap.top.iter().filter(|s| s.is_live()).count(),
        }
    }
    pub fn text(&self) -> String {
        if self.needs > 0 {
            let s = if self.needs == 1 { "s" } else { "" };
            format!("{} need{s} you · {} working · {} open", self.needs, self.working, self.open)
        } else {
            format!("{} open · {} working", self.open, self.working)
        }
    }
}

fn state_of(s: &Session, pending: &[Pending]) -> SessionState {
    match s.state() {
        SessionState::Ended => SessionState::Ended,
        _ if pending.iter().any(|p| *p.session_id == *s.id) => SessionState::Needs,
        st => st,
    }
}

fn project(cwd: Option<&str>, red: Redactor) -> String {
    red.name(paths::folder_name(cwd.unwrap_or("")))
}

// ================= permission prompts =================

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingView {
    id: String,
    file: Option<std::path::PathBuf>,
    pub title: String,
    project: String,
    pub ask: String,
    detail: String,
    reason: String,
    rule: String,
    asked: Ms,
}

pub fn pending(p: &Pending, snap: &Snapshot, red: Redactor) -> PendingView {
    let s = snap.by_id(&p.session_id);
    PendingView {
        id: p.id.clone(),
        file: s.map(|s| s.file.clone()),
        title: red.title(s.map_or("A Claude session", |s| s.title()), &p.session_id),
        project: project(p.cwd.as_deref().or(s.and_then(|s| s.cwd.as_deref())), red),
        ask: match p.tool.as_str() {
            "Bash" => "wants to run a command".into(),
            "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => "wants to change a file".into(),
            "WebFetch" | "WebSearch" => "wants to use the web".into(),
            t => format!("wants to use {}", tools::label(t)),
        },
        detail: red.name(&p.detail),
        reason: p.reason.clone().filter(|_| !red.enabled).unwrap_or_default(),
        rule: if red.enabled { "this rule".into() } else { p.rules.join(", ") },
        asked: p.asked,
    }
}

// ================= every page: the frame around it =================

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    file: std::path::PathBuf,
    title: String,
    project: String,
    age: String,
    state: SessionState,
    state_text: &'static str,
    live: bool,
    note: String,
    context: f64,
    context_text: String,
    tokens: String,
    tip: String,
    /// The prompt to answer first.
    pending: Option<String>,
}

fn item(s: &Session, pending: &[Pending], snap: &Snapshot, red: Redactor) -> Item {
    let state = state_of(s, pending);
    // one per session: the oldest is answered first
    let first = pending.iter().find(|p| *p.session_id == *s.id);
    let title = red.title(s.title(), &s.id);
    let fraction = s.context_fraction();
    let folder = s.cwd.as_deref().filter(|_| !red.enabled).map_or(String::new(), |c| format!("\n{c}"));
    Item {
        file: s.file.clone(),
        project: project(s.cwd.as_deref(), red),
        age: text::short_age(s.last),
        state,
        state_text: state.text(),
        live: s.is_live(),
        note: note(s, state, first, snap, red),
        context: fraction.clamp(0.0, 1.0),
        context_text: text::percent(fraction * 100.0),
        tokens: text::tokens(s.total_tokens()),
        tip: format!("{title}{folder}\n{} · {}", state.text(), s.pretty_model()),
        pending: first.map(|p| p.id.clone()),
        title,
    }
}

fn note(s: &Session, state: SessionState, first: Option<&Pending>, snap: &Snapshot, red: Redactor) -> String {
    let with = |name: &str, detail: &str| if detail.is_empty() { name.to_string() } else { format!("{name} · {}", red.name(detail)) };
    match state {
        SessionState::Needs => match first {
            Some(p) => {
                let p = pending(p, snap, red);
                let ask = text::cap(&p.ask);
                if p.detail.is_empty() {
                    ask
                } else {
                    format!("{ask}: {}", p.detail)
                }
            }
            None => red.text(s.hook.as_ref().and_then(|h| h.message.as_deref()).unwrap_or("Waiting for permission in the terminal")),
        },
        SessionState::Working => match (s.running(), s.events.back()) {
            (Some((tool, detail)), _) => with(tool, detail.unwrap_or("")),
            (_, Some(e)) if e.kind == EventKind::Tool => with(&e.name, &e.detail),
            (_, Some(e)) if e.kind == EventKind::Prompt => "Thinking about your message".into(),
            _ => "Writing a reply".into(),
        },
        SessionState::Idle => "Finished. Waiting for your next message".into(),
        _ => format!("Last active {}", text::ago(s.last)) + &s.last_tool().map_or(String::new(), |t| format!(" · last used {}", t.name)),
    }
}

/// The sidebar, title bar, status bar, prompts and the mini window's list.
pub fn frame(app: &App) -> Value {
    let (snap, cfg) = (app.snapshot(), app.config());
    let red = Redactor { enabled: cfg.redact };
    let waiting = app.pending();
    let mut sessions: Vec<Item> = snap.top.iter().take(SESSIONS_SHOWN).map(|s| item(s, &waiting, &snap, red)).collect();
    sessions.sort_by_key(|s| s.state.rank());

    let counts = Counts::of(&snap, &waiting);
    let in_terminal = sessions.iter().filter(|s| s.state == SessionState::Needs && s.pending.is_none()).count();
    let root = settings::read().unwrap_or_default();
    let on = integration::installed(&root);
    let limits = snap.latest_limits();
    let pct = |v: Option<f64>| v.map_or("–".into(), text::percent);
    let word = |on: bool| if on { "on" } else { "off" };
    let parts = [(counts.needs, "need you"), (counts.working, "working"), (counts.turn, "waiting for your reply")];
    json!({
        "sessions": sessions,
        "pending": waiting.iter().map(|p| pending(p, &snap, red)).collect::<Vec<_>>(),
        "needs": counts.needs,
        "sub": parts.iter().filter(|(n, _)| *n > 0).map(|(n, t)| format!("{n} {t}")).collect::<Vec<_>>().join(" · "),
        "bellNote": match in_terminal {
            0 => String::new(),
            n if on.permission => format!("{n} more waiting in the terminal (asked before Overseer started, or Overseer stopped waiting)."),
            n => format!("{n} waiting in the terminal. To answer here, turn on Settings → Live data → Answer permission prompts here."),
        },
        "hooksOn": on.hooks,
        "liveText": format!("Live events {} · status line {}", word(on.hooks), word(on.status_line)),
        "answeringText": if on.permission { "Answering prompts here" } else { "Prompts answered in the terminal" },
        "defaultsText": format!("New sessions: {}", defaults_summary(&root)),
        "planText": match limits {
            None => "Plan limits: turn on the status line".into(),
            Some(l) => format!("Plan: 5 h {} · week {}", pct(l.five_hour_used_percent), pct(l.weekly_used_percent)),
        },
        "loading": snap.loading.map(|(n, all)| format!("Reading sessions for the first time: {n} of {all}")),
        "redact": cfg.redact,
        "hideDone": cfg.hide_done,
        "theme": cfg.theme,
        "extensions": cfg.load_extensions && !crate::extensions::list().is_empty(),
        "updates": crate::state::lock(&app.updates).view(&cfg),
    })
}

pub fn defaults_summary(root: &Object) -> String {
    let get = |path: &[&str]| settings::get_in(root, path).and_then(Value::as_str);
    let model = get(&["model"]);
    let name = model.map_or("plan default model".into(), |m| text::pretty_model(Some(m)));
    let effort = model.and_then(|m| get(&["modelSettings", m, "effortLevel"])).or(get(&["effortLevel"]));
    let mode = match get(&["permissions", "defaultMode"]) {
        Some("acceptEdits") => "accept edits",
        Some("plan") => "plan mode",
        Some("auto") => "auto mode",
        Some("dontAsk") => "don't ask",
        Some("bypassPermissions") => "bypass (every check skipped)",
        _ => "ask first",
    };
    format!("{name}{}, {mode}", effort.map_or(String::new(), |e| format!(", {e} effort")))
}

// ================= overview =================

#[derive(Serialize)]
struct Bar {
    label: String,
    value: String,
    fraction: f64,
    tip: String,
    icon: Option<&'static str>,
}

/// The largest first; names are made with `label`.
fn bars<K: Borrow<str>>(data: impl IntoIterator<Item = (K, u64)>, max: usize, label: fn(&str) -> String, icons: bool) -> Vec<Bar> {
    let mut list: Vec<_> = data.into_iter().filter(|(_, n)| *n > 0).collect();
    list.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    let top = list.first().map_or(1, |(_, n)| *n) as f64;
    let bar = |(key, n): (K, u64)| {
        let (key, n) = (key.borrow(), n as i64);
        let label = label(key);
        Bar {
            value: text::tokens(n),
            fraction: (n as f64 / top).max(0.02),
            tip: format!("{label}: {}", text::thousands(n)),
            icon: icons.then(|| tools::icon(Some(key))),
            label,
        }
    };
    list.into_iter().take(max).map(bar).collect()
}

fn same(s: &str) -> String {
    s.to_string()
}

/// The plan usage dial and what used it. Also shown in the mini window.
pub fn usage(app: &App) -> Value {
    let (snap, cfg) = (app.snapshot(), app.config());
    let red = Redactor { enabled: cfg.redact };
    let now = time::now();
    let week = cfg.usage_window == "week";
    let from = now - if week { 7 * time::DAY } else { 5 * time::HOUR };

    let mut by_session: HashMap<&str, i64> = HashMap::new();
    for (owner, u) in snap.all_usage().filter(|(_, u)| u.time > from) {
        *by_session.entry(owner).or_default() += u.billable();
    }
    let used: i64 = by_session.values().sum();
    let limits = snap.latest_limits();
    let exact = limits.and_then(|l| {
        let (pct, resets) =
            if week { (l.weekly_used_percent, l.weekly_resets_at) } else { (l.five_hour_used_percent, l.five_hour_resets_at) };
        pct.map(|p| (p, resets, l.updated))
    });
    let dial = match exact {
        Some((p, resets, updated)) => json!({
            "fraction": p / 100.0,
            "percent": text::percent(p),
            "label": if week { "of this week" } else { "of your 5 hours" },
            "reset": resets.map_or(String::new(), |r| {
                let f = if time::same_day(r, now) { "resets today at %H:%M" } else { "resets %A at %H:%M" };
                time::format(r, f)
            }),
            "note": format!("Exact, from Claude Code's status line {}.", text::ago(updated)),
            "tone": if p >= 90.0 { "red" } else if p >= 70.0 { "accent" } else if week { "green" } else { "fg" },
        }),
        None => {
            let budget = if week { cfg.weekly_token_budget } else { cfg.five_hour_token_budget };
            let share = if budget > 0 { used as f64 / budget as f64 } else { 0.0 };
            json!({
                "fraction": share.min(1.0),
                "percent": text::tokens(used),
                "label": if week { "tokens this week" } else { "tokens in 5 hours" },
                "reset": if budget > 0 { format!("{} of your own budget", text::percent(share * 100.0)) } else { String::new() },
                "note": no_limits_note(&snap),
                "tone": if week { "green" } else { "fg" },
            })
        }
    };

    let mut groups: Vec<(&str, i64)> = by_session.into_iter().filter(|(_, n)| *n > 0).collect();
    if cfg.hide_done {
        groups.retain(|(id, _)| snap.by_id(id).is_some_and(|s| !s.state().is_done()));
    }
    groups.sort_by_key(|(id, n)| (-n, *id));
    let total = groups.iter().map(|(_, n)| n).sum::<i64>().max(1) as f64;
    let used_by: Vec<Value> = groups
        .iter()
        .take(6)
        .map(|(id, n)| {
            let f = *n as f64 / total;
            let name = snap.by_id(id).map_or("Other sessions".into(), |s| red.title(s.title(), id));
            json!({ "name": name, "share": text::percent(f * 100.0), "fraction": f })
        })
        .collect();
    json!({
        "window": if week { "week" } else { "5h" },
        "dial": dial,
        "usedByTitle": if used_by.is_empty() { "No Claude use in this window yet." } else { "Used by (share of tokens in this window)" },
        "usedBy": used_by,
    })
}

/// Why the dial shows token counts instead of exact plan limits, and what to do about it.
fn no_limits_note(snap: &Snapshot) -> &'static str {
    if !integration::installed_now().status_line {
        "Your exact plan limits show here once the status line is on (Settings → Live data)."
    } else if snap.sessions.iter().all(|s| s.status.is_none()) {
        "The status line is on, but no terminal session has used it yet. Run claude in a terminal and send a message: \
         the Claude desktop app and IDE extensions don't run status lines."
    } else {
        "The status line is running, but Claude Code hasn't reported plan limits yet. They arrive with Claude's first reply \
         in a terminal session, on Claude subscription plans."
    }
}

pub fn overview(app: &App) -> Value {
    let (snap, prices) = (app.snapshot(), app.prices());
    let now = time::now();
    let (today, week) = (time::day_start(now), now - 7 * time::DAY);
    let start = time::hour_start(now) - 23 * time::HOUR;

    let mut hours = [(0i64, 0u32); 24];
    let mut models: BTreeMap<&str, u64> = BTreeMap::new();
    let (mut tokens_today, mut calls_today) = (0, 0);
    for (_, u) in snap.all_usage() {
        if u.time >= start {
            if let Some(h) = hours.get_mut(((u.time - start) / time::HOUR) as usize) {
                h.0 += u.billable();
                h.1 += 1;
            }
        }
        if u.time >= today {
            tokens_today += u.billable();
            calls_today += 1;
        }
        if u.time > week {
            *models.entry(u.model.as_deref().unwrap_or("")).or_default() += 1;
        }
    }
    let cost = prices.total(snap.all_usage().filter(|(_, u)| u.time >= today).map(|(_, u)| u));
    let most = hours.iter().map(|h| h.0).max().unwrap_or(0).max(1) as f64;
    let columns: Vec<Value> = hours
        .iter()
        .enumerate()
        .map(|(i, (tokens, calls))| {
            let at = |i: usize| time::format(start + i as Ms * time::HOUR, "%H:00");
            json!({
                "fraction": *tokens as f64 / most,
                "tip": format!("{} – {}\n{} new tokens · {calls} model calls", at(i), at(i + 1), text::tokens(*tokens)),
                "label": if i == 23 { "now".into() } else if i % 6 == 5 { at(i) } else { String::new() },
            })
        })
        .collect();

    // several ids can share a name ("claude-opus-5-5" and "claude-opus-5-5[1m]")
    let mut by_name: BTreeMap<String, u64> = BTreeMap::new();
    for (id, n) in models {
        *by_name.entry(text::pretty_model(Some(id))).or_default() += n;
    }
    let (mut tools_used, mut skills): (BTreeMap<&str, u64>, BTreeMap<&str, u64>) = Default::default();
    for s in snap.sessions.iter().filter(|s| s.last > week) {
        s.tools.iter().for_each(|(k, n)| *tools_used.entry(k).or_default() += u64::from(*n));
        s.skills.iter().for_each(|(k, n)| *skills.entry(k).or_default() += u64::from(*n));
    }
    let cost = if cost > 0.0 { format!(" · about ${cost:.2} at API prices") } else { String::new() };
    json!({
        "usage": usage(app),
        "hours": columns,
        "today": format!(
            "Today: {} new tokens (input and output, not counting cached context re-read on each turn) · {calls_today} model calls{cost}",
            text::tokens(tokens_today)
        ),
        "models": bars(by_name, 6, same, false),
        "tools": bars(tools_used, 8, tools::label, false),
        "skills": bars(skills, 8, same, false),
    })
}

// ================= one session =================

pub fn session(app: &App, file: &Path) -> Option<Value> {
    let (snap, prices, red) = (app.snapshot(), app.prices(), app.redactor());
    let s = snap.by_file(file)?;
    let waiting = app.pending();
    let state = state_of(s, &waiting);
    let stopping = app.is_stopping(s);
    let (head, detail) = if stopping {
        ("Stopping after the current step…".into(), "The conversation stays on disk and can be resumed.".into())
    } else {
        hero(s, state, red)
    };
    let fraction = s.context_fraction();
    let subagents = snap.subagents_of(&s.id);
    let all_usage = s.usages.iter().chain(subagents.iter().flat_map(|a| a.usages.iter()));
    let cost = prices.total(all_usage);
    let counted = |m: &indexmap::IndexMap<String, u32>| m.iter().map(|(k, n)| (k.clone(), u64::from(*n))).collect::<Vec<_>>();
    let mut skills: Vec<_> = s.skills.iter().collect();
    skills.sort_by_key(|(_, n)| std::cmp::Reverse(**n));
    let mut files: Vec<_> = s.files_changed.iter().collect();
    files.sort_by_key(|(_, n)| std::cmp::Reverse(**n));
    let from_hooks = s.hook.as_ref().is_some_and(|h| h.updated > time::now() - 30 * time::MIN);
    Some(json!({
        "file": s.file,
        "title": red.title(s.title(), &s.id),
        "project": project(s.cwd.as_deref(), red),
        "cwd": red.text(s.cwd.as_deref().unwrap_or("")),
        "state": state,
        "stateText": if stopping { "Stopping" } else { state.text() },
        "head": head,
        "detail": detail,
        "source": if from_hooks { "live from hooks" } else { "from the transcript" },
        "model": s.pretty_model(),
        "modelId": s.status.as_ref().and_then(|s| s.model_id.as_deref()).or(s.model.as_deref()),
        "live": s.is_live(),
        "pid": s.live.as_ref().map(|l| l.pid),
        "stopping": stopping,
        "canStop": !stopping && s.live.as_ref().is_some_and(|l| l.pid > 0),
        "context": fraction,
        "contextText": format!("Context {}", text::percent(fraction * 100.0)),
        "contextLeft": format!("{} left", text::tokens((s.context_window() - s.last_context).max(0))),
        "contextTone": if fraction > 0.85 { "red" } else if fraction > 0.6 { "yellow" } else { "accent" },
        "contextSource": if s.exact_context_window().is_some() { "exact, from the status line" } else { "estimated from the transcript" },
        "tokens": text::tokens(s.total_tokens()),
        "cost": if cost > 0.0 { format!("≈ ${cost:.2} API-equivalent") } else { String::new() },
        "toolCalls": s.tool_calls,
        "errors": s.errors,
        "started": if s.first == 0 { "—".into() } else { time::format(s.first, "%b %-d, %H:%M") },
        "elapsed": text::duration(s.last - s.first),
        "tools": bars(counted(&s.tools), 12, tools::label, true),
        "mcp": bars(counted(&s.mcp), 8, same, false),
        "skills": skills.iter().map(|(k, n)| format!("{k}  ×{n}")).collect::<Vec<_>>(),
        "skillsAvailable": format!("Skills available · {}", s.skill_list.len()),
        "subagents": subagents.iter().map(|a| json!({
            "file": a.file,
            "title": red.text(a.agent_description.as_deref().unwrap_or(&a.id)),
            "meta": format!("{} tool calls · {} tokens · {}", a.tool_calls, text::tokens(a.total_tokens()), text::ago(a.last)),
        })).collect::<Vec<_>>(),
        "filesChanged": files.len(),
        "files": files.iter().take(40).enumerate().map(|(i, (path, n))| json!({
            "index": i, "name": red.name(paths::folder_name(path)), "path": red.text(path), "count": format!("×{n}"),
        })).collect::<Vec<_>>(),
        "log": log(s, red),
    }))
}

/// The path behind a row of "Files changed". The page only knows its number, because the path may be hidden.
pub fn changed_file(s: &Session, index: usize) -> Option<&String> {
    let mut files: Vec<_> = s.files_changed.iter().collect();
    files.sort_by_key(|(_, n)| std::cmp::Reverse(**n));
    files.get(index).map(|(p, _)| *p)
}

fn hero(s: &Session, state: SessionState, red: Redactor) -> (String, String) {
    const WAITING: &str = "Waiting for the tool to finish…";
    let or = |d: &str, other: &str| if d.is_empty() { other.to_string() } else { red.text(d) };
    let last_tool = s.last_tool();
    match state {
        SessionState::Needs => {
            let message = s.hook.as_ref().and_then(|h| h.message.as_deref()).unwrap_or("Claude wants to use a tool.");
            let how = "To answer from Overseer, turn on Settings → Live data → Answer permission prompts here.";
            ("Waiting for your permission in the terminal".into(), format!("{} {how}", red.text(message)))
        }
        SessionState::Working => match (s.running(), s.events.back()) {
            (Some((tool, detail)), _) => (format!("Running {tool}"), or(detail.unwrap_or(""), WAITING)),
            (_, Some(e)) => match e.kind {
                EventKind::Tool => (format!("Running {}", e.name), or(&e.detail, WAITING)),
                EventKind::Prompt => ("Thinking".into(), "Reading your message and planning the next step…".into()),
                EventKind::Error => ("Recovering".into(), format!("A tool returned an error: {}", red.text(&e.detail))),
                EventKind::Reply => ("Writing".into(), red.text(&e.detail)),
            },
            _ => ("Writing".into(), "Composing a reply…".into()),
        },
        SessionState::Idle => {
            let detail = last_tool.map_or("Session is open and idle".into(), |t| format!("Last used {} {}", t.name, text::ago(t.time)));
            ("Waiting for you".into(), detail)
        }
        _ => {
            let head = if state == SessionState::Active { "Recently active" } else { "Session ended" };
            let tool = last_tool.map_or(String::new(), |t| format!(" · last tool {}", t.name));
            (head.into(), format!("Last activity {}{tool}", text::ago(s.last)))
        }
    }
}

/// The last 60 events, newest first, with a heading where the day changes.
fn log(s: &Session, red: Redactor) -> Vec<Value> {
    let mut day = None;
    let row = |e: &Arc<overseer_core::models::ActivityEvent>| {
        let (kind, icon) = match e.kind {
            EventKind::Tool => ("tool", tools::icon(e.tool.as_deref())),
            EventKind::Prompt => ("you", "Person"),
            EventKind::Error => ("error", "Error"),
            EventKind::Reply => ("claude", "Chat"),
        };
        let detail = if e.kind == EventKind::Prompt { red.prompt(&e.detail) } else { red.text(&e.detail) };
        let this_day = time::day_key(e.time);
        let heading = day.replace(this_day).is_some_and(|d| d != this_day);
        json!({
            "day": heading.then(|| time::format(e.time, "%A, %b %-d")),
            "time": time::format(e.time, "%H:%M:%S"),
            "kind": kind,
            "icon": icon,
            "name": e.name,
            "mono": e.kind == EventKind::Tool && (detail.contains(":\\") || detail.starts_with('/')),
            "detail": detail,
        })
    };
    s.events.iter().rev().take(60).map(row).collect()
}

pub fn conversation(app: &App, file: &Path) -> Vec<Value> {
    let red = app.redactor();
    // only files Overseer knows, so the page can't ask for any other
    if app.snapshot().by_file(file).is_none() {
        return vec![];
    }
    let item = |c: conversation::Item| {
        let t = if c.role == Role::You { red.prompt(&c.text) } else { red.text(&c.text) };
        let t = match t.char_indices().nth(4000) {
            Some((cut, _)) => t[..cut].to_string() + "…",
            None => t,
        };
        json!({ "who": c.tool.map_or(json!(c.role), Value::from), "role": c.role, "time": time::format(c.time, "%H:%M:%S"), "text": t })
    };
    conversation::read(file, 400).into_iter().map(item).collect()
}

// ================= reports and search =================

pub struct Report {
    pub rows: Vec<reports::Row>,
    from: Ms,
    by: reports::Group,
}

pub fn report(app: &App, days: i64, group: &str) -> Report {
    let snap = app.snapshot();
    let now = time::now();
    let from = if days == 0 { 0 } else { time::days_before(now, days - 1) };
    let by = reports::Group::parse(group);
    Report { rows: reports::build(snap.all_usage(), from, now + time::MIN, by, &app.prices(), &snap.titles()), from, by }
}

pub fn reports(app: &App, days: i64, group: &str) -> Value {
    let red = app.redactor();
    let Report { rows, from, by } = report(app, days, group);
    let oldest = app.snapshot().all_usage().map(|(_, u)| u.time).min();
    let most = rows.iter().map(|r| r.billable()).max().unwrap_or(1).max(1) as f64;
    let sum = |f: fn(&reports::Row) -> i64| rows.iter().map(f).sum::<i64>();
    let note = oldest.map_or(String::new(), |t| {
        let start = time::format(t, "%-d %b %Y");
        if from > t {
            format!("Your usage history starts on {start}. Overseer keeps it even after Claude Code deletes old conversations.")
        } else {
            format!(
                "Your usage history starts on {start}, so this range shows everything there is. Overseer keeps it from now on, \
                 even after Claude Code deletes conversations (after 30 days by default)."
            )
        }
    });
    json!({
        "note": note,
        "header": text::cap(by.key()),
        "tokens": text::tokens(sum(|r| r.billable())),
        "calls": text::thousands(sum(|r| r.calls)),
        "cost": format!("${:.2}", rows.iter().map(|r| r.cost).sum::<f64>()),
        "rows": rows.iter().map(|r| json!({
            "key": match by {
                reports::Group::Project => red.text(&r.key),
                reports::Group::Session => red.title(&r.key, &r.key),
                _ => r.key.clone(),
            },
            "calls": text::thousands(r.calls),
            "tokens": text::tokens(r.billable()),
            "output": text::tokens(r.output),
            "cacheReads": text::tokens(r.cache_read),
            "cost": format!("${:.2}", r.cost),
            "fraction": r.billable() as f64 / most,
        })).collect::<Vec<_>>(),
    })
}

pub fn search_results(app: &App, hits: &[conversation::Hit], max: usize) -> Value {
    let (snap, red) = (app.snapshot(), app.redactor());
    let row = |h: &conversation::Hit| {
        // a subagent's match opens the session that started it
        let s = h.session.parent.as_ref().and_then(|p| snap.by_id(p)).unwrap_or(&h.session);
        json!({
            "file": s.file,
            "title": red.title(s.title(), &s.id),
            "when": time::format(h.time, "%b %-d, %H:%M"),
            "role": h.role,
            "snippet": if h.role == Role::You { red.prompt(&h.snippet) } else { red.text(&h.snippet) },
        })
    };
    json!({
        "status": match hits.len() {
            0 => "No matches.".into(),
            1 => "1 match.".into(),
            n if n >= max => format!("Showing the first {max} matches."),
            n => format!("{n} matches."),
        },
        "results": hits.iter().map(row).collect::<Vec<_>>(),
    })
}

// ================= settings =================

fn folders(snap: &Snapshot) -> Vec<Arc<str>> {
    let list = snap.recent_folders(8);
    if list.is_empty() {
        vec![paths::home().to_string_lossy().into()]
    } else {
        list
    }
}

/// "Your defaults" and the presets, for starting a session.
pub fn start_options(app: &App) -> Value {
    let root = settings::read().unwrap_or_default();
    let row = |p: &Preset| json!({ "name": p.name, "description": p.description, "flags": format!("claude {}", p.args().join(" ")) });
    json!({
        "folders": folders(&app.snapshot()),
        "defaults": defaults_summary(&root),
        "presets": config::load_presets().iter().map(row).collect::<Vec<_>>(),
    })
}

pub fn settings_page(app: &App) -> Value {
    let (snap, cfg, red) = (app.snapshot(), app.config(), app.redactor());
    let root = settings::read().unwrap_or_default();
    let get = |path: &[&str]| settings::get_in(&root, path).and_then(Value::as_str);
    let on = integration::installed(&root);
    let flag = |k: &str| root.get(k).and_then(Value::as_bool).unwrap_or(true);

    let mut ids: BTreeSet<String> =
        root.get("modelSettings").and_then(Value::as_object).into_iter().flatten().map(|(k, _)| k.clone()).collect();
    ids.extend(snap.sessions.iter().filter_map(|s| s.model.as_deref()).filter(|m| m.starts_with("claude-")).map(|m| m.replace("[1m]", "")));
    let mut efforts: Vec<Value> = ids
        .iter()
        .map(|id| json!({ "id": id, "label": format!("{} · {id}", text::pretty_model(Some(id))), "value": get(&["modelSettings", id, "effortLevel"]) }))
        .collect();
    efforts.push(json!({ "id": null, "label": "Every other model", "value": get(&["effortLevel"]) }));

    let md = |list: &[overseer_core::models::MarkdownItem]| {
        list.iter().map(|m| json!({ "name": m.name, "description": m.description, "file": m.file })).collect::<Vec<_>>()
    };
    let rules = [
        ("allow", "Always allow", "Claude runs these without asking, e.g. Bash(npm test:*) or Read(./src/**)"),
        ("ask", "Always ask", "Claude asks first, even in modes that would otherwise allow it"),
        ("deny", "Never allow", "Claude can't use these at all, e.g. Read(./.env) or WebFetch"),
    ];
    let mode = get(&["permissions", "defaultMode"]);
    json!({
        "model": get(&["model"]),
        "efforts": efforts,
        "outputStyle": get(&["outputStyle"]),
        "thinking": flag("alwaysThinkingEnabled"),
        "spinnerTips": flag("spinnerTipsEnabled"),
        "mode": mode.filter(|m| !matches!(*m, "default" | "manual")),
        "overrides": project_overrides(&snap, red),
        "hooks": on.hooks,
        "permission": on.permission,
        "statusLine": on.status_line,
        "otherStatusLine": on.status_line_command.filter(|_| !on.status_line),
        "skills": snap.skills.iter().map(|s| json!({
            "name": s.name, "description": s.description, "source": if s.personal { "yours" } else { "synced" },
            "state": settings::skill_state(&root, &s.name),
        })).collect::<Vec<_>>(),
        "start": start_options(app),
        "config": config_view(&cfg),
        "rules": rules.iter().map(|(kind, title, hint)| json!({
            "kind": kind, "title": title, "hint": hint, "rules": settings::rules(&root, kind),
        })).collect::<Vec<_>>(),
        "hookRows": settings::hook_rows(&root).iter().map(|h| json!({
            "event": h.event, "matcher": h.matcher.as_deref().filter(|m| !m.is_empty()).unwrap_or("all"), "command": h.command,
            "ours": h.command.to_lowercase().contains("overseer"),
        })).collect::<Vec<_>>(),
        "agents": md(&snap.agents),
        "commands": md(&snap.commands),
        "memoryFiles": memory_files(&snap, red),
        "trash": paths::trash_dir(),
        "how": how_updates_work(),
        "canInstall": updates::can_install_itself(&updates::app_dir()),
    })
}

fn config_view(cfg: &Config) -> Value {
    serde_json::to_value(cfg).unwrap_or_default()
}

fn how_updates_work() -> &'static str {
    if updates::can_install_itself(&updates::app_dir()) {
        "Updates download from GitHub, are checked against their published SHA-256, and install over this copy. Overseer restarts by itself."
    } else if cfg!(windows) {
        "This copy wasn't installed with the Overseer installer, so updates open the download page instead."
    } else {
        "On this system updates open the download page; download the file for your computer and replace this copy."
    }
}

fn memory_files(snap: &Snapshot, red: Redactor) -> Vec<Value> {
    let yours = json!({ "label": "Your instructions for every project (~/.claude/CLAUDE.md)", "file": paths::user_memory_file() });
    let projects = snap.recent_folders(6).into_iter().map(
        |c| json!({ "label": format!("Project: {}/CLAUDE.md", red.text(&paths::short(&c, 64))), "file": Path::new(&*c).join("CLAUDE.md") }),
    );
    std::iter::once(yours).chain(projects).collect()
}

/// The text of a CLAUDE.md offered by [`memory_files`]; any other path is refused.
pub fn memory_file(app: &App, file: &Path) -> Option<String> {
    is_memory_file(app, file).then(|| claude_files::read_text(file))
}

pub fn is_memory_file(app: &App, file: &Path) -> bool {
    file == paths::user_memory_file() || app.snapshot().recent_folders(6).iter().any(|c| Path::new(&**c).join("CLAUDE.md") == file)
}

/// Projects (from your sessions) whose own settings override the model, effort or permission mode.
fn project_overrides(snap: &Snapshot, red: Redactor) -> String {
    let mut seen = HashSet::new();
    let mut hits = vec![];
    for dir in snap.top.iter().filter_map(|s| s.cwd.as_deref()).filter(|d| seen.insert(*d)).take(40) {
        let mut keys = vec![];
        for name in ["settings.json", "settings.local.json"] {
            let Ok(text) = std::fs::read_to_string(Path::new(dir).join(".claude").join(name)) else { continue };
            let Some(o) = settings::parse(&text) else { continue };
            let has = |path: &[&str]| settings::get_in(&o, path).is_some_and(|v| !v.is_null());
            let found = [
                (has(&["model"]), "model"),
                (has(&["permissions", "defaultMode"]), "permission mode"),
                (has(&["effortLevel"]) || has(&["modelSettings"]), "effort"),
            ];
            keys.extend(found.into_iter().filter(|(yes, _)| *yes).map(|(_, k)| k));
        }
        let mut once = HashSet::new();
        keys.retain(|k| once.insert(*k));
        if !keys.is_empty() {
            hits.push(format!("{} ({})", project(Some(dir), red), keys.join(", ")));
        }
    }
    match hits.len() {
        0 => String::new(),
        1 => format!("1 project overrides something: {}.", hits[0]),
        n => format!("{n} projects override something: {}.", hits.join(", ")),
    }
}
