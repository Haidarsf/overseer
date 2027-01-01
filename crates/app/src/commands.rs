//! What the pages can ask for. Actions answer with an `ActionResult`, whose message the page shows.
//!
//! The pages name things (a session's transcript, a prompt's id), and every name is looked up in what Overseer already knows:
//! a page can't make Overseer open or change a file it didn't find itself.

use crate::state::{self, App};
use crate::{desktop, extensions, updater, views};
use overseer_core::claude_files::{self, Kind};
use overseer_core::config::{self, Config, Preset};
use overseer_core::models::Session;
use overseer_core::permissions::{self, Answer};
use overseer_core::{claude_cli, conversation, integration, paths, reports, settings, system, text, time, updates, ActionResult};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;

type S<'a> = State<'a, App>;

const MAX_HITS: usize = 300;
const GONE: &str = "That session isn't there any more.";

fn exe() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| "overseer".into())
}

fn rescan(state: &App) {
    if let Some(s) = state.store() {
        s.rescan();
    }
}

fn find(state: &App, file: &Path) -> Option<Arc<Session>> {
    state.snapshot().by_file(file).cloned()
}

// ================= pages =================

#[tauri::command(async)]
pub fn frame(state: S) -> Value {
    views::frame(&state)
}
#[tauri::command(async)]
pub fn overview(state: S) -> Value {
    views::overview(&state)
}
#[tauri::command(async)]
pub fn usage(state: S) -> Value {
    views::usage(&state)
}
#[tauri::command(async)]
pub fn session(state: S, file: PathBuf) -> Option<Value> {
    views::session(&state, &file)
}
#[tauri::command(async)]
pub fn read_conversation(state: S, file: PathBuf) -> Vec<Value> {
    views::conversation(&state, &file)
}
#[tauri::command(async)]
pub fn report(state: S, days: i64, group: String) -> Value {
    views::reports(&state, days, &group)
}
#[tauri::command(async)]
pub fn settings_page(state: S) -> Value {
    views::settings_page(&state)
}
#[tauri::command(async)]
pub fn start_options(state: S) -> Value {
    views::start_options(&state)
}

/// None when a newer search took over.
#[tauri::command(async)]
pub fn search(state: S, query: String) -> Option<Value> {
    let cancelled = Arc::new(AtomicBool::new(false));
    std::mem::replace(&mut *state::lock(&state.search), cancelled.clone()).store(true, Ordering::Relaxed);
    let hits = conversation::search(&state.snapshot().sessions, query.trim(), MAX_HITS, &cancelled);
    (!cancelled.load(Ordering::Relaxed)).then(|| views::search_results(&state, &hits, MAX_HITS))
}

// ================= windows =================

/// What the main window should open once it is up.
#[tauri::command]
pub fn take_go(state: S) -> Option<Value> {
    state::lock(&state.go).take()
}
#[tauri::command]
pub fn show_main(app: AppHandle, go: Value) {
    desktop::show_main(&app, go);
}
#[tauri::command]
pub fn toggle_mini(app: AppHandle) {
    desktop::toggle_mini(&app);
}
#[tauri::command]
pub fn fit_mini(app: AppHandle, height: f64) {
    if let Some(w) = app.get_webview_window("mini") {
        let _ = w.set_size(tauri::LogicalSize::new(320.0, height.clamp(60.0, 640.0)));
    }
}
#[tauri::command]
pub fn hide_window(app: AppHandle) {
    desktop::hide_main(&app);
    desktop::notify(&app, "Overseer is still running", "It's in the tray and will tell you when a session needs you.");
}
#[tauri::command]
pub fn quit(app: AppHandle) {
    state::quit(&app);
}
#[tauri::command]
pub fn page_error(message: String) {
    paths::error_log::write(&message, "page");
}

// ================= Overseer's own settings =================

/// Changes one of Overseer's settings by its name in config.json.
#[tauri::command(async)]
pub fn set_config(app: AppHandle, state: S, key: String, value: Value) -> ActionResult {
    let mut changed = false;
    state.change_config(|c| {
        let Ok(Value::Object(mut o)) = serde_json::to_value(&*c) else { return };
        if let Some(v) = o.get_mut(&key) {
            *v = value;
            if let Ok(new) = serde_json::from_value::<Config>(Value::Object(o)) {
                *c = new;
                changed = true;
            }
        }
    });
    if !changed {
        return ActionResult::bad("That setting couldn't be changed.");
    }
    let cfg = state.config();
    match key.as_str() {
        "Theme" => app.set_theme(desktop::theme(&cfg.theme)),
        "CheckForUpdates" if cfg.check_for_updates => updater::check_if_due(&app),
        _ => {}
    }
    state::refresh(&app);
    ActionResult::good(if key == "LoadExtensions" && cfg.load_extensions { "Extensions are on." } else { "" })
}

/// How long the permission hook waits. Claude Code keeps the limit in its settings, so the hook is written again.
#[tauri::command(async)]
pub fn set_wait(state: S, seconds: u64, label: String) -> ActionResult {
    state.change_config(|c| c.permission_wait_seconds = seconds);
    if integration::installed_now().permission {
        let r = integration::install_permission_hook(&exe(), seconds);
        if !r.ok {
            return r;
        }
    }
    ActionResult::good(format!("Permission prompts will wait up to {label} for an answer here."))
}

#[tauri::command]
pub fn test_notification(app: AppHandle) {
    desktop::notify(&app, "Overseer", "Notifications are working.");
}

// ================= Claude Code's settings =================

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Default_ {
    Model,
    Effort,
    OutputStyle,
    Mode,
    Thinking,
    SpinnerTips,
}

/// Sets a default for new sessions; no value means Claude Code's own default. `id` is the model an effort belongs to.
#[tauri::command(async)]
pub fn set_default(app: AppHandle, what: Default_, value: Option<String>, id: Option<String>, label: String) -> ActionResult {
    let v = value.as_deref();
    // these two are on unless the file says false
    let switch = |key: &str| settings::set((v == Some("off")).then(|| json!(false)), &[key]);
    let r = match what {
        Default_::Model => {
            settings::set_str(v, &["model"]).say(format!("New sessions will start on {label}. Running sessions keep their model."))
        }
        Default_::Effort => {
            let effort = label.to_lowercase();
            match id.as_deref() {
                Some(id) => settings::set_str(v, &["modelSettings", id, "effortLevel"])
                    .say(format!("New {} sessions will use {effort} effort.", text::pretty_model(Some(id)))),
                None => settings::set_str(v, &["effortLevel"]).say(format!("Other models will use {effort} effort in new sessions.")),
            }
        }
        Default_::OutputStyle => settings::set_str(v, &["outputStyle"]),
        Default_::Mode => settings::set_str(v, &["permissions", "defaultMode"])
            .say(format!("New sessions will start in {label} mode. Running sessions are unchanged.")),
        Default_::Thinking => switch("alwaysThinkingEnabled"),
        Default_::SpinnerTips => switch("spinnerTipsEnabled"),
    };
    state::refresh(&app);
    r
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Live {
    Hooks,
    Permission,
    StatusLine,
}

#[tauri::command(async)]
pub fn set_live(app: AppHandle, state: S, what: Live, on: bool, replace: bool) -> ActionResult {
    let r = match (what, on) {
        (Live::Hooks, true) => integration::install_hooks(&exe()),
        (Live::Hooks, false) => integration::uninstall_hooks(),
        (Live::Permission, true) => integration::install_permission_hook(&exe(), state.config().permission_wait_seconds),
        (Live::Permission, false) => integration::uninstall_permission_hook(),
        (Live::StatusLine, true) => integration::install_status_line(&exe(), replace),
        (Live::StatusLine, false) => integration::uninstall_status_line(),
    };
    state::refresh(&app);
    r
}

#[tauri::command(async)]
pub fn restore_backup() -> ActionResult {
    settings::restore_backup()
}

#[tauri::command(async)]
pub fn change_rule(kind: String, rule: String, add: bool) -> ActionResult {
    if !matches!(kind.as_str(), "allow" | "ask" | "deny") {
        return ActionResult::bad("Unknown kind of rule.");
    }
    if add {
        settings::add_rule(&kind, &rule)
    } else {
        settings::remove_rule(&kind, &rule)
    }
}

#[tauri::command(async)]
pub fn remove_hook(event: String, command: String) -> ActionResult {
    settings::remove_hook(&event, &command)
}

// ================= skills, agents, commands and instructions =================

#[tauri::command(async)]
pub fn set_skill(name: String, state: String) -> ActionResult {
    let label = match state.as_str() {
        "name-only" => "name only".into(),
        "user-invocable-only" => format!("only via /{name}"),
        s => s.to_string(),
    };
    settings::set_skill_state(&name, &state).say(format!("{name}: {label} in new sessions."))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum New {
    Skill,
    Agent,
    Command,
}

#[tauri::command(async)]
pub fn create(state: S, what: New, name: String) -> ActionResult {
    let r = match what {
        New::Skill => claude_files::create_skill(&name),
        New::Agent => claude_files::create_markdown(Kind::Agent, &name),
        New::Command => claude_files::create_markdown(Kind::Command, &name),
    };
    rescan(&state);
    r
}

#[tauri::command(async)]
pub fn install_skill(app: AppHandle, state: S) -> Option<ActionResult> {
    let folder = pick_folder(app, "Pick a skill folder (it must contain SKILL.md)".into())?;
    let r = claude_files::install_skill_from(Path::new(&folder));
    rescan(&state);
    Some(r)
}

/// An agent or slash command Overseer listed.
fn markdown(state: &App, file: &Path) -> bool {
    let snap = state.snapshot();
    snap.agents.iter().chain(snap.commands.iter()).any(|m| m.file == file)
}

#[tauri::command(async)]
pub fn trash_item(state: S, file: PathBuf) -> ActionResult {
    if !markdown(&state, &file) {
        return ActionResult::bad("That file isn't there any more.");
    }
    let r = claude_files::trash(&file);
    rescan(&state);
    r
}

#[tauri::command(async)]
pub fn memory_text(state: S, file: PathBuf) -> Option<String> {
    views::memory_file(&state, &file)
}

#[tauri::command(async)]
pub fn save_memory(state: S, file: PathBuf, text: String) -> ActionResult {
    if !views::is_memory_file(&state, &file) {
        return ActionResult::bad("That file can't be edited here.");
    }
    claude_files::save_text(&file, &text)
}

// ================= plugins and MCP servers =================

#[derive(Serialize)]
pub struct PluginView {
    id: String,
    name: String,
    title: String,
    meta: String,
    description: String,
    installed: bool,
    enabled: bool,
    removable: bool,
}

#[tauri::command(async)]
pub fn plugins() -> Vec<PluginView> {
    let view = |p: claude_cli::Plugin| {
        let synced = p.scope.as_deref() == Some("synced");
        let parts = [
            p.scope.as_deref(),
            synced.then_some("managed by your account"),
            p.marketplace.as_deref().filter(|m| p.scope.as_deref() != Some(m)),
        ];
        PluginView {
            title: p.name.clone() + &p.version.as_ref().map_or(String::new(), |v| format!("   v{v}")),
            meta: parts.into_iter().flatten().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · "),
            removable: p.installed && !synced,
            id: p.id,
            name: p.name,
            description: p.description,
            installed: p.installed,
            enabled: p.enabled,
        }
    };
    claude_cli::list_plugins().into_iter().map(view).collect()
}

#[tauri::command(async)]
pub fn plugin(verb: String, id: String) -> ActionResult {
    if !matches!(verb.as_str(), "install" | "uninstall" | "enable" | "disable") {
        return ActionResult::bad("Unknown plugin action.");
    }
    claude_cli::plugin(&verb, &id).say(format!("Plugin {verb} done: {id} (applies to new sessions)"))
}

#[tauri::command(async)]
pub fn mcp_list() -> Vec<Value> {
    let r = claude_cli::mcp_list();
    let line = |l: &str| {
        // server lines look like "name: command-or-url - ✓ Connected"; the name has no spaces
        let name = l.split_once(": ").map(|(n, _)| n).filter(|n| !n.is_empty() && !n.contains(' ') && !l.starts_with("Checking"));
        let tone = if l.contains('✓') {
            "green"
        } else if l.contains('✗') || l.to_lowercase().contains("failed") {
            "red"
        } else if name.is_some() {
            "fg2"
        } else {
            "muted"
        };
        json!({ "text": l, "name": name, "tone": tone })
    };
    r.output.as_deref().unwrap_or(&r.message).lines().map(str::trim_end).filter(|l| !l.is_empty()).map(line).collect()
}

#[tauri::command(async)]
pub fn mcp_remove(name: String) -> ActionResult {
    claude_cli::mcp_remove(&name).say(format!("Removed MCP server {name}"))
}

#[tauri::command(async)]
pub fn mcp_add(name: String, transport: String, scope: String, target: String, args: String) -> ActionResult {
    let extra: Vec<&str> = args.split_whitespace().collect();
    claude_cli::mcp_add(name.trim(), &transport, &scope, target.trim(), &extra).say(format!("Added MCP server {}", name.trim()))
}

// ================= starting sessions =================

fn preset(name: &str) -> Option<Preset> {
    config::load_presets().into_iter().find(|p| p.name == name)
}

/// Starts Claude in a terminal; no preset means your defaults.
#[tauri::command(async)]
pub fn launch(folder: String, preset_name: Option<String>) -> ActionResult {
    if !Path::new(&folder).is_dir() {
        return ActionResult::bad("That folder doesn't exist.");
    }
    let args = match preset_name.map(|n| preset(&n)) {
        None => vec![],
        Some(Some(p)) => p.args(),
        Some(None) => return ActionResult::bad("That preset isn't there any more."),
    };
    claude_cli::launch(Some(&folder), &args)
}

#[tauri::command(async)]
pub fn apply_preset(app: AppHandle, name: String) -> ActionResult {
    let r = preset(&name).map_or_else(|| ActionResult::bad("That preset isn't there any more."), |p| p.apply_as_default());
    state::refresh(&app);
    r
}

#[tauri::command(async)]
pub fn pick_folder(app: AppHandle, title: String) -> Option<String> {
    let mut dialog = app.dialog().file().set_title(title);
    if let Some(w) = app.get_webview_window("main") {
        dialog = dialog.set_parent(&w);
    }
    dialog.blocking_pick_folder()?.into_path().ok()?.into_os_string().into_string().ok()
}

// ================= one session =================

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SessionAction {
    Resume,
    Desktop,
    Folder,
    Transcript,
    Stop,
}

#[tauri::command(async)]
pub fn session_action(app: AppHandle, state: S, file: PathBuf, what: SessionAction) -> ActionResult {
    let Some(s) = find(&state, &file) else { return ActionResult::bad(GONE) };
    let cwd = s.cwd.as_deref();
    match what {
        SessionAction::Resume => claude_cli::launch(cwd, &["--resume".into(), s.id.to_string()]),
        SessionAction::Desktop => claude_cli::open_in_desktop(&s.id, cwd),
        SessionAction::Folder => {
            if let Some(dir) = cwd.map(Path::new).filter(|d| d.is_dir()) {
                system::open(dir);
            }
            ActionResult::good("")
        }
        SessionAction::Transcript => {
            system::reveal(&s.file);
            ActionResult::good("")
        }
        SessionAction::Stop => {
            let Some(pid) = s.live.as_ref().map(|l| l.pid).filter(|p| *p > 0) else {
                return ActionResult::bad("This session isn't running.");
            };
            state.set_stopping(s.file.clone());
            state::refresh(&app);
            let r = system::stop_gracefully(pid, Duration::from_secs(6));
            rescan(&state);
            r
        }
    }
}

/// Continues a copy of the conversation on another model.
#[tauri::command(async)]
pub fn fork(state: S, file: PathBuf, model: String) -> ActionResult {
    let Some(s) = find(&state, &file) else { return ActionResult::bad(GONE) };
    let args = ["--resume", &s.id, "--fork-session", "--model", &model].map(String::from);
    let title = state.redactor().title(s.title(), &s.id);
    claude_cli::launch(s.cwd.as_deref(), &args)
        .say(format!("Opened a copy of \"{title}\" on {} in a terminal. The original is untouched.", text::pretty_model(Some(&model))))
}

/// Shows a file from "Files changed" in its folder.
#[tauri::command(async)]
pub fn show_changed_file(state: S, file: PathBuf, index: usize) {
    if let Some(path) = find(&state, &file).as_deref().and_then(|s| views::changed_file(s, index)) {
        if Path::new(path).is_file() {
            system::reveal(Path::new(path));
        }
    }
}

// ================= permission prompts =================

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum How {
    Once,
    Project,
    Everywhere,
    Deny,
}

#[tauri::command(async)]
pub fn answer(app: AppHandle, state: S, id: String, how: How, note: Option<String>) -> ActionResult {
    let Some(p) = state.pending().into_iter().find(|p| p.id == id) else {
        return ActionResult::bad("This prompt was already answered, or Claude asked in the terminal instead.");
    };
    let note = note.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
    let (answer, message) = match how {
        How::Once => (Answer::AllowOnce, "Allowed once. Claude is going ahead.".to_string()),
        How::Deny if note.is_some() => (Answer::Deny(note), "Denied, and your note was sent to Claude.".into()),
        How::Deny => (Answer::Deny(None), "Denied. Claude was told not to do it.".into()),
        How::Project | How::Everywhere => {
            let (destination, place) = match how {
                How::Everywhere => ("userSettings", "all your projects (~/.claude/settings.json)"),
                _ => ("localSettings", "this project (.claude/settings.local.json)"),
            };
            let rule = if state.redactor().enabled { "The rule".into() } else { p.rules.join(", ") };
            let file = permissions::file_for(destination, p.cwd.as_deref());
            state::lock(&state.always).insert(id.clone(), (file, p.rules.clone()));
            (Answer::AllowAlways(destination.into()), format!("Allowed. {rule} is now always allowed in {place}."))
        }
    };
    let r = permissions::answer(&id, &answer).say(message);
    if r.ok {
        state.set_answered(&id);
    }
    state::refresh(&app);
    r
}

/// Takes back the rules that "Always allow" added.
#[tauri::command(async)]
pub fn undo_always(state: S, id: String) -> ActionResult {
    let Some((file, rules)) = state::lock(&state.always).remove(&id) else { return ActionResult::bad("There's nothing to remove.") };
    let results = rules.iter().map(|r| settings::remove_allow_rule(&file, r));
    results
        .into_iter()
        .find(|r| !r.ok)
        .unwrap_or_else(|| ActionResult::good("Rule removed. The command already ran; next time Claude will ask again."))
}

// ================= reports and history =================

#[tauri::command(async)]
pub fn export_csv(app: AppHandle, state: S, days: i64, group: String) -> Option<ActionResult> {
    let key = reports::Group::parse(&group).key();
    let name = format!("overseer-{key}-{}.csv", time::format(time::now(), "%Y%m%d"));
    let mut dialog = app.dialog().file().set_title("Export report").set_file_name(name).add_filter("CSV", &["csv"]);
    if let Some(w) = app.get_webview_window("main") {
        dialog = dialog.set_parent(&w);
    }
    let file = dialog.blocking_save_file()?.into_path().ok()?;
    let csv = reports::to_csv(&views::report(&state, days, &group).rows, key);
    Some(match std::fs::write(&file, csv) {
        Ok(()) => ActionResult::good(format!("Exported {}", file.file_name().unwrap_or_default().to_string_lossy())),
        Err(e) => ActionResult::bad(format!("Couldn't export: {e}")),
    })
}

#[tauri::command(async)]
pub fn reload_prices(app: AppHandle, state: S) -> ActionResult {
    state.reload_prices();
    state::refresh(&app);
    ActionResult::good("Prices reloaded")
}

#[tauri::command(async)]
pub fn clear_history(state: S) -> ActionResult {
    if let Some(s) = state.store() {
        s.clear_history();
    }
    ActionResult::good("Usage history deleted")
}

// ================= opening things =================

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Place {
    Settings,
    Overseer,
    Skills,
    Presets,
    Prices,
    Extensions,
    ErrorLog,
    GitHub,
    Releases,
}

#[tauri::command(async)]
pub fn open_place(place: Place) {
    let folder = |d: PathBuf| {
        let _ = std::fs::create_dir_all(&d);
        d
    };
    match place {
        Place::Settings => system::open(paths::settings_file()),
        Place::Overseer => system::open(folder(paths::overseer_dir())),
        Place::Skills => system::open(folder(paths::skills_dir())),
        Place::Extensions => system::open(folder(paths::extensions_dir())),
        Place::ErrorLog => system::open(paths::error_log::file()),
        Place::GitHub => system::open(updates::RELEASES_PAGE.trim_end_matches("/releases")),
        Place::Releases => system::open(updates::RELEASES_PAGE),
        Place::Presets => {
            config::save_presets();
            system::open(paths::presets_file());
        }
        Place::Prices => {
            // loading writes the file with the built-in prices if there is none
            config::PriceTable::load();
            system::open(paths::prices_file());
        }
    }
}

/// Opens an agent, a slash command or a CLAUDE.md in its usual editor.
#[tauri::command(async)]
pub fn open_text(state: S, file: PathBuf) {
    if file.is_file() && (markdown(&state, &file) || views::is_memory_file(&state, &file)) {
        system::open(file);
    }
}

// ================= updates and extensions =================

#[tauri::command(async)]
pub fn check_updates(app: AppHandle) {
    updater::check(&app, false);
}
#[tauri::command(async)]
pub fn install_update(app: AppHandle) {
    updater::install(&app);
}
#[tauri::command]
pub fn cancel_update(app: AppHandle) {
    updater::cancel(&app);
}
#[tauri::command(async)]
pub fn list_extensions(state: S) -> Vec<String> {
    if state.config().load_extensions {
        extensions::list()
    } else {
        vec![]
    }
}
