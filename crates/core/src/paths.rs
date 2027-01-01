//! Where Claude Code and Overseer keep their files.

use std::path::{Path, PathBuf};

pub fn home() -> PathBuf {
    std::env::home_dir().unwrap_or_else(|| PathBuf::from("."))
}

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.to_string_lossy().trim().is_empty()).map(PathBuf::from)
}

/// Claude Code's config folder: $CLAUDE_CONFIG_DIR or ~/.claude.
pub fn claude_dir() -> PathBuf {
    env_dir("CLAUDE_CONFIG_DIR").filter(|d| d.is_dir()).unwrap_or_else(|| home().join(".claude"))
}

pub fn projects_dir() -> PathBuf {
    claude_dir().join("projects")
}
pub fn live_sessions_dir() -> PathBuf {
    claude_dir().join("sessions")
}
pub fn skills_dir() -> PathBuf {
    claude_dir().join("skills")
}
pub fn agents_dir() -> PathBuf {
    claude_dir().join("agents")
}
pub fn commands_dir() -> PathBuf {
    claude_dir().join("commands")
}
pub fn settings_file() -> PathBuf {
    claude_dir().join("settings.json")
}
pub fn user_memory_file() -> PathBuf {
    claude_dir().join("CLAUDE.md")
}

/// Overseer's own folder: $OVERSEER_HOME or ~/.overseer.
pub fn overseer_dir() -> PathBuf {
    ensure(env_dir("OVERSEER_HOME").unwrap_or_else(|| home().join(".overseer")))
}

fn ensure(d: PathBuf) -> PathBuf {
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn events_dir() -> PathBuf {
    ensure(overseer_dir().join("events"))
}
pub fn status_line_dir() -> PathBuf {
    ensure(overseer_dir().join("statusline"))
}
pub fn cache_dir() -> PathBuf {
    ensure(overseer_dir().join("cache"))
}
pub fn trash_dir() -> PathBuf {
    ensure(overseer_dir().join("trash"))
}
pub fn pending_dir() -> PathBuf {
    ensure(overseer_dir().join("pending"))
}
pub fn answers_dir() -> PathBuf {
    ensure(overseer_dir().join("answers"))
}
/// Extension panels: one folder each. See docs/EXTENSIONS.md.
pub fn extensions_dir() -> PathBuf {
    ensure(overseer_dir().join("extensions"))
}
pub fn alive_file() -> PathBuf {
    overseer_dir().join("app.alive")
}
pub fn config_file() -> PathBuf {
    overseer_dir().join("config.json")
}
pub fn presets_file() -> PathBuf {
    overseer_dir().join("presets.json")
}
pub fn prices_file() -> PathBuf {
    overseer_dir().join("prices.json")
}

/// Shortens a path for display: C:\…\last-folder.
pub fn short(p: &str, max: usize) -> String {
    if p.chars().count() <= max {
        return p.to_string();
    }
    let parts: Vec<&str> = p.split(['\\', '/']).collect();
    let sep = std::path::MAIN_SEPARATOR;
    if parts.len() > 2 {
        format!("{}{sep}…{sep}{}", parts[0], parts[parts.len() - 1])
    } else {
        p.chars().take(max - 1).collect::<String>() + "…"
    }
}

/// The last part of a path written with either separator.
pub fn folder_name(p: &str) -> &str {
    let t = p.trim_end_matches(['/', '\\']);
    t.rfind(['/', '\\']).map_or(t, |i| &t[i + 1..])
}

/// True for a session id that can safely be a file name.
pub fn safe_file_name(s: &str) -> bool {
    !s.is_empty() && s.len() < 200 && !s.chars().any(|c| c.is_control() || "<>:\"/\\|?*".contains(c)) && s != "." && s != ".."
}

/// Writes through a temporary file, so a reader never sees half a file.
pub fn write_atomic(path: &Path, bytes: impl AsRef<[u8]>, tmp_suffix: &str) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(tmp_suffix);
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Errors Overseer recovered from, for bug reports: ~/.overseer/errors.log (kept under 1 MB).
pub mod error_log {
    use std::io::Write;
    use std::path::PathBuf;
    use std::sync::Mutex;

    static GATE: Mutex<()> = Mutex::new(());

    pub fn file() -> PathBuf {
        super::overseer_dir().join("errors.log")
    }

    pub fn write(error: &str, place: &str) {
        let _gate = GATE.lock();
        let f = file();
        if std::fs::metadata(&f).is_ok_and(|m| m.len() > 1_000_000) {
            let _ = std::fs::remove_file(&f);
        }
        if let Ok(mut out) = std::fs::OpenOptions::new().create(true).append(true).open(&f) {
            let when = crate::time::format(crate::time::now(), "%Y-%m-%d %H:%M:%S");
            let _ = write!(out, "{when} Overseer {} {place}\n{error}\n\n", crate::VERSION);
        }
    }
}
