//! Overseer's own copy of token usage: ~/.overseer/usage-history.json.
//!
//! Claude Code deletes transcripts after 30 days by default (cleanupPeriodDays), which would make Reports
//! forget them. While a transcript exists its entry here is refreshed from it; once it's gone, the last copy
//! stays. Only numbers, model names, project folders and session titles are kept, never the conversation.
//!
//! The file format is the one Overseer 0.3 introduced, so either version can read it.

use crate::models::{Session, Usage};
use crate::paths::{self, error_log};
use crate::text;
use crate::time::{self, Ms};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const FORMAT: u32 = 1;
const MAX_TITLE: usize = 120;

/// The usage numbers of one transcript.
#[derive(Debug, Clone)]
pub struct Archived {
    pub file: String,
    pub id: Arc<str>,
    /// The session the tokens count for (the parent, for subagents).
    pub owner: Arc<str>,
    pub is_subagent: bool,
    pub title: Option<String>,
    pub output: i64,
    pub usages: Arc<Vec<Usage>>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct FileFormat {
    version: u32,
    #[serde(default)]
    sessions: Vec<FileSession>,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct FileSession {
    file_path: String,
    id: Arc<str>,
    is_subagent: bool,
    title: Option<String>,
    output: i64,
    usages: Vec<FileUsage>,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct FileUsage {
    #[serde(with = "time::iso")]
    time: Ms,
    model: Option<Arc<str>>,
    session_id: Arc<str>,
    project: Option<Arc<str>>,
    input: i64,
    output: i64,
    cache_read: i64,
    cache_write: i64,
}

/// Windows paths differ only in case; elsewhere that's harmless for transcript names, which are ids.
fn key(file: &str) -> String {
    file.to_lowercase()
}

pub struct UsageHistory {
    file: PathBuf,
    entries: HashMap<String, Archived>,
    dirty: bool,
}

/// ~/.overseer/usage-history.json for the default ~/.claude; a separate file for any other Claude folder.
pub fn default_file() -> PathBuf {
    let full = |p: PathBuf| std::path::absolute(&p).unwrap_or(p).to_string_lossy().trim_end_matches(['/', '\\']).to_lowercase();
    let claude = full(paths::claude_dir());
    if claude == full(paths::home().join(".claude")) {
        return paths::overseer_dir().join("usage-history.json");
    }
    let hash: String = Sha256::digest(claude.as_bytes())[..4].iter().map(|b| format!("{b:02x}")).collect();
    paths::overseer_dir().join(format!("usage-history-{hash}.json"))
}

impl UsageHistory {
    /// Reads the file. One that can't be read is kept next to it as .bad, for a bug report.
    pub fn open(file: PathBuf) -> Self {
        let mut h = Self { entries: HashMap::new(), dirty: false, file };
        let Ok(bytes) = std::fs::read(&h.file) else { return h };
        match serde_json::from_slice::<FileFormat>(&bytes) {
            Ok(f) if f.version == FORMAT => h.fill(f),
            Ok(_) => h.set_aside("written by a newer version of Overseer"),
            Err(e) => h.set_aside(&e.to_string()),
        }
        h
    }

    fn set_aside(&self, why: &str) {
        error_log::write(why, "usage history");
        let mut bad = self.file.clone().into_os_string();
        bad.push(".bad");
        let _ = std::fs::copy(&self.file, bad);
    }

    fn fill(&mut self, f: FileFormat) {
        // the same few names repeat in every record: share them
        let mut names: HashSet<Arc<str>> = HashSet::new();
        let mut share = |s: Arc<str>| match names.get(&s) {
            Some(n) => n.clone(),
            None => {
                names.insert(s.clone());
                s
            }
        };
        for s in f.sessions.into_iter().filter(|s| !s.file_path.is_empty()) {
            let owner = s.usages.first().map(|u| u.session_id.clone()).filter(|o| !o.is_empty()).unwrap_or_else(|| s.id.clone());
            let usages = s.usages.into_iter().map(|u| Usage {
                time: u.time,
                model: u.model.map(&mut share),
                project: u.project.map(&mut share),
                input: u.input,
                output: u.output,
                cache_read: u.cache_read,
                cache_write: u.cache_write,
            });
            let usages = Arc::new(usages.collect());
            let e = Archived { id: s.id, owner, is_subagent: s.is_subagent, title: s.title, output: s.output, usages, file: s.file_path };
            self.entries.insert(key(&e.file), e);
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Refreshes the entries of transcripts that still exist. Returns true if anything changed.
    pub fn update<'a>(&mut self, current: impl IntoIterator<Item = &'a Session>) -> bool {
        let mut changed = false;
        for s in current.into_iter().filter(|s| !s.usages.is_empty()) {
            let file = s.file.to_string_lossy();
            let title = (!s.is_subagent).then(|| text::one_line(s.title(), MAX_TITLE));
            let k = key(&file);
            if self.entries.get(&k).is_some_and(|e| e.usages.len() == s.usages.len() && e.output == s.output && e.title == title) {
                continue;
            }
            let e = Archived {
                file: file.into_owned(),
                id: s.id.clone(),
                owner: s.owner().clone(),
                is_subagent: s.is_subagent,
                title,
                output: s.output,
                usages: s.usages.clone(),
            };
            self.entries.insert(k, e);
            changed = true;
        }
        self.dirty |= changed;
        changed
    }

    /// Entries whose transcript Overseer no longer sees (deleted by Claude Code, or moved away).
    pub fn gone<'a>(&self, current: impl IntoIterator<Item = &'a Path>) -> Vec<Archived> {
        let seen: HashSet<String> = current.into_iter().map(|p| key(&p.to_string_lossy())).collect();
        self.entries.iter().filter(|(k, _)| !seen.contains(*k)).map(|(_, e)| e.clone()).collect()
    }

    /// Writes the file if something changed since the last save.
    pub fn save(&mut self) {
        if !self.dirty {
            return;
        }
        let sessions = self.entries.values().map(|e| FileSession {
            file_path: e.file.clone(),
            id: e.id.clone(),
            is_subagent: e.is_subagent,
            title: e.title.clone(),
            output: e.output,
            usages: e
                .usages
                .iter()
                .map(|u| FileUsage {
                    time: u.time,
                    model: u.model.clone(),
                    session_id: e.owner.clone(),
                    project: u.project.clone(),
                    input: u.input,
                    output: u.output,
                    cache_read: u.cache_read,
                    cache_write: u.cache_write,
                })
                .collect(),
        });
        let f = FileFormat { version: FORMAT, sessions: sessions.collect() };
        let saved = serde_json::to_vec(&f).map_err(std::io::Error::from).and_then(|b| paths::write_atomic(&self.file, b, ".tmp"));
        match saved {
            Ok(()) => self.dirty = false,
            Err(e) => error_log::write(&e.to_string(), "usage history save"),
        }
    }

    /// Forgets everything and deletes the file.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.dirty = false;
        let _ = std::fs::remove_file(&self.file);
    }
}
