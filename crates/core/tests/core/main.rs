//! Tests of the core, in one program so they link once.

mod hooks;
mod parsing;
mod reports;
mod settings;
mod store;
mod updates;

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

static ENVIRONMENT: Mutex<()> = Mutex::new(());

/// Empty Claude and Overseer folders for one test. Environment variables belong to the whole program,
/// so tests that need their own folders take turns.
pub struct Folders {
    dir: tempfile::TempDir,
    _turn: MutexGuard<'static, ()>,
}

#[allow(clippy::new_without_default)] // taking a turn is not a default value
impl Folders {
    pub fn new() -> Self {
        let turn = ENVIRONMENT.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        for (var, name) in [("CLAUDE_CONFIG_DIR", "claude"), ("OVERSEER_HOME", "overseer")] {
            std::fs::create_dir(dir.path().join(name)).unwrap();
            std::env::set_var(var, dir.path().join(name));
        }
        Self { dir, _turn: turn }
    }
    pub fn claude(&self) -> PathBuf {
        self.dir.path().join("claude")
    }
    pub fn overseer(&self) -> PathBuf {
        self.dir.path().join("overseer")
    }
    pub fn settings(&self, text: &str) -> PathBuf {
        let f = self.claude().join("settings.json");
        std::fs::write(&f, text).unwrap();
        f
    }
}

pub fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/core/fixtures/session.jsonl")
}

pub fn text(f: impl AsRef<Path>) -> String {
    std::fs::read_to_string(f).unwrap()
}

pub fn json(f: impl AsRef<Path>) -> serde_json::Value {
    serde_json::from_str(&text(f)).unwrap()
}
