//! What the app knows while it runs, and what it does by itself: notifications, the tray and telling the windows to refresh.

use crate::{desktop, updater::Updates};
use overseer_core::alerts::AlertEngine;
use overseer_core::config::{Config, PriceTable};
use overseer_core::models::{Session, SessionState};
use overseer_core::permissions::{self, Pending};
use overseer_core::redact::Redactor;
use overseer_core::store::{self, Snapshot};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

#[derive(Default)]
pub struct App {
    snapshot: Mutex<Arc<Snapshot>>,
    config: Mutex<Config>,
    prices: Mutex<Arc<PriceTable>>,
    store: OnceLock<store::Handle>,
    watch: Mutex<Watch>,
    /// Prompts answered here whose hook has not picked the answer up yet.
    answered: Mutex<HashSet<String>>,
    /// Transcripts of sessions that were asked to stop.
    stopping: Mutex<HashSet<PathBuf>>,
    /// What "Always allow" added for a prompt (settings file and rules), so it can be taken back.
    pub always: Mutex<HashMap<String, (PathBuf, Vec<String>)>>,
    /// What the main window should open once it is up.
    pub go: Mutex<Option<serde_json::Value>>,
    pub updates: Mutex<Updates>,
    /// Cancels the search that is running when a new one starts.
    pub search: Mutex<Arc<AtomicBool>>,
    pub focused: AtomicBool,
    pub quitting: AtomicBool,
}

/// What was true last time, to notice changes worth telling.
#[derive(Default)]
struct Watch {
    alerts: AlertEngine,
    states: HashMap<Arc<str>, SessionState>,
    notified: HashSet<String>,
    tray: Option<(&'static str, String)>,
}

/// A message inside the window. `link` adds a button; app.js knows what each one opens.
#[derive(Debug, Clone, Serialize)]
pub struct Toast {
    ok: bool,
    message: String,
    link: Option<&'static str>,
}

/// A mutex that keeps working after a panic elsewhere: the data here is replaced whole, never half-changed.
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|broken| broken.into_inner())
}

impl App {
    pub fn new() -> Self {
        Self { config: Mutex::new(Config::load()), prices: Mutex::new(Arc::new(PriceTable::load())), ..Default::default() }
    }

    pub fn snapshot(&self) -> Arc<Snapshot> {
        lock(&self.snapshot).clone()
    }
    pub fn config(&self) -> Config {
        lock(&self.config).clone()
    }
    pub fn change_config(&self, change: impl FnOnce(&mut Config)) {
        let mut c = lock(&self.config);
        change(&mut c);
        c.save();
    }
    pub fn prices(&self) -> Arc<PriceTable> {
        lock(&self.prices).clone()
    }
    pub fn reload_prices(&self) {
        *lock(&self.prices) = Arc::new(PriceTable::load());
    }
    pub fn redactor(&self) -> Redactor {
        Redactor { enabled: lock(&self.config).redact }
    }
    pub fn store(&self) -> Option<&store::Handle> {
        self.store.get()
    }
    pub fn is_stopping(&self, s: &Session) -> bool {
        lock(&self.stopping).contains(&s.file)
    }
    pub fn set_stopping(&self, file: PathBuf) {
        lock(&self.stopping).insert(file);
    }
    pub fn set_answered(&self, id: &str) {
        lock(&self.answered).insert(id.to_string());
    }

    /// Prompts still waiting for an answer, oldest first.
    pub fn pending(&self) -> Vec<Pending> {
        let answered = lock(&self.answered);
        self.snapshot().pending.iter().filter(|p| !answered.contains(&p.id)).cloned().collect()
    }
}

/// Starts reading sessions, and the heartbeat that tells hooks Overseer is open.
pub fn start(app: &AppHandle) {
    permissions::heartbeat();
    let state = app.state::<App>();
    let handle = app.clone();
    let _ = state.store.set(store::start(move |snap| changed(&handle, snap)));

    let handle = app.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(5));
        if handle.state::<App>().quitting.load(Ordering::Relaxed) {
            return;
        }
        permissions::heartbeat();
    });
    crate::updater::check_if_due(app);
}

/// Saves what must be kept and ends the program.
pub fn quit(app: &AppHandle) {
    let state = app.state::<App>();
    if state.quitting.swap(true, Ordering::Relaxed) {
        return;
    }
    permissions::clear_heartbeat();
    let app = app.clone();
    std::thread::spawn(move || {
        if let Some(s) = app.state::<App>().store() {
            s.stop();
        }
        app.exit(0);
    });
}

/// Tells the windows you can see to fetch what they show again.
pub fn refresh(app: &AppHandle) {
    for (label, w) in app.webview_windows() {
        if w.is_visible().unwrap_or(true) && !w.is_minimized().unwrap_or(false) {
            let _ = app.emit_to(label, "changed", ());
        }
    }
}

pub fn toast(app: &AppHandle, ok: bool, message: impl Into<String>) {
    let _ = app.emit_to("main", "toast", Toast { ok, message: message.into(), link: None });
}
pub fn toast_link(app: &AppHandle, message: String, link: &'static str) {
    let _ = app.emit_to("main", "toast", Toast { ok: true, message, link: Some(link) });
}

/// Called on the store's thread whenever something changed.
fn changed(app: &AppHandle, snap: Snapshot) {
    let state = app.state::<App>();
    let snap = Arc::new(snap);
    lock(&state.answered).retain(|id| snap.pending.iter().any(|p| p.id == *id));
    lock(&state.stopping).retain(|f| snap.top.iter().any(|s| s.file == *f && s.is_live()));
    *lock(&state.snapshot) = snap.clone();
    if snap.loading.is_none() {
        tell(app, &state, &snap);
    }
    refresh(app);
}

/// Notifications, messages and the tray.
fn tell(app: &AppHandle, state: &App, snap: &Snapshot) {
    let (cfg, red) = (state.config(), state.redactor());
    let away = !state.focused.load(Ordering::Relaxed);
    let title = |s: &Session| red.title(s.title(), &s.id);
    let mut watch = lock(&state.watch);

    let pending = state.pending();
    for p in &pending {
        if watch.notified.insert(p.id.clone()) && cfg.notify_on_permission && away {
            let p = crate::views::pending(p, snap, red);
            desktop::notify(app, "Claude needs your OK", &format!("{}: {}. Answer in Overseer or the terminal.", p.title, p.ask));
        }
    }

    for s in snap.top.iter().filter(|s| s.is_live()) {
        let now = s.state();
        let before = watch.states.insert(s.id.clone(), now);
        if before == Some(SessionState::Working) && now == SessionState::Idle && cfg.notify_on_finish {
            let message = format!("\"{}\" is waiting for you.", title(s));
            if away {
                desktop::notify(app, "Claude finished", &message);
            }
            toast(app, true, format!("Claude finished: {message}"));
        }
    }

    for a in watch.alerts.evaluate(snap, &cfg, title) {
        toast(app, !a.urgent, format!("{}: {}", a.title, a.message));
        // a prompt that can be answered here has had its own notification
        if away && !(a.urgent && !pending.is_empty()) {
            desktop::notify(app, &a.title, &a.message);
        }
    }

    let counts = crate::views::Counts::of(snap, &pending);
    let icon = if counts.needs > 0 {
        "attention"
    } else if counts.working > 0 {
        "working"
    } else {
        "idle"
    };
    let tray = (icon, format!("Overseer · {}", counts.text()));
    if watch.tray.as_ref() != Some(&tray) {
        desktop::set_tray(app, tray.0, &tray.1);
        watch.tray = Some(tray);
    }
}
