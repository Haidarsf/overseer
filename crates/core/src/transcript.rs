//! Applies one line of a Claude Code transcript (.jsonl) to a [`Session`].
//!
//! The transcript format is internal to Claude Code and can change. Everything here is defensive:
//! unknown records and fields of an unexpected type are ignored. Only the fields Overseer shows are
//! turned into Rust values, so a 5 MB tool result costs a scan and no memory.

use crate::models::{ActivityEvent, EventKind, Session, Usage};
use crate::text::one_line;
use crate::time::{self, Ms};
use crate::tools;
use indexmap::IndexMap;
use memchr::memmem;
use serde::de::{Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::Deserialize;
use serde_json::value::RawValue;
use std::fmt;
use std::sync::Arc;

pub const MAX_EVENTS: usize = 500;
const MAX_RECENT: usize = 64;

/// A scalar as text; objects, arrays and null become None instead of an error.
#[derive(Default, Debug)]
pub struct Flex(pub Option<String>);

impl Flex {
    pub fn get(&self) -> Option<&str> {
        self.0.as_deref()
    }
    fn filled(&self) -> Option<&str> {
        self.get().filter(|s| !s.trim().is_empty())
    }
}

impl<'de> Deserialize<'de> for Flex {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Flex;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("any value")
            }
            fn visit_str<E>(self, v: &str) -> Result<Flex, E> {
                Ok(Flex(Some(v.to_string())))
            }
            fn visit_string<E>(self, v: String) -> Result<Flex, E> {
                Ok(Flex(Some(v)))
            }
            fn visit_bool<E>(self, v: bool) -> Result<Flex, E> {
                Ok(Flex(Some(v.to_string())))
            }
            fn visit_i64<E>(self, v: i64) -> Result<Flex, E> {
                Ok(Flex(Some(v.to_string())))
            }
            fn visit_u64<E>(self, v: u64) -> Result<Flex, E> {
                Ok(Flex(Some(v.to_string())))
            }
            fn visit_f64<E>(self, v: f64) -> Result<Flex, E> {
                Ok(Flex(Some(v.to_string())))
            }
            fn visit_unit<E>(self) -> Result<Flex, E> {
                Ok(Flex(None))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Flex, A::Error> {
                while a.next_element::<IgnoredAny>()?.is_some() {}
                Ok(Flex(None))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Flex, A::Error> {
                while a.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(Flex(None))
            }
        }
        d.deserialize_any(V)
    }
}

fn num(f: &Flex) -> i64 {
    f.get().and_then(|s| s.parse().ok()).unwrap_or(0)
}

/// Parses a nested object, treating anything unexpected as empty.
fn part<'a, T: Deserialize<'a> + Default>(raw: Option<&'a RawValue>) -> T {
    raw.and_then(|r| serde_json::from_str(r.get()).ok()).unwrap_or_default()
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Line<'a> {
    #[serde(rename = "type")]
    pub kind: Flex,
    pub timestamp: Flex,
    cwd: Flex,
    version: Flex,
    entrypoint: Flex,
    #[serde(rename = "permissionMode")]
    permission_mode: Flex,
    #[serde(rename = "isMeta")]
    is_meta: Flex,
    #[serde(borrow)]
    message: Option<&'a RawValue>,
    #[serde(borrow)]
    attachment: Option<&'a RawValue>,
}

impl<'a> Line<'a> {
    /// Hidden context that Claude Code adds to a conversation by itself.
    pub fn is_meta(&self) -> bool {
        self.is_meta.get() == Some("true")
    }
    pub fn message(&self) -> Message<'a> {
        part(self.message)
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Message<'a> {
    id: Flex,
    model: Flex,
    #[serde(borrow)]
    usage: Option<&'a RawValue>,
    #[serde(borrow)]
    content: Option<&'a RawValue>,
}

impl<'a> Message<'a> {
    pub fn content(&self) -> Content<'a> {
        let Some(raw) = self.content.map(RawValue::get) else { return Content::None };
        match raw.as_bytes().first() {
            Some(b'"') => serde_json::from_str(raw).map_or(Content::None, Content::Text),
            Some(b'[') => {
                let blocks: Vec<&RawValue> = serde_json::from_str(raw).unwrap_or_default();
                Content::Blocks(blocks.into_iter().map(|b| part(Some(b))).collect())
            }
            _ => Content::None,
        }
    }
}

pub enum Content<'a> {
    None,
    Text(String),
    Blocks(Vec<Block<'a>>),
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Block<'a> {
    #[serde(rename = "type")]
    pub kind: Flex,
    pub text: Flex,
    pub name: Flex,
    is_error: Flex,
    #[serde(borrow)]
    input: Option<&'a RawValue>,
    #[serde(borrow)]
    content: Option<&'a RawValue>,
}

impl Block<'_> {
    pub fn input(&self) -> ToolInput {
        part(self.input)
    }

    /// The first text of a tool result.
    fn result_text(&self) -> Option<String> {
        let raw = self.content?.get();
        if raw.starts_with('"') {
            return serde_json::from_str(raw).ok();
        }
        let blocks: Vec<&RawValue> = serde_json::from_str(raw).ok()?;
        part::<Block>(blocks.first().copied()).text.0
    }
}

/// The inputs worth showing. Large ones (file contents, edits) are skipped.
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct ToolInput {
    description: Flex,
    command: Flex,
    file_path: Flex,
    notebook_path: Flex,
    path: Flex,
    pattern: Flex,
    url: Flex,
    query: Flex,
    prompt: Flex,
    skill: Flex,
    action: Flex,
    title: Flex,
    recap: Flex,
}

impl ToolInput {
    /// One line saying what a tool call is about.
    pub fn detail(&self, tool: &str) -> String {
        if tool == "Skill" {
            return self.skill.get().unwrap_or("").to_string();
        }
        [
            &self.description,
            &self.command,
            &self.file_path,
            &self.path,
            &self.pattern,
            &self.url,
            &self.query,
            &self.prompt,
            &self.skill,
            &self.action,
            &self.title,
            &self.recap,
        ]
        .into_iter()
        .find_map(Flex::filled)
        .map_or(String::new(), |v| one_line(v, 200))
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Tokens {
    input_tokens: Flex,
    output_tokens: Flex,
    cache_read_input_tokens: Flex,
    cache_creation_input_tokens: Flex,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Attachment<'a> {
    #[serde(rename = "type")]
    kind: Flex,
    content: Flex,
    #[serde(borrow)]
    identity: Option<&'a RawValue>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Identity {
    #[serde(rename = "marketingName")]
    marketing_name: Flex,
}

/// Parses a transcript line when it holds one of `kinds`; the quick text check skips everything else.
pub fn parse_line<'a>(line: &'a [u8], kinds: &[&[u8]]) -> Option<Line<'a>> {
    if line.len() < 10 || !kinds.iter().any(|k| memmem::find(line, k).is_some()) {
        return None;
    }
    let l: Line = serde_json::from_slice(line).ok()?;
    l.kind.get().is_some().then_some(l)
}

pub const ASSISTANT: &[u8] = br#""type":"assistant""#;
pub const USER: &[u8] = br#""type":"user""#;
const ATTACHMENT: &[u8] = br#""type":"attachment""#;

pub fn apply_line(s: &mut Session, line: &[u8]) {
    let Some(l) = parse_line(line, &[ASSISTANT, USER, ATTACHMENT]) else { return };
    let t = l.timestamp.get().map_or(0, time::parse);
    if t != 0 {
        if s.first == 0 || t < s.first {
            s.first = t;
        }
        s.last = s.last.max(t);
    }
    if s.cwd.is_none() {
        s.cwd = l.cwd.get().map(Into::into);
    }
    let keep = |slot: &mut Option<String>, new: &Flex| {
        if let Some(v) = new.get().filter(|v| slot.as_deref() != Some(v)) {
            *slot = Some(v.to_string());
        }
    };
    keep(&mut s.version, &l.version);
    keep(&mut s.entrypoint, &l.entrypoint);
    keep(&mut s.permission_mode, &l.permission_mode);

    match l.kind.get() {
        Some("assistant") => assistant(s, &l.message(), t),
        Some("user") if !l.is_meta() => user(s, &l.message(), t),
        Some("attachment") => attachment(s, part(l.attachment)),
        _ => {}
    }
    while s.events.len() > MAX_EVENTS {
        s.events.pop_front();
    }
}

fn inc(map: &mut IndexMap<String, u32>, key: &str) {
    match map.get_mut(key) {
        Some(n) => *n += 1,
        None => {
            map.insert(key.to_string(), 1);
        }
    }
}

fn push(s: &mut Session, time: Ms, kind: EventKind, name: &str, detail: String, tool: Option<&str>) {
    s.events.push_back(Arc::new(ActivityEvent { time, kind, name: name.into(), detail: detail.into(), tool: tool.map(Into::into) }));
}

fn assistant(s: &mut Session, msg: &Message, t: Ms) {
    if let Some(m) = msg.model.get().filter(|m| !m.is_empty() && *m != "<synthetic>") {
        if s.model.as_deref() != Some(m) {
            s.model = Some(m.into());
        }
    }
    if let (Some(id), Some(raw)) = (msg.id.get(), msg.usage.filter(|u| u.get().starts_with('{'))) {
        count_tokens(s, id, part(Some(raw)), t);
    }
    let Content::Blocks(blocks) = msg.content() else { return };
    for b in &blocks {
        match b.kind.get() {
            Some("tool_use") => tool_use(s, b, t),
            Some("text") => {
                if let Some(tx) = b.text.filled() {
                    push(s, t, EventKind::Reply, "Reply", one_line(tx, 200), None);
                }
            }
            _ => {}
        }
    }
}

fn count_tokens(s: &mut Session, id: &str, u: Tokens, t: Ms) {
    let (input, output) = (num(&u.input_tokens), num(&u.output_tokens));
    let (cache_read, cache_write) = (num(&u.cache_read_input_tokens), num(&u.cache_creation_input_tokens));
    if let Some((_, seen)) = s.recent_messages.iter_mut().rev().find(|(m, _)| m == id) {
        // later streaming chunks of the same message carry the final output count
        if output > *seen {
            let more = output - *seen;
            *seen = output;
            s.output += more;
            if let Some(last) = Arc::make_mut(&mut s.usages).last_mut() {
                last.output += more;
            }
        }
        return;
    }
    s.recent_messages.push_back((id.to_string(), output));
    if s.recent_messages.len() > MAX_RECENT {
        s.recent_messages.pop_front();
    }
    let record = Usage { time: t, model: s.model.clone(), project: s.cwd.clone(), input, output, cache_read, cache_write };
    Arc::make_mut(&mut s.usages).push(record);
    s.input += input;
    s.output += output;
    s.cache_read += cache_read;
    s.cache_write += cache_write;
    s.calls += 1;
    s.last_context = input + cache_read + cache_write;
}

fn tool_use(s: &mut Session, b: &Block, t: Ms) {
    let name = b.name.get().unwrap_or("?");
    let input = b.input();
    s.tool_calls += 1;
    inc(&mut s.tools, name);
    if let Some(srv) = tools::mcp_server(name) {
        inc(&mut s.mcp, &srv);
    }
    match name {
        "Skill" => {
            if let Some(k) = input.skill.get().or(input.command.get()) {
                inc(&mut s.skills, k);
            }
        }
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => {
            if let Some(f) = input.file_path.get().or(input.notebook_path.get()) {
                inc(&mut s.files_changed, f);
            }
        }
        _ => {}
    }
    push(s, t, EventKind::Tool, &tools::label(name), input.detail(name), Some(name));
}

fn user(s: &mut Session, msg: &Message, t: Ms) {
    match msg.content() {
        Content::Text(tx) => prompt(s, &tx, t),
        Content::Blocks(blocks) => {
            for b in &blocks {
                match b.kind.get() {
                    Some("text") => prompt(s, b.text.get().unwrap_or(""), t),
                    Some("tool_result") if b.is_error.get() == Some("true") => {
                        s.errors += 1;
                        let why = b.result_text().unwrap_or_default();
                        push(s, t, EventKind::Error, "Tool error", one_line(&why, 200), None);
                    }
                    _ => {}
                }
            }
        }
        Content::None => {}
    }
}

fn prompt(s: &mut Session, text: &str, t: Ms) {
    let tt = text.trim_start();
    // wrappers that Claude Code adds for commands, reminders and interruptions
    if tt.is_empty() || tt.starts_with('<') || tt.starts_with("[Request interrupted") {
        return;
    }
    s.prompts += 1;
    if s.first_prompt.is_none() {
        s.first_prompt = Some(one_line(tt, 80));
    }
    if s.is_subagent && s.agent_description.is_none() {
        s.agent_description = Some(one_line(tt, 120));
    }
    push(s, t, EventKind::Prompt, "You", one_line(tt, 200), None);
}

fn attachment(s: &mut Session, a: Attachment) {
    match a.kind.get() {
        Some("skill_listing") => {
            let names: Vec<String> = a
                .content
                .get()
                .unwrap_or("")
                .lines()
                .filter_map(|l| l.strip_prefix("- "))
                .map(|l| l.split_once(": ").map_or(l, |(n, _)| n))
                .filter(|n| n.len() < 80)
                .map(|n| n.trim().to_string())
                .collect();
            if !names.is_empty() {
                s.skill_list = Arc::new(names);
            }
        }
        Some("model") => {
            if let Some(n) = part::<Identity>(a.identity).marketing_name.0 {
                s.model_name = Some(n);
            }
        }
        _ => {}
    }
}
