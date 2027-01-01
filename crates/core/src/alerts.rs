//! Turns session state into alerts. Each alert fires once until its condition clears.

use crate::config::Config;
use crate::models::{EventKind, SessionState};
use crate::store::Snapshot;
use crate::text::{percent, tokens};
use crate::time;
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq)]
pub struct Alert {
    pub title: String,
    pub message: String,
    pub urgent: bool,
}

#[derive(Default)]
pub struct AlertEngine {
    active: HashSet<String>,
}

impl AlertEngine {
    /// `title_of` gives the session title to show (it may be hidden).
    pub fn evaluate(&mut self, snap: &Snapshot, cfg: &Config, title_of: impl Fn(&crate::models::Session) -> String) -> Vec<Alert> {
        let mut fired = vec![];
        let mut current = HashSet::new();
        let mut check = |key: String, title: &str, message: String, urgent: bool| {
            if self.active.insert(key.clone()) {
                fired.push(Alert { title: title.into(), message, urgent });
            }
            current.insert(key);
        };

        for s in snap.top.iter().filter(|s| s.is_live()) {
            let pct = s.context_fraction() * 100.0;
            if pct >= cfg.context_alert_percent as f64 {
                let m = format!("\"{}\" is at {} of its context window. Consider /compact or a fresh session.", title_of(s), percent(pct));
                check(format!("ctx:{}", s.id), "Context almost full", m, false);
            }
            if cfg.notify_on_permission && s.state() == SessionState::Needs {
                let h = s.hook.as_ref();
                let m = format!("\"{}\": {}", title_of(s), h.and_then(|h| h.message.as_deref()).unwrap_or("waiting for approval"));
                check(format!("perm:{}:{}", s.id, h.map_or(0, |h| h.updated)), "Claude needs your permission", m, true);
            }
            let failed = s.events.iter().rev().take(10).filter(|e| e.kind == EventKind::Error).count();
            if cfg.notify_on_errors && failed >= 3 {
                let m = format!("\"{}\" hit {failed} tool errors in its last 10 steps.", title_of(s));
                check(format!("err:{}:{}", s.id, s.errors / 3), "Tools keep failing", m, false);
            }
        }

        let limit = cfg.limit_alert_percent;
        if let Some(l) = snap.latest_limits() {
            let windows = [
                ("5h", "5-hour", l.five_hour_used_percent, l.five_hour_resets_at, "%H:%M"),
                ("7d", "weekly", l.weekly_used_percent, l.weekly_resets_at, "%a %H:%M"),
            ];
            for (key, name, used, resets, format) in windows {
                let Some(used) = used.filter(|u| *u >= limit as f64) else { continue };
                let when = resets.map_or(String::new(), |r| format!(" Resets {}.", time::format(r, format)));
                check(
                    format!("{key}:{}", resets.unwrap_or(0)),
                    &format!("Near your {name} limit"),
                    format!("{} used.{when}", percent(used)),
                    false,
                );
            }
        } else if cfg.five_hour_token_budget > 0 {
            let budget = cfg.five_hour_token_budget;
            let from = time::now() - 5 * time::HOUR;
            let used: i64 = snap.all_usage().filter(|(_, u)| u.time > from).map(|(_, u)| u.billable()).sum();
            if used as i128 * 100 >= budget as i128 * limit as i128 {
                let m = format!("{} of your {} token budget.", tokens(used), tokens(budget));
                check(format!("5hb:{}", time::day_key(time::now())), "Near your 5-hour budget", m, false);
            }
        }
        self.active.retain(|k| current.contains(k) || k.starts_with("perm:") || k.starts_with("err:"));
        fired
    }
}
