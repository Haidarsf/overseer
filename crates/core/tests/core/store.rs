use crate::Folders;
use overseer_core::history::{Archived, UsageHistory};
use overseer_core::models::{Session, SessionState, Usage};
use overseer_core::store::{Snapshot, Store};
use overseer_core::{demo, time};
use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn session(file: &str, output: i64, parent: Option<&str>, title: &str) -> Session {
    let mut s = Session::new(Path::new(file), parent.map(Into::into));
    s.custom_title = Some(title.into());
    s.output = output;
    s.usages = Arc::new(vec![Usage {
        time: time::parse("2026-10-01T10:00:00Z"),
        model: Some("claude-opus-5-5".into()),
        project: Some(r"C:\code\app".into()),
        input: 10,
        output,
        cache_write: 5,
        cache_read: 0,
    }]);
    s
}

fn all(h: &UsageHistory) -> Vec<Archived> {
    h.gone([])
}

#[test]
fn history_saves_and_loads_usage() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("usage-history.json");
    let mut h = UsageHistory::open(file.clone());
    assert!(h.update(&[session("p/a.jsonl", 20, None, "Fix the login bug")]));
    h.save();
    let list = all(&UsageHistory::open(file));
    assert_eq!(list.len(), 1);
    assert_eq!((&*list[0].id, list[0].title.as_deref()), ("a", Some("Fix the login bug")));
    assert_eq!(list[0].usages[0].billable(), 35);
    assert_eq!(list[0].usages[0].time, time::parse("2026-10-01T10:00:00Z"));
}

#[test]
fn history_reads_the_file_of_overseer_0_3() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("h.json");
    let old = r#"{"Version":1,"Sessions":[{"FilePath":"C:\\p\\agent-1.jsonl","Id":"agent-1","IsSubagent":true,"Output":20,"Usages":[
        {"Time":"2026-10-01T12:00:00.1234567+02:00","Model":"claude-opus-5-5","SessionId":"parent","Project":"C:\\code","Input":10,"Output":20,"CacheRead":1,"CacheWrite":5},
        {"Time":"0001-01-01T00:00:00","SessionId":"parent","Input":1,"Output":0,"CacheRead":0,"CacheWrite":0}]}]}"#;
    std::fs::write(&file, old).unwrap();
    let list = all(&UsageHistory::open(file));
    assert_eq!((&*list[0].owner, list[0].is_subagent, list[0].usages.len()), ("parent", true, 2));
    assert_eq!(list[0].usages[0].time, time::parse("2026-10-01T10:00:00.123Z"));
    assert_eq!(list[0].usages[1].time, 0);
}

#[test]
fn history_only_returns_transcripts_that_are_gone() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = UsageHistory::open(dir.path().join("h.json"));
    h.update(&[session("p/a.jsonl", 20, None, "A"), session("p/b.jsonl", 20, None, "B")]);
    let gone = h.gone([Path::new("P/A.jsonl")]);
    assert_eq!(gone.iter().map(|e| &*e.id).collect::<Vec<_>>(), ["b"]);
}

#[test]
fn history_notices_growth_and_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = UsageHistory::open(dir.path().join("h.json"));
    h.update(&[session("p/a.jsonl", 20, None, "A")]);
    assert!(!h.update(&[session("p/a.jsonl", 20, None, "A")]));
    // a streaming reply finishing raises the output count without adding a record
    assert!(h.update(&[session("p/a.jsonl", 400, None, "A")]));
    assert_eq!(all(&h)[0].output, 400);
}

#[test]
fn history_keeps_short_titles_and_none_for_subagents() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("h.json");
    let mut h = UsageHistory::open(file.clone());
    assert!(!h.update(&[Session::new(Path::new("p/empty.jsonl"), None)]));
    h.update(&[session("p/a.jsonl", 1, None, &"x".repeat(500)), session("p/a/subagents/agent-1.jsonl", 1, Some("a"), "t")]);
    let list = all(&h);
    assert!(list.iter().find(|e| !e.is_subagent).unwrap().title.as_ref().unwrap().chars().count() <= 120);
    let sub = list.iter().find(|e| e.is_subagent).unwrap();
    assert_eq!((sub.title.as_deref(), &*sub.owner), (None, "a"));
    h.save();
    assert!(file.exists());
    h.clear();
    assert!(!file.exists() && h.is_empty());
}

#[test]
fn a_damaged_history_is_set_aside() {
    let f = Folders::new();
    let file = f.overseer().join("usage-history.json");
    std::fs::write(&file, "{ damaged").unwrap();
    assert!(UsageHistory::open(file).is_empty());
    assert!(f.overseer().join("usage-history.json.bad").exists());
}

#[test]
fn two_transcripts_with_one_session_id_are_both_kept() {
    // resuming or copying a session can leave two files with one id (this crashed 0.3.0 at startup)
    let make = |file: &str| Arc::new(Session::new(Path::new(file), None));
    let (newer, older, other) = (make("a/e4b5fb97.jsonl"), make("b/e4b5fb97.jsonl"), make("a/11111111.jsonl"));
    let snap = Snapshot { top: vec![newer.clone(), older, other.clone()], ..Default::default() };
    assert!(Arc::ptr_eq(snap.by_id("e4b5fb97").unwrap(), &newer)); // the first (most relevant) one wins
    assert!(Arc::ptr_eq(snap.by_id("11111111").unwrap(), &other));
}

// ---------- the store ----------

const ID: &str = "11111111-2222-3333-4444-555555555555";

fn reply(message: &str, output: i64) -> String {
    format!(
        r#"{{"type":"assistant","timestamp":"2026-09-01T10:00:00Z","cwd":"C:\\code\\app","message":{{"id":"{message}","model":"claude-opus-5-5","usage":{{"input_tokens":10,"output_tokens":{output},"cache_read_input_tokens":100,"cache_creation_input_tokens":5}}}}}}"#
    ) + "\n"
}

fn project(f: &Folders) -> PathBuf {
    let dir = f.claude().join("projects/C--code-app");
    std::fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap();
    dir
}

fn open(f: &Folders) -> Store {
    Store::open(f.overseer().join("usage-history.json"))
}

#[test]
fn usage_survives_claude_code_deleting_the_transcript() {
    let f = Folders::new();
    let transcript = project(&f).join(format!("{ID}.jsonl"));
    std::fs::write(&transcript, reply("msg_1", 20)).unwrap();
    let mut first = open(&f);
    first.scan(|_| {});
    first.save_history();
    assert_eq!(first.snapshot().all_usage().count(), 1);

    std::fs::remove_file(&transcript).unwrap(); // what cleanupPeriodDays does after 30 days

    first.scan(|_| {}); // while Overseer is open
    assert_eq!(first.snapshot().all_usage().count(), 1);
    let mut later = open(&f); // and after a restart
    later.scan(|_| {});
    let snap = later.snapshot();
    let usage: Vec<_> = snap.all_usage().collect();
    assert_eq!(usage.len(), 1);
    assert_eq!((&**usage[0].0, usage[0].1.billable(), usage[0].1.cache_read), (ID, 35, 100));
    assert_eq!(usage[0].1.time, time::parse("2026-09-01T10:00:00Z"));
    assert!(snap.titles().contains_key(ID));

    later.clear_history();
    assert_eq!(later.snapshot().all_usage().count(), 0);
}

#[test]
fn reads_only_what_was_added_and_waits_for_whole_lines() {
    let f = Folders::new();
    let transcript = project(&f).join(format!("{ID}.jsonl"));
    let sub = project(&f).join(ID).join("subagents");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(&transcript, reply("m1", 1)).unwrap();
    std::fs::write(sub.join("agent-1.jsonl"), reply("s1", 7)).unwrap();
    let mut store = open(&f);
    store.scan(|_| {});
    let output = |s: &Store| s.snapshot().by_id(ID).unwrap().output;
    assert_eq!(output(&store), 1);
    let snap = store.snapshot();
    assert_eq!(snap.subagents_of(ID).len(), 1);
    assert!(snap.all_usage().all(|(owner, _)| **owner == *ID)); // a subagent's tokens count for its parent

    let next = reply("m2", 10);
    let (half, rest) = next.split_at(60);
    let append = |text: &str| std::fs::OpenOptions::new().append(true).open(&transcript).unwrap().write_all(text.as_bytes()).unwrap();
    let changed = HashSet::from([transcript.clone()]);
    append(half);
    assert!(!store.scan_files(&changed));
    append(rest);
    assert!(store.scan_files(&changed));
    assert_eq!(output(&store), 11);
    assert_eq!(snap.by_id(ID).unwrap().output, 1); // older snapshots don't change
    assert!(!store.scan(|_| {}));

    store.save_index();
    let again = open(&f);
    assert_eq!(output(&again), 11); // from the index, before any scan
    assert_eq!(again.snapshot().by_id(ID).unwrap().usages, store.snapshot().by_id(ID).unwrap().usages);

    std::fs::write(&transcript, reply("m9", 3)).unwrap(); // rewritten shorter
    store.scan(|_| {});
    assert_eq!((output(&store), store.snapshot().by_id(ID).unwrap().calls), (3, 1));
}

#[test]
fn live_state_comes_from_hooks() {
    let f = Folders::new();
    std::fs::write(project(&f).join(format!("{ID}.jsonl")), reply("m1", 1)).unwrap();
    std::fs::create_dir_all(f.claude().join("sessions")).unwrap();
    let live = serde_json::json!({ "pid": std::process::id(), "sessionId": ID, "status": "busy", "name": "My session" });
    std::fs::write(f.claude().join("sessions/1.json"), live.to_string()).unwrap();
    let mut store = open(&f);
    store.scan(|_| {});
    let now = |s: &Store| s.snapshot().by_id(ID).unwrap().clone();
    assert_eq!((now(&store).state(), now(&store).title()), (SessionState::Working, "My session"));

    let events = f.overseer().join("events").join(format!("{ID}.jsonl"));
    let hook = |event: &str| {
        let o = serde_json::json!({ "session_id": ID, "hook_event_name": event, "tool_name": "Bash", "tool_input": { "command": "ls" } });
        overseer_core::integration::run_hook(o.to_string().as_bytes());
    };
    hook("PreToolUse");
    assert!(store.scan_files(&HashSet::from([events.clone()])));
    assert_eq!(now(&store).running(), Some(("Bash", Some("ls"))));
    hook("PermissionRequest");
    store.scan_files(&HashSet::from([events.clone()]));
    assert_eq!(now(&store).state(), SessionState::Needs);
    hook("Stop");
    store.scan_files(&HashSet::from([events]));
    assert_eq!((now(&store).state(), now(&store).running()), (SessionState::Working, None));

    std::fs::remove_file(f.claude().join("sessions/1.json")).unwrap();
    store.scan(|_| {});
    assert!(now(&store).state().is_done());
}

#[test]
fn the_demo_folder_reads_back() {
    let f = Folders::new();
    let root = f.overseer().join("demo");
    let (claude, overseer) = demo::create(&root).unwrap();
    std::env::set_var("CLAUDE_CONFIG_DIR", claude);
    std::env::set_var("OVERSEER_HOME", overseer);
    let mut store = Store::open(root.join("h.json"));
    store.scan(|_| {});
    let snap = store.snapshot();
    assert_eq!(snap.top.len(), 6);
    assert_eq!(snap.top.iter().filter(|s| s.is_live()).count(), 2);
    assert_eq!((snap.pending.len(), snap.skills.len(), snap.agents.len()), (1, 3, 1));
    assert_eq!(snap.latest_limits().unwrap().five_hour_used_percent, Some(46.0));
}
