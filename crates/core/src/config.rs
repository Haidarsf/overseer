//! Overseer's own files: settings (config.json), presets (presets.json) and prices (prices.json).

use crate::models::Usage;
use crate::{paths, settings, ActionResult};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::path::Path;

fn load<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
}

fn save<T: Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    paths::write_atomic(path, serde_json::to_string_pretty(value)?, ".tmp")
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Config {
    pub notify_on_finish: bool,
    pub notify_on_permission: bool,
    pub notify_on_errors: bool,
    pub context_alert_percent: i64,
    pub limit_alert_percent: i64,
    /// Your own token budget for 5 hours, used when the status line isn't available (0 = off).
    pub five_hour_token_budget: i64,
    pub weekly_token_budget: i64,
    pub redact: bool,
    pub close_to_tray: bool,
    pub start_minimized: bool,
    /// system, light or dark
    pub theme: String,
    /// How long a permission prompt waits for an answer in Overseer before Claude Code asks in the terminal.
    pub permission_wait_seconds: u64,
    /// Which plan window the usage dial shows: "5h" or "week".
    pub usage_window: String,
    pub hide_done: bool,
    /// Ask GitHub once a day whether a newer Overseer is out.
    pub check_for_updates: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_update_check: Option<String>,
    /// Show the panels in ~/.overseer/extensions.
    pub load_extensions: bool,
    /// Settings from a newer version, kept as they are.
    #[serde(flatten)]
    pub other: serde_json::Map<String, serde_json::Value>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            notify_on_finish: true,
            notify_on_permission: true,
            notify_on_errors: true,
            context_alert_percent: 85,
            limit_alert_percent: 80,
            five_hour_token_budget: 0,
            weekly_token_budget: 0,
            redact: false,
            close_to_tray: true,
            start_minimized: false,
            theme: "system".into(),
            permission_wait_seconds: 60,
            usage_window: "5h".into(),
            hide_done: false,
            check_for_updates: false,
            last_update_check: None,
            load_extensions: false,
            other: Default::default(),
        }
    }
}

impl Config {
    pub fn load() -> Self {
        load(&paths::config_file()).unwrap_or_default()
    }
    pub fn save(&self) {
        if let Err(e) = save(&paths::config_file(), self) {
            paths::error_log::write(&e.to_string(), "saving config.json");
        }
    }
    pub fn permission_wait(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.permission_wait_seconds.clamp(10, 600))
    }
}

// ---------- presets ----------

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Preset {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

impl Preset {
    fn new(name: &str, model: &str, effort: &str, mode: Option<&str>, description: &str) -> Self {
        let some = |s: &str| Some(s.to_string());
        Self {
            name: name.into(),
            model: some(model),
            effort: some(effort),
            permission_mode: mode.map(Into::into),
            description: some(description),
        }
    }

    pub fn args(&self) -> Vec<String> {
        crate::claude_cli::session_args(self.model.as_deref(), self.effort.as_deref(), self.permission_mode.as_deref())
    }

    /// Makes the preset the default for new sessions.
    pub fn apply_as_default(&self) -> ActionResult {
        for (value, path) in
            [(&self.model, &["model"][..]), (&self.effort, &["effortLevel"]), (&self.permission_mode, &["permissions", "defaultMode"])]
        {
            let r = settings::set_str(value.as_deref(), path);
            if !r.ok {
                return r;
            }
        }
        ActionResult::good(format!("\"{}\" is now the default for new sessions. Per-model effort settings still take priority.", self.name))
    }
}

pub fn load_presets() -> Vec<Preset> {
    load(&paths::presets_file()).unwrap_or_else(|| {
        vec![
            Preset::new("Quick & cheap", "haiku", "low", None, "Small edits, questions, lookups"),
            Preset::new("Everyday", "sonnet", "medium", None, "Most coding work"),
            Preset::new("Deep work", "opus", "high", Some("plan"), "Hard problems: plans first, then builds"),
            Preset::new("Maximum", "fable", "xhigh", None, "The most capable model for the hardest tasks"),
        ]
    })
}

/// Writes the presets in use to presets.json, so there is a file to edit.
pub fn save_presets() {
    let _ = save(&paths::presets_file(), &load_presets());
}

// ---------- prices ----------

/// US dollars per million tokens, for model ids that start with `matches`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct ModelPrice {
    #[serde(rename = "Match")]
    pub matches: String,
    pub input: f64,
    pub output: f64,
    pub cache_write: f64,
    pub cache_read: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct PriceTable {
    pub note: String,
    pub models: Vec<ModelPrice>,
}

impl Default for PriceTable {
    fn default() -> Self {
        // cache write = 1.25 × input (5-minute cache); cache read as published where known, else 0.1 × input
        let p = |m: &str, input: f64, output: f64, read: Option<f64>| ModelPrice {
            matches: m.into(),
            input,
            output,
            cache_write: round4(input * 1.25),
            cache_read: read.unwrap_or(round4(input * 0.1)),
        };
        fn round4(v: f64) -> f64 {
            (v * 10_000.0).round() / 10_000.0
        }
        Self {
            note: "USD per million tokens, Anthropic API list prices as of 2026-11. Edit freely; check anthropic.com/pricing. \
                   Subscription plans are not billed per token, so treat costs as 'API-equivalent'."
                .into(),
            models: vec![
                p("claude-fable-5-2", 8.0, 40.0, Some(0.20)),
                p("claude-fable-5-1", 10.0, 50.0, None),
                p("claude-fable-5", 10.0, 50.0, None),
                p("claude-opus-5-5", 4.0, 20.0, Some(0.20)),
                p("claude-opus-5", 5.0, 25.0, None),
                p("claude-opus-4-8", 5.0, 25.0, None),
                p("claude-opus-4-7", 5.0, 25.0, None),
                p("claude-opus-4-6", 5.0, 25.0, None),
                p("claude-sonnet-5-5", 2.0, 10.0, Some(0.10)),
                p("claude-sonnet-5", 2.0, 10.0, None),
                p("claude-sonnet-4-6", 3.0, 15.0, None),
                p("claude-haiku-5-5", 0.10, 0.50, None),
                p("claude-haiku-4-5", 1.0, 5.0, None),
            ],
        }
    }
}

impl PriceTable {
    /// Reads prices.json, writing the defaults first when there is none.
    pub fn load() -> Self {
        let file = paths::prices_file();
        load(&file).unwrap_or_else(|| {
            let d = Self::default();
            if !file.exists() {
                let _ = save(&file, &d);
            }
            d
        })
    }

    pub fn find(&self, model: &str) -> Option<&ModelPrice> {
        let m = model.replace("[1m]", "").to_lowercase();
        self.models.iter().filter(|p| m.starts_with(&p.matches.to_lowercase())).max_by_key(|p| p.matches.len())
    }

    pub fn cost(&self, u: &Usage) -> f64 {
        u.model.as_deref().and_then(|m| self.find(m)).map_or(0.0, |p| p.cost(u))
    }

    /// Total cost of many records; looks each model up once.
    pub fn total<'a>(&self, usages: impl IntoIterator<Item = &'a Usage>) -> f64 {
        let mut costs = Costs::new(self);
        usages.into_iter().map(|u| costs.of(u)).sum()
    }
}

impl ModelPrice {
    fn cost(&self, u: &Usage) -> f64 {
        (u.input as f64 * self.input
            + u.output as f64 * self.output
            + u.cache_write as f64 * self.cache_write
            + u.cache_read as f64 * self.cache_read)
            / 1_000_000.0
    }
}

/// Prices records, remembering the last model: calls come in long runs of the same one.
pub struct Costs<'a> {
    table: &'a PriceTable,
    last: Option<(std::sync::Arc<str>, Option<&'a ModelPrice>)>,
}

impl<'a> Costs<'a> {
    pub fn new(table: &'a PriceTable) -> Self {
        Self { table, last: None }
    }
    pub fn of(&mut self, u: &Usage) -> f64 {
        let Some(model) = &u.model else { return 0.0 };
        if self.last.as_ref().is_none_or(|(m, _)| m != model) {
            self.last = Some((model.clone(), self.table.find(model)));
        }
        self.last.as_ref().and_then(|(_, p)| *p).map_or(0.0, |p| p.cost(u))
    }
}
