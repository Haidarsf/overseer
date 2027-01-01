//! "Hide private info": for screenshots and screen sharing.

use regex::{Captures, Regex};
use std::sync::LazyLock;

static WIN_PATH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"[A-Za-z]:\\[^\s"'<>|]*"#).unwrap());
static UNIX_PATH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(^|[^\w.])(/(?:Users|home|var|opt|mnt|tmp|private)/[^\s"'<>|]*)"#).unwrap());
static EMAIL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\w.+-]+@[\w-]+\.[\w.-]+").unwrap());

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Redactor {
    pub enabled: bool,
}

impl Redactor {
    /// Paths become …/last-name, emails are masked.
    pub fn text(self, s: &str) -> String {
        if !self.enabled || s.is_empty() {
            return s.to_string();
        }
        let s = WIN_PATH.replace_all(s, |m: &Captures| format!("…\\{}", crate::paths::folder_name(&m[0])));
        let s = UNIX_PATH.replace_all(&s, |m: &Captures| format!("{}…/{}", &m[1], crate::paths::folder_name(&m[2])));
        EMAIL.replace_all(&s, "•••@•••").into_owned()
    }

    /// Your own prompts are hidden entirely.
    pub fn prompt(self, s: &str) -> String {
        if self.enabled {
            "••••••••".into()
        } else {
            s.to_string()
        }
    }

    /// Session titles usually are your first prompt, so they become "Session 3f2a".
    pub fn title(self, title: &str, id: &str) -> String {
        if !self.enabled {
            return title.to_string();
        }
        // four stable hex digits, so hidden sessions can still be told apart
        let h = id.encode_utf16().fold(2_166_136_261u32, |h, c| (h ^ c as u32).wrapping_mul(16_777_619));
        format!("Session {:04x}", h & 0xFFFF)
    }

    /// Project and folder names, commands and other short private strings.
    pub fn name(self, s: &str) -> String {
        if self.enabled && !s.is_empty() {
            "••••".into()
        } else {
            s.to_string()
        }
    }
}
