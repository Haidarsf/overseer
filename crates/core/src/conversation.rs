//! Reading and searching conversations straight from the transcripts.

use crate::models::Session;
use crate::text;
use crate::time::{self, Ms};
use crate::tools;
use crate::transcript::{self, Content, ASSISTANT, USER};
use regex::bytes::RegexBuilder;
use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum Role {
    You,
    Claude,
    Tool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub time: Ms,
    pub role: Role,
    pub text: String,
    /// The tool's name, for tool calls.
    pub tool: Option<String>,
}

/// The messages and tool calls in one transcript line, without Claude Code's hidden wrappers.
pub fn from_line(line: &[u8]) -> Vec<Item> {
    let Some(l) = transcript::parse_line(line, &[ASSISTANT, USER]) else { return vec![] };
    let claude = match l.kind.get() {
        Some("assistant") => true,
        Some("user") if !l.is_meta() => false,
        _ => return vec![],
    };
    let role = if claude { Role::Claude } else { Role::You };
    let time = l.timestamp.get().map_or(0, time::parse);
    let message = |text: String| {
        let hidden = text.is_empty() || (!claude && text.trim_start().starts_with('<'));
        (!hidden).then_some(Item { time, role, text, tool: None })
    };
    match l.message().content() {
        Content::None => vec![],
        Content::Text(t) => message(t).into_iter().collect(),
        Content::Blocks(blocks) => blocks
            .into_iter()
            .filter_map(|b| match b.kind.get() {
                Some("text") => message(b.text.0.unwrap_or_default()),
                Some("tool_use") if claude => {
                    let name = b.name.get().unwrap_or("?");
                    Some(Item { time, role: Role::Tool, text: b.input().detail(name), tool: Some(tools::label(name)) })
                }
                _ => None,
            })
            .collect(),
    }
}

fn each_line(path: &Path, mut f: impl FnMut(&[u8]) -> bool) {
    let Ok(file) = File::open(path) else { return };
    let mut reader = BufReader::with_capacity(256 * 1024, file);
    let mut line = vec![];
    while reader.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
        if !f(&line) {
            return;
        }
        line.clear();
    }
}

/// The last `max` items of a conversation, oldest first.
pub fn read(path: &Path, max: usize) -> Vec<Item> {
    let mut list = VecDeque::new();
    each_line(path, |line| {
        list.extend(from_line(line));
        while list.len() > max {
            list.pop_front();
        }
        true
    });
    list.into()
}

#[derive(Debug, Clone)]
pub struct Hit {
    pub session: Arc<Session>,
    pub time: Ms,
    pub role: Role,
    pub snippet: String,
}

/// Finds `query` (any case) in prompts, replies and tool calls, newest sessions first.
pub fn search(sessions: &[Arc<Session>], query: &str, max: usize, cancelled: &AtomicBool) -> Vec<Hit> {
    if query.trim().is_empty() {
        return vec![];
    }
    // the transcript holds JSON, so look for the query the way JSON writes it
    let json = serde_json::to_string(query).unwrap_or_default();
    let Ok(quick) = RegexBuilder::new(&regex::escape(json.trim_matches('"'))).case_insensitive(true).build() else { return vec![] };
    let needle = query.to_lowercase();
    let mut order: Vec<&Arc<Session>> = sessions.iter().collect();
    order.sort_by_key(|s| -s.last);

    let (next, found) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let results: Vec<Mutex<Vec<Hit>>> = order.iter().map(|_| Mutex::default()).collect();
    let run = || loop {
        let i = next.fetch_add(1, Ordering::Relaxed);
        let Some(session) = order.get(i) else { return };
        if found.load(Ordering::Relaxed) >= max {
            return;
        }
        let mut hits = vec![];
        each_line(&session.file, |line| {
            if quick.is_match(line) {
                let hit = from_line(line).into_iter().find_map(|item| {
                    let at = text::find_ignore_case(&item.text, &needle)?;
                    Some(Hit { session: (*session).clone(), time: item.time, role: item.role, snippet: snippet(&item.text, at) })
                });
                hits.extend(hit);
            }
            hits.len() < max && !cancelled.load(Ordering::Relaxed)
        });
        found.fetch_add(hits.len(), Ordering::Relaxed);
        if let Ok(mut slot) = results[i].lock() {
            *slot = hits;
        }
        if cancelled.load(Ordering::Relaxed) {
            return;
        }
    };
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get().div_ceil(2)).min(6);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(run);
        }
    });
    results.into_iter().flat_map(|m| m.into_inner().unwrap_or_default()).take(max).collect()
}

/// About 220 characters around a match.
fn snippet(s: &str, at: usize) -> String {
    let start = s[..at].char_indices().rev().take(60).last().map_or(at, |(i, _)| i);
    let part: String = s[start..].chars().take(221).collect();
    format!("{}{}", if start > 0 { "…" } else { "" }, text::one_line(&part, 220))
}
