//! What Overseer knows about sessions.

use crate::text;
use crate::time::{self, Ms};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EventKind {
    Tool,
    Prompt,
    Reply,
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActivityEvent {
    pub time: Ms,
    pub kind: EventKind,
    pub name: Box<str>,
    pub detail: Box<str>,
    /// The raw tool name, for picking an icon.
    pub tool: Option<Box<str>>,
}

/// Tokens of one model call. Kept small: there can be hundreds of thousands.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Usage {
    pub time: Ms,
    pub model: Option<Arc<str>>,
    pub project: Option<Arc<str>>,
    pub input: i64,
    pub output: i64,
    pub cache_read: i64,
    pub cache_write: i64,
}

impl Usage {
    /// Everything except re-read cache: what plan limits roughly follow.
    pub fn billable(&self) -> i64 {
        self.input + self.output + self.cache_write
    }
}

/// Values reported by Claude Code's status line (exact, when Overseer's status line is installed).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StatusSnapshot {
    pub updated: Ms,
    pub model_id: Option<String>,
    pub model_name: Option<String>,
    pub cost_usd: Option<f64>,
    pub context_used_percent: Option<f64>,
    pub context_window_size: Option<i64>,
    pub five_hour_used_percent: Option<f64>,
    pub five_hour_resets_at: Option<Ms>,
    pub weekly_used_percent: Option<f64>,
    pub weekly_resets_at: Option<Ms>,
}

/// Latest state reported by Overseer's hooks for one session.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LiveState {
    pub updated: Ms,
    pub running_tool: Option<String>,
    pub running_detail: Option<String>,
    pub waiting_for_permission: bool,
    pub message: Option<String>,
}

/// The status of a session process that is open right now (from ~/.claude/sessions).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LiveProcess {
    pub pid: u32,
    pub status: Option<String>,
    pub name: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionState {
    Working,
    Needs,
    Idle,
    Active,
    Ended,
}

impl SessionState {
    pub fn text(self) -> &'static str {
        match self {
            Self::Working => "Working",
            Self::Needs => "Needs you",
            Self::Idle => "Your turn",
            Self::Active | Self::Ended => "Done",
        }
    }
    pub fn is_done(self) -> bool {
        matches!(self, Self::Active | Self::Ended)
    }
    /// Sort order: what needs you first.
    pub fn rank(self) -> u8 {
        match self {
            Self::Needs => 0,
            Self::Working => 1,
            Self::Idle => 2,
            _ => 3,
        }
    }
}

/// One transcript. Cheap to clone: the long lists are shared until they change.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub id: Arc<str>,
    pub file: PathBuf,
    pub parent: Option<Arc<str>>,
    pub is_subagent: bool,
    pub agent_description: Option<String>,

    pub custom_title: Option<String>,
    pub first_prompt: Option<String>,
    pub cwd: Option<Arc<str>>,
    pub model: Option<Arc<str>>,
    pub model_name: Option<String>,
    pub version: Option<String>,
    pub entrypoint: Option<String>,
    pub permission_mode: Option<String>,

    /// How many bytes of the transcript have been read.
    pub offset: u64,
    pub first: Ms,
    pub last: Ms,

    pub input: i64,
    pub output: i64,
    pub cache_read: i64,
    pub cache_write: i64,
    pub last_context: i64,
    pub calls: u32,
    pub prompts: u32,
    pub errors: u32,
    pub tool_calls: u32,

    pub tools: IndexMap<String, u32>,
    pub skills: IndexMap<String, u32>,
    pub mcp: IndexMap<String, u32>,
    pub files_changed: IndexMap<String, u32>,
    #[serde(with = "compact_usages")]
    pub usages: Arc<Vec<Usage>>,
    pub events: VecDeque<Arc<ActivityEvent>>,
    pub skill_list: Arc<Vec<String>>,
    /// message id → output tokens of the last few messages (streaming chunks repeat their usage).
    pub recent_messages: VecDeque<(String, i64)>,

    #[serde(skip)]
    pub live: Option<LiveProcess>,
    #[serde(skip)]
    pub hook: Option<LiveState>,
    #[serde(skip)]
    pub status: Option<StatusSnapshot>,
}

impl Session {
    pub fn new(file: &Path, parent: Option<Arc<str>>) -> Self {
        let id = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        Self { id: id.into(), file: file.to_path_buf(), is_subagent: parent.is_some(), parent, ..Default::default() }
    }

    /// The session tokens are counted for: a subagent's belong to the session that started it.
    pub fn owner(&self) -> &Arc<str> {
        self.parent.as_ref().unwrap_or(&self.id)
    }

    pub fn total_tokens(&self) -> i64 {
        self.input + self.output + self.cache_read + self.cache_write
    }

    pub fn title(&self) -> &str {
        let live = self.live.as_ref().and_then(|l| l.name.as_deref());
        [live, self.custom_title.as_deref(), self.first_prompt.as_deref()]
            .into_iter()
            .flatten()
            .find(|t| !t.trim().is_empty())
            .unwrap_or(&self.id)
    }

    /// Exact from the status line when available, otherwise inferred.
    pub fn context_window(&self) -> i64 {
        if let Some(n) = self.exact_context_window() {
            return n;
        }
        if self.model.as_deref().is_some_and(|m| m.contains("[1m]")) || self.last_context > 200_000 {
            1_000_000
        } else {
            200_000
        }
    }

    pub fn exact_context_window(&self) -> Option<i64> {
        self.status.as_ref().and_then(|s| s.context_window_size).filter(|n| *n > 0)
    }

    /// 0..1 (can pass 1 when the window was guessed too small)
    pub fn context_fraction(&self) -> f64 {
        match self.status.as_ref().and_then(|s| s.context_used_percent) {
            Some(p) => p / 100.0,
            None => self.last_context as f64 / self.context_window() as f64,
        }
    }

    pub fn pretty_model(&self) -> String {
        self.status
            .as_ref()
            .and_then(|s| s.model_name.clone())
            .or_else(|| self.model_name.clone())
            .unwrap_or_else(|| text::pretty_model(self.model.as_deref()))
    }

    pub fn is_live(&self) -> bool {
        self.live.is_some()
    }

    pub fn state(&self) -> SessionState {
        match &self.live {
            Some(_) if self.hook.as_ref().is_some_and(|h| h.waiting_for_permission && h.updated > self.last - 1000) => SessionState::Needs,
            Some(l) if l.status.as_deref() == Some("busy") => SessionState::Working,
            Some(_) => SessionState::Idle,
            None if self.last > time::now() - 2 * time::MIN => SessionState::Active,
            None => SessionState::Ended,
        }
    }

    pub fn last_tool(&self) -> Option<&ActivityEvent> {
        self.events.iter().rev().find(|e| e.kind == EventKind::Tool).map(|e| &**e)
    }

    /// The tool a hook said is running, if it said so recently.
    pub fn running(&self) -> Option<(&str, Option<&str>)> {
        let h = self.hook.as_ref().filter(|h| h.updated > time::now() - 10 * time::MIN)?;
        Some((h.running_tool.as_deref()?, h.running_detail.as_deref()))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SkillInfo {
    pub name: String,
    pub description: Option<String>,
    pub personal: bool,
}

/// An agent or slash command file.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MarkdownItem {
    pub name: String,
    pub description: Option<String>,
    pub file: PathBuf,
}

/// Usage records in the index file: names once, then plain rows of numbers.
mod compact_usages {
    use super::Usage;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::sync::Arc;

    #[derive(Serialize, Deserialize, Default)]
    struct Table {
        names: Vec<Arc<str>>,
        rows: Vec<(i64, i32, i32, i64, i64, i64, i64)>,
    }

    impl Table {
        fn index(&mut self, name: &Option<Arc<str>>) -> i32 {
            let Some(name) = name else { return -1 };
            let at = self.names.iter().position(|n| n == name).unwrap_or_else(|| {
                self.names.push(name.clone());
                self.names.len() - 1
            });
            at as i32
        }
    }

    pub fn serialize<S: Serializer>(list: &Arc<Vec<Usage>>, s: S) -> Result<S::Ok, S::Error> {
        let mut t = Table::default();
        for u in list.iter() {
            let (model, project) = (t.index(&u.model), t.index(&u.project));
            t.rows.push((u.time, model, project, u.input, u.output, u.cache_read, u.cache_write));
        }
        t.serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Arc<Vec<Usage>>, D::Error> {
        let t = Table::deserialize(d)?;
        let name = |i: i32| usize::try_from(i).ok().and_then(|i| t.names.get(i).cloned());
        let rows = t.rows.iter().map(|&(time, model, project, input, output, cache_read, cache_write)| Usage {
            time,
            model: name(model),
            project: name(project),
            input,
            output,
            cache_read,
            cache_write,
        });
        Ok(Arc::new(rows.collect()))
    }
}
