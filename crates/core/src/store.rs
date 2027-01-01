//! Keeps an up-to-date picture of every Claude Code session on this machine.
//!
//! [`Store`] reads transcripts incrementally (only new bytes), saves an index so restarts are instant, and
//! merges live data from Overseer's hooks and status line. It is read-only with respect to Claude Code's files.
//!
//! [`start`] runs it on its own thread: it sleeps until a watched file changes, reads just that file, and hands
//! out a [`Snapshot`]. Snapshots share their data with the store, so taking one is cheap and nobody waits for a lock.

use crate::history::{self, Archived, UsageHistory};
use crate::models::{LiveProcess, LiveState, MarkdownItem, Session, SkillInfo, StatusSnapshot, Usage};
use crate::permissions::{self, Pending};
use crate::settings::Object;
use crate::time::{self, Ms};
use crate::{integration, paths, system, text, tools, transcript};
use notify::{RecursiveMode, Watcher};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const INDEX_VERSION: u32 = 3;
/// How much of an event file to read the first time: only the latest state matters.
const EVENT_TAIL: u64 = 64 * 1024;

// ================= what the app sees =================

/// Everything Overseer knows at one moment.
#[derive(Clone, Default)]
pub struct Snapshot {
    /// Every transcript, subagents included.
    pub sessions: Vec<Arc<Session>>,
    /// Conversations you started: open ones first, then newest first.
    pub top: Vec<Arc<Session>>,
    /// Usage of transcripts that Claude Code has deleted.
    pub gone: Arc<Vec<Archived>>,
    pub pending: Vec<Pending>,
    pub skills: Arc<Vec<SkillInfo>>,
    pub agents: Arc<Vec<MarkdownItem>>,
    pub commands: Arc<Vec<MarkdownItem>>,
    /// (read, all) while transcripts are read for the first time.
    pub loading: Option<(usize, usize)>,
}

impl Snapshot {
    /// The session with this id. Resuming or copying a session can leave two transcripts with one id: the most relevant wins.
    pub fn by_id(&self, id: &str) -> Option<&Arc<Session>> {
        self.top.iter().find(|s| *s.id == *id)
    }

    pub fn by_file(&self, file: &Path) -> Option<&Arc<Session>> {
        self.sessions.iter().find(|s| s.file == file)
    }

    pub fn subagents_of(&self, id: &str) -> Vec<&Arc<Session>> {
        let mut list: Vec<_> = self.sessions.iter().filter(|s| s.parent.as_deref() == Some(id)).collect();
        list.sort_by_key(|s| s.first);
        list
    }

    /// Every usage record with the session it counts for: transcripts on disk, then the history of deleted ones.
    pub fn all_usage(&self) -> impl Iterator<Item = (&Arc<str>, &Usage)> + Clone {
        let here = self.sessions.iter().map(|s| (s.owner(), &s.usages));
        let gone = self.gone.iter().map(|e| (&e.owner, &e.usages));
        here.chain(gone).flat_map(|(owner, list)| list.iter().filter(|u| u.time != 0).map(move |u| (owner, u)))
    }

    /// Titles by session id, including sessions only the usage history remembers.
    pub fn titles(&self) -> HashMap<&str, &str> {
        let mut m = HashMap::new();
        for s in &self.top {
            m.entry(&*s.id).or_insert(s.title());
        }
        for e in self.gone.iter().filter(|e| !e.is_subagent) {
            if let Some(t) = &e.title {
                m.entry(&*e.id).or_insert(t);
            }
        }
        m
    }

    /// Most recent plan-limit reading from any session's status line.
    pub fn latest_limits(&self) -> Option<&StatusSnapshot> {
        let with_limits = |s: &&StatusSnapshot| s.five_hour_used_percent.is_some() || s.weekly_used_percent.is_some();
        self.sessions.iter().filter_map(|s| s.status.as_ref()).filter(with_limits).max_by_key(|s| s.updated)
    }

    /// Existing folders that sessions ran in, latest first.
    pub fn recent_folders(&self, max: usize) -> Vec<Arc<str>> {
        let mut seen = HashSet::new();
        let folders = self.top.iter().filter_map(|s| s.cwd.clone());
        folders.filter(|c| seen.insert(c.clone())).filter(|c| Path::new(&**c).is_dir()).take(max).collect()
    }
}

// ================= the store =================

#[derive(Default)]
pub struct Store {
    sessions: HashMap<PathBuf, Arc<Session>>,
    event_offsets: HashMap<PathBuf, u64>,
    history: Option<UsageHistory>,
    gone: Arc<Vec<Archived>>,
    skills: Arc<Vec<SkillInfo>>,
    agents: Arc<Vec<MarkdownItem>>,
    commands: Arc<Vec<MarkdownItem>>,
    last_static: Ms,
    loading: Option<(usize, usize)>,
}

#[derive(Serialize, Deserialize)]
struct IndexFile<S> {
    version: u32,
    claude_dir: PathBuf,
    sessions: Vec<S>,
}

fn index_path() -> PathBuf {
    paths::cache_dir().join("index.json")
}

fn files_in(dir: &Path, extension: &str) -> Vec<PathBuf> {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    entries.filter(|p| p.extension() == Some(OsStr::new(extension))).collect()
}

fn read_json(file: &Path) -> Option<Object> {
    serde_json::from_slice(&fs::read(file).ok()?).ok()
}

fn str_of(o: &Object, key: &str) -> Option<String> {
    o.get(key).and_then(Value::as_str).map(str::to_string)
}

impl Store {
    /// Loads the usage history and the index saved by the last run.
    pub fn open(history_file: PathBuf) -> Self {
        let mut s = Self { history: Some(UsageHistory::open(history_file)), ..Default::default() };
        s.load_index();
        s.find_gone();
        s
    }

    fn load_index(&mut self) {
        let Ok(bytes) = fs::read(index_path()) else { return };
        let Ok(index) = serde_json::from_slice::<IndexFile<Session>>(&bytes) else { return }; // unreadable: read everything again
        if index.version != INDEX_VERSION || index.claude_dir != paths::claude_dir() {
            return;
        }
        // the index may still hold transcripts deleted since the last run: save their usage first
        if let Some(h) = &mut self.history {
            h.update(&index.sessions);
        }
        for s in index.sessions.into_iter().filter(|s| s.file.exists()) {
            self.sessions.insert(s.file.clone(), Arc::new(s));
        }
    }

    pub fn save_index(&self) {
        let index =
            IndexFile { version: INDEX_VERSION, claude_dir: paths::claude_dir(), sessions: self.sessions.values().map(|s| &**s).collect() };
        if let Ok(json) = serde_json::to_vec(&index) {
            let _ = paths::write_atomic(&index_path(), json, ".tmp");
        }
    }

    pub fn save_history(&mut self) {
        if let Some(h) = &mut self.history {
            h.update(self.sessions.values().map(|s| &**s));
            h.save();
        }
    }

    /// Deletes the usage history. Reports then only cover the transcripts on disk.
    pub fn clear_history(&mut self) {
        if let Some(h) = &mut self.history {
            h.clear();
        }
        self.find_gone();
    }

    fn find_gone(&mut self) {
        if let Some(h) = &self.history {
            self.gone = Arc::new(h.gone(self.sessions.keys().map(PathBuf::as_path)));
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        let sessions: Vec<_> = self.sessions.values().cloned().collect();
        let mut top: Vec<_> = sessions.iter().filter(|s| !s.is_subagent && s.calls + s.prompts > 0).cloned().collect();
        top.sort_by_key(|s| (!s.is_live(), -s.last));
        Snapshot {
            sessions,
            top,
            gone: self.gone.clone(),
            pending: permissions::pending(),
            skills: self.skills.clone(),
            agents: self.agents.clone(),
            commands: self.commands.clone(),
            loading: self.loading,
        }
    }

    // ---------- scanning ----------

    /// Looks at everything. `progress` is called now and then while many transcripts are read.
    /// Returns true if anything changed.
    pub fn scan(&mut self, mut progress: impl FnMut(&Self)) -> bool {
        let mut found = HashSet::new();
        let mut unread = vec![];
        for dir in fs::read_dir(paths::projects_dir()).into_iter().flatten().flatten().map(|e| e.path()) {
            for file in files_in(&dir, "jsonl") {
                let id: Arc<str> = file.file_stem().unwrap_or_default().to_string_lossy().into();
                let subagents = files_in(&dir.join(&*id).join("subagents"), "jsonl");
                for (file, parent) in std::iter::once((file, None)).chain(subagents.into_iter().map(|f| (f, Some(id.clone())))) {
                    let Ok(meta) = fs::metadata(&file) else { continue };
                    let s = self.sessions.entry(file.clone()).or_insert_with(|| Arc::new(Session::new(&file, parent)));
                    if s.offset != meta.len() {
                        unread.push((meta.modified().map_or(0, time::from_system), meta.len(), file.clone()));
                    }
                    found.insert(file);
                }
            }
        }
        let mut changed = false;
        if self.sessions.len() > found.len() {
            self.save_history(); // keep the numbers of transcripts that were deleted
            self.sessions.retain(|f, _| found.contains(f));
            self.find_gone();
            changed = true;
        }
        changed |= self.scan_titles();
        changed |= self.scan_live();

        // newest first, so the sessions you're working in appear right away
        unread.sort_by_key(|(modified, _, _)| -modified);
        let (all, mut done) = (unread.len(), 0);
        let show_progress = unread.iter().map(|(_, len, _)| len).sum::<u64>() > 50_000_000;
        for batch in unread.chunks(16) {
            changed |= self.read(batch.iter().map(|(_, _, f)| f.clone()).collect());
            done += batch.len();
            if show_progress {
                self.loading = Some((done, all));
                self.scan_live();
                progress(self);
            }
        }
        self.loading = None;
        if show_progress {
            changed |= self.scan_live();
        }

        for f in files_in(&paths::events_dir(), "jsonl") {
            changed |= self.read_events(&f);
        }
        for f in files_in(&paths::status_line_dir(), "json") {
            changed |= self.read_status_line(&f);
        }
        if time::now() - self.last_static > time::MIN {
            changed |= self.scan_static();
        }
        changed
    }

    /// Looks only at files that are known to have changed.
    pub fn scan_files(&mut self, files: &HashSet<PathBuf>) -> bool {
        let projects = paths::projects_dir();
        let (events, status, live) = (paths::events_dir(), paths::status_line_dir(), paths::live_sessions_dir());
        let mut transcripts = vec![];
        let (mut changed, mut look_everywhere, mut look_live) = (false, false, false);
        for f in files {
            let is_json_lines = f.extension() == Some(OsStr::new("jsonl"));
            if let Ok(rel) = f.strip_prefix(&projects) {
                if is_json_lines && self.sessions.contains_key(f) && f.exists() {
                    transcripts.push(f.clone());
                } else if is_json_lines || rel.file_name() == Some(OsStr::new("custom-title.json")) {
                    look_everywhere = true; // new, renamed or deleted
                }
            } else if f.starts_with(&events) && is_json_lines {
                changed |= self.read_events(f);
            } else if f.starts_with(&status) && f.extension() == Some(OsStr::new("json")) {
                changed |= self.read_status_line(f);
            } else if f.starts_with(&live) {
                look_live = true;
            }
        }
        if look_everywhere {
            return self.scan(|_| {}) | changed;
        }
        changed |= self.read(transcripts);
        if look_live {
            changed |= self.scan_live();
        }
        changed
    }

    /// Reads the new lines of these transcripts, several at a time.
    fn read(&mut self, files: Vec<PathBuf>) -> bool {
        // take them out of the map so that each can be changed in place on its own thread
        let work: Vec<_> = files.into_iter().filter_map(|f| self.sessions.remove_entry(&f)).map(Mutex::new).collect();
        let (next, changed) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let run = || {
            while let Some(slot) = work.get(next.fetch_add(1, Ordering::Relaxed)) {
                let Ok(mut slot) = slot.lock() else { continue };
                if read_new_lines(&mut slot.1) {
                    changed.fetch_add(1, Ordering::Relaxed);
                }
            }
        };
        match work.len().min(std::thread::available_parallelism().map_or(2, |n| n.get().div_ceil(2)).min(8)) {
            0 => {}
            1 => run(),
            threads => std::thread::scope(|scope| {
                for _ in 0..threads {
                    scope.spawn(run);
                }
            }),
        }
        for slot in work {
            let (file, s) = slot.into_inner().unwrap_or_else(|broken| broken.into_inner());
            self.sessions.insert(file, s);
        }
        changed.into_inner() > 0
    }

    /// The most recent session with this id.
    fn find(&mut self, id: &str) -> Option<&mut Arc<Session>> {
        self.sessions.values_mut().filter(|s| !s.is_subagent && *s.id == *id).max_by_key(|s| s.last)
    }

    fn scan_titles(&mut self) -> bool {
        let mut changed = false;
        for s in self.sessions.values_mut().filter(|s| !s.is_subagent) {
            let file = s.file.with_extension("").join("custom-title.json");
            let Some(title) = read_json(&file).and_then(|o| str_of(&o, "customTitle")) else { continue };
            if s.custom_title.as_deref() != Some(&title) {
                Arc::make_mut(s).custom_title = Some(title);
                changed = true;
            }
        }
        changed
    }

    /// Which sessions are open, from ~/.claude/sessions/<pid>.json.
    fn scan_live(&mut self) -> bool {
        let mut live = HashMap::new();
        for o in files_in(&paths::live_sessions_dir(), "json").iter().filter_map(|f| read_json(f)) {
            let pid = o.get("pid").and_then(Value::as_u64).and_then(|p| u32::try_from(p).ok()).unwrap_or(0);
            let Some(id) = str_of(&o, "sessionId").filter(|_| system::process_alive(pid)) else { continue };
            if let Some(s) = self.find(&id) {
                live.insert(s.file.clone(), LiveProcess { pid, status: str_of(&o, "status"), name: str_of(&o, "name") });
            }
        }
        let mut changed = false;
        for (file, s) in &mut self.sessions {
            let now = live.remove(file);
            if s.live != now {
                Arc::make_mut(s).live = now;
                changed = true;
            }
        }
        changed
    }

    /// Reads events appended by `overseer hook` (one JSON object per line, one file per session).
    fn read_events(&mut self, file: &Path) -> bool {
        let Ok(len) = fs::metadata(file).map(|m| m.len()) else { return false };
        let seen = self.event_offsets.get(file).copied();
        if seen == Some(len) {
            return false;
        }
        // the first time, and after the hook cut the file in half, only the end matters
        let from = seen.filter(|o| *o < len).unwrap_or(len.saturating_sub(EVENT_TAIL));
        let Some(bytes) = read_from(file, from) else { return false };
        let Some(end) = memchr::memrchr(b'\n', &bytes) else { return false };
        self.event_offsets.insert(file.to_path_buf(), from + end as u64 + 1);

        let id = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let Some(s) = self.find(&id) else { return false };
        let before = s.hook.clone().unwrap_or_default();
        let mut hook = before.clone();
        for o in bytes[..end].split(|b| *b == b'\n').filter_map(|l| serde_json::from_slice::<Object>(l).ok()) {
            apply_event(&mut hook, &o);
        }
        if hook == before {
            return false;
        }
        Arc::make_mut(s).hook = Some(hook);
        true
    }

    /// Reads a snapshot written by `overseer statusline`.
    fn read_status_line(&mut self, file: &Path) -> bool {
        let id = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let modified = time::modified(file);
        let Some(s) = self.find(&id) else { return false };
        if s.status.as_ref().is_some_and(|s| s.updated >= modified) {
            return false;
        }
        let Some(mut status) = fs::read(file).ok().and_then(|b| integration::parse_status(&b)) else { return false };
        status.updated = modified;
        Arc::make_mut(s).status = Some(status);
        true
    }

    /// Skills, agents and commands.
    fn scan_static(&mut self) -> bool {
        self.last_static = time::now();
        let mut skills: Vec<SkillInfo> = vec![];
        find_skills(&paths::skills_dir(), 6, &mut skills);
        skills.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then(b.personal.cmp(&a.personal)));
        skills.dedup_by(|a, b| a.name == b.name);
        let (agents, commands) = (markdown(&paths::agents_dir()), markdown(&paths::commands_dir()));
        let same = *self.skills == skills && *self.agents == agents && *self.commands == commands;
        if !same {
            (self.skills, self.agents, self.commands) = (Arc::new(skills), Arc::new(agents), Arc::new(commands));
        }
        !same
    }
}

fn read_from(file: &Path, offset: u64) -> Option<Vec<u8>> {
    let mut f = File::open(file).ok()?;
    f.seek(SeekFrom::Start(offset)).ok()?;
    let mut bytes = vec![];
    f.read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// Reads only the lines appended since last time, one at a time so that big transcripts don't fill the memory.
fn read_new_lines(s: &mut Arc<Session>) -> bool {
    let Ok(mut f) = File::open(&s.file) else { return false };
    let Ok(len) = f.metadata().map(|m| m.len()) else { return false };
    if len == s.offset {
        return false;
    }
    let s = Arc::make_mut(s);
    if len < s.offset {
        // rewritten: start over, keeping what doesn't come from the transcript
        let fresh = Session::new(&s.file, s.parent.clone());
        let old = std::mem::replace(s, fresh);
        (s.live, s.hook, s.status, s.custom_title) = (old.live, old.hook, old.status, old.custom_title);
    }
    if f.seek(SeekFrom::Start(s.offset)).is_err() {
        return false;
    }
    let mut reader = BufReader::with_capacity(256 * 1024, f);
    let mut line = Vec::new();
    let mut changed = false;
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(n) if n > 0 && line.ends_with(b"\n") => {
                transcript::apply_line(s, &line);
                s.offset += n as u64;
                changed = true;
            }
            _ => return changed, // the end, or a line still being written
        }
        if line.capacity() > 8 * 1024 * 1024 {
            line = Vec::new();
        }
    }
}

fn apply_event(h: &mut LiveState, o: &Object) {
    let Some(event) = str_of(o, "hook_event_name") else { return };
    let at = str_of(o, "_overseer_time").map_or(0, |t| time::parse(&t));
    if at != 0 && at < h.updated {
        return; // seen before (the file was cut in half)
    }
    h.updated = if at == 0 { time::now() } else { at };
    let tool = str_of(o, "tool_name").map(|t| tools::label(&t));
    match event.as_str() {
        "PreToolUse" => {
            h.running_tool = tool.or_else(|| Some("?".into()));
            h.running_detail = o.get("tool_input").and_then(event_detail);
            h.waiting_for_permission = false;
        }
        "PostToolUse" | "PostToolUseFailure" => {
            (h.running_tool, h.running_detail) = (None, None);
            h.waiting_for_permission = false;
        }
        "PermissionRequest" => {
            h.waiting_for_permission = true;
            h.message = Some(format!("Wants to use {}", tool.unwrap_or_else(|| "a tool".into())));
        }
        "Notification" => {
            h.message = str_of(o, "message");
            if str_of(o, "notification_type").as_deref() == Some("permission_prompt") {
                h.waiting_for_permission = true;
            }
        }
        "UserPromptSubmit" => {
            h.waiting_for_permission = false;
            h.message = None;
        }
        "Stop" => {
            h.running_tool = None;
            h.waiting_for_permission = false;
        }
        "SessionEnd" => h.running_tool = None,
        _ => {}
    }
}

fn event_detail(input: &Value) -> Option<String> {
    let keys = ["description", "command", "file_path", "pattern", "url", "query", "prompt"];
    let found = keys.iter().filter_map(|k| input[*k].as_str()).find(|s| !s.trim().is_empty())?;
    Some(text::one_line(found, 200))
}

fn find_skills(dir: &Path, depth: u32, out: &mut Vec<SkillInfo>) {
    let file = dir.join("SKILL.md");
    if file.is_file() {
        let (name, description) = frontmatter(&file);
        let folder = dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let personal = !dir.components().any(|c| c.as_os_str() == "synced");
        out.push(SkillInfo { name: name.unwrap_or(folder), description, personal });
    }
    if depth == 0 {
        return;
    }
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        // is_dir on the path, not the entry: skill folders are often links
        if e.path().is_dir() {
            find_skills(&e.path(), depth - 1, out);
        }
    }
}

fn markdown(dir: &Path) -> Vec<MarkdownItem> {
    let mut list: Vec<_> = files_in(dir, "md")
        .into_iter()
        .map(|file| {
            let (name, description) = frontmatter(&file);
            MarkdownItem {
                name: name.unwrap_or_else(|| file.file_stem().unwrap_or_default().to_string_lossy().into_owned()),
                description,
                file,
            }
        })
        .collect();
    list.sort_by_key(|i| i.name.to_lowercase());
    list
}

/// name: and description: from the first lines of a Markdown file.
fn frontmatter(file: &Path) -> (Option<String>, Option<String>) {
    let (mut name, mut description) = (None, None);
    let Ok(f) = File::open(file) else { return (None, None) };
    for line in BufReader::new(f).lines().take(40).map_while(Result::ok) {
        let value = |v: &str| Some(v.trim().trim_matches(['"', '\'']).to_string());
        if let Some(v) = line.strip_prefix("name:") {
            name = value(v);
        } else if let Some(v) = line.strip_prefix("description:") {
            description = value(v);
        }
    }
    (name, description)
}

// ================= running it in the background =================

enum Message {
    Changed(Vec<PathBuf>),
    Rescan,
    ClearHistory,
    Stop(Sender<()>),
}

/// Controls the background thread.
#[derive(Clone)]
pub struct Handle(Sender<Message>);

impl Handle {
    /// Looks at everything again soon, skills and agents included.
    pub fn rescan(&self) {
        let _ = self.0.send(Message::Rescan);
    }
    pub fn clear_history(&self) {
        let _ = self.0.send(Message::ClearHistory);
    }
    /// Saves the index and history, and ends the thread.
    pub fn stop(&self) {
        let (tx, rx) = channel();
        if self.0.send(Message::Stop(tx)).is_ok() {
            let _ = rx.recv_timeout(Duration::from_secs(10));
        }
    }
}

const FULL_SCAN: Duration = Duration::from_secs(15);
/// Changes come in bursts; wait this long to handle them together.
const SETTLE: Duration = Duration::from_millis(150);
const SAVE_INDEX: Duration = Duration::from_secs(60);
const SAVE_HISTORY: Duration = Duration::from_secs(600);

/// Starts watching. `on_change` gets a new snapshot, on the background thread, whenever something changed.
pub fn start(mut on_change: impl FnMut(Snapshot) + Send + 'static) -> Handle {
    let (tx, rx) = channel();
    let handle = Handle(tx.clone());
    let run = move || {
        let mut store = Store::open(history::default_file());
        on_change(store.snapshot());

        let pending = paths::pending_dir();
        let watched = [
            (paths::projects_dir(), RecursiveMode::Recursive),
            (paths::live_sessions_dir(), RecursiveMode::NonRecursive),
            (paths::events_dir(), RecursiveMode::NonRecursive),
            (paths::status_line_dir(), RecursiveMode::NonRecursive),
            (pending.clone(), RecursiveMode::NonRecursive),
        ];
        let mut watcher = notify::recommended_watcher(move |e: notify::Result<notify::Event>| {
            let _ = match e {
                Ok(e) if e.kind.is_access() => Ok(()),
                Ok(e) => tx.send(Message::Changed(e.paths)),
                Err(_) => tx.send(Message::Changed(vec![])), // too many changes at once: the next full pass finds them
            };
        })
        .ok();
        for (dir, mode) in &watched {
            let _ = fs::create_dir_all(dir);
            if let Some(w) = &mut watcher {
                let _ = w.watch(dir, *mode); // a folder that can't be watched is covered by the full pass
            }
        }

        store.scan(|s| on_change(s.snapshot()));
        on_change(store.snapshot());
        let (mut last_full, mut last_index, mut last_history) = (Instant::now(), Instant::now(), Instant::now());
        let mut unsaved = true;
        loop {
            let wait = FULL_SCAN.saturating_sub(last_full.elapsed());
            let mut files = HashSet::new();
            let mut full = false;
            let mut next = match rx.recv_timeout(wait) {
                Ok(m) => Some(m),
                Err(RecvTimeoutError::Timeout) => {
                    full = true;
                    None
                }
                Err(RecvTimeoutError::Disconnected) => break,
            };
            if matches!(next, Some(Message::Changed(_))) {
                std::thread::sleep(SETTLE);
            }
            while let Some(m) = next {
                match m {
                    Message::Changed(paths) => files.extend(paths),
                    Message::Rescan => {
                        store.last_static = 0;
                        full = true;
                    }
                    Message::ClearHistory => {
                        store.clear_history();
                        on_change(store.snapshot());
                    }
                    Message::Stop(done) => {
                        store.save_index();
                        store.save_history();
                        let _ = done.send(());
                        return;
                    }
                }
                next = rx.try_recv().ok();
            }
            let mut changed = files.iter().any(|f| f.starts_with(&pending));
            let read = if full { store.scan(|s| on_change(s.snapshot())) } else { store.scan_files(&files) };
            if full {
                last_full = Instant::now();
            }
            changed |= read;
            unsaved |= read;
            if changed {
                on_change(store.snapshot());
            }
            if unsaved && last_index.elapsed() > SAVE_INDEX {
                store.save_index();
                (unsaved, last_index) = (false, Instant::now());
            }
            if last_history.elapsed() > SAVE_HISTORY {
                store.save_history();
                last_history = Instant::now();
            }
        }
    };
    std::thread::Builder::new().name("sessions".into()).spawn(run).expect("a thread can be started");
    handle
}
