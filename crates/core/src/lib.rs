//! Overseer's logic, with no window code: reading Claude Code's sessions, editing its settings,
//! hooks and status line, permission prompts, reports, alerts, search and updates.

pub mod alerts;
pub mod claude_cli;
pub mod claude_files;
pub mod config;
pub mod conversation;
pub mod demo;
pub mod history;
pub mod integration;
pub mod models;
pub mod paths;
pub mod permissions;
pub mod redact;
pub mod reports;
pub mod settings;
pub mod store;
pub mod system;
pub mod text;
pub mod time;
pub mod tools;
pub mod transcript;
pub mod updates;

/// The version shown in the app and compared with GitHub's latest release.
pub const VERSION: &str = match option_env!("OVERSEER_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

/// What an action did, in words for the user.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct ActionResult {
    pub ok: bool,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
}

impl ActionResult {
    pub fn good(m: impl Into<String>) -> Self {
        Self { ok: true, message: m.into(), output: None }
    }
    pub fn bad(m: impl Into<String>) -> Self {
        Self { ok: false, message: m.into(), output: None }
    }
    /// Replaces the message of a success; errors keep their own.
    pub fn say(self, m: impl Into<String>) -> Self {
        if self.ok {
            Self { message: m.into(), ..self }
        } else {
            self
        }
    }
}
