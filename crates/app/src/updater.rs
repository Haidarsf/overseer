//! Settings → Updates: looks on GitHub for a newer release and, where possible, downloads and installs it.

use crate::state::{self, App};
use overseer_core::config::Config;
use overseer_core::updates::{self, Release};
use overseer_core::{system, text, time};
use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Manager};

#[derive(Default)]
pub struct Updates {
    checking: bool,
    /// 0 to 1 while downloading.
    progress: Option<f64>,
    status: String,
    release: Option<Release>,
    cancel: Arc<AtomicBool>,
}

impl Updates {
    fn busy(&self) -> bool {
        self.checking || self.progress.is_some()
    }

    pub fn view(&self, cfg: &Config) -> Value {
        let installer = self.release.as_ref().and_then(|r| updates::installer(r, std::env::consts::ARCH));
        let here = updates::can_install_itself(&updates::app_dir());
        json!({
            "current": updates::version_text(updates::current()),
            "lastChecked": last_check(cfg).map_or("Not checked yet".into(), |t| format!("Last checked {}", text::ago(t))),
            "busy": self.busy(),
            "progress": self.progress,
            "status": self.status,
            "version": self.release.as_ref().map(|r| updates::version_text(r.version)),
            "notes": self.release.as_ref().map(|r| updates::plain_notes(&r.notes)),
            "installSize": installer.filter(|_| here).map(|i| format!("{:.0} MB", i.size as f64 / 1_048_576.0)),
        })
    }
}

fn last_check(cfg: &Config) -> Option<time::Ms> {
    cfg.last_update_check.as_deref().map(time::parse).filter(|t| *t > 0)
}

fn change(app: &AppHandle, f: impl FnOnce(&mut Updates)) {
    f(&mut state::lock(&app.state::<App>().updates));
    state::refresh(app);
}

/// Checks quietly when the daily check is on and the last one was over a day ago.
pub fn check_if_due(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(20));
        let cfg = app.state::<App>().config();
        if cfg.check_for_updates && last_check(&cfg).is_none_or(|t| time::now() - t > 23 * time::HOUR) {
            check(&app, true);
        }
    });
}

/// `quiet`: only speak up when there is something new.
pub fn check(app: &AppHandle, quiet: bool) {
    let state = app.state::<App>();
    {
        let mut u = state::lock(&state.updates);
        if u.busy() {
            return;
        }
        u.checking = true;
        u.status = "Checking GitHub for a newer version…".into();
    }
    state::refresh(app);
    let found = updates::latest(&updates::Http::default());
    if found.is_ok() {
        state.change_config(|c| c.last_update_check = Some(time::to_iso_utc(time::now())));
    }
    let now = updates::version_text(updates::current());
    let (status, release, toast) = match found {
        Err(e) => {
            let status = format!("Couldn't check for updates: {e}");
            (status.clone(), None, (!quiet).then_some((false, status)))
        }
        Ok(Some(r)) if r.version > updates::current() => {
            let v = updates::version_text(r.version);
            state::toast_link(app, format!("Overseer {v} is available."), "updates");
            (format!("Version {v} is available. You have {now}."), Some(r), None)
        }
        Ok(_) => ("You're up to date.".into(), None, (!quiet).then(|| (true, format!("Overseer is up to date ({now}).")))),
    };
    change(app, |u| {
        u.checking = false;
        u.status = status;
        u.release = release;
    });
    if let Some((ok, message)) = toast {
        state::toast(app, ok, message);
    }
}

/// Downloads and starts the installer, then closes Overseer so its files can be replaced.
/// A copy that didn't come from the installer opens the download page instead.
pub fn install(app: &AppHandle) {
    let state = app.state::<App>();
    let (release, cancel) = {
        let mut u = state::lock(&state.updates);
        if u.busy() {
            return;
        }
        let Some(r) = u.release.clone() else { return };
        u.cancel.store(false, Ordering::Relaxed);
        if updates::can_install_itself(&updates::app_dir()) && updates::installer(&r, std::env::consts::ARCH).is_some() {
            u.progress = Some(0.0);
            u.status = "Downloading…".into();
        }
        (r, u.cancel.clone())
    };
    let asset = updates::installer(&release, std::env::consts::ARCH);
    let Some(asset) = asset.filter(|_| updates::can_install_itself(&updates::app_dir())) else {
        system::open(&release.page);
        return;
    };
    state::refresh(app);

    let dir = std::env::temp_dir().join("overseer-update");
    let mut shown = 0;
    let file = updates::download(&updates::Http::default(), &release, asset, &dir, |p| {
        let percent = (p * 100.0) as u32;
        if percent != shown {
            shown = percent;
            change(app, |u| {
                u.progress = Some(p);
                u.status = format!("Downloading… {percent}%");
            });
        }
        !cancel.load(Ordering::Relaxed)
    });
    let result = match file {
        Ok(None) => Ok("Download cancelled."),
        Ok(Some(f)) => start_installer(&f).map(|_| "Checksum verified. Installing…"),
        Err(e) => Err(e),
    };
    let installing = matches!(result, Ok(s) if s.starts_with("Checksum"));
    let status = result.map(String::from).unwrap_or_else(|e| {
        let status = format!("Couldn't install the update: {e}");
        state::toast(app, false, status.clone());
        status
    });
    change(app, |u| {
        u.progress = None;
        u.status = status;
    });
    if installing {
        state::quit(app);
    }
}

fn start_installer(file: &Path) -> Result<(), String> {
    Command::new(file)
        .args(updates::installer_args(&updates::app_dir()))
        .spawn()
        .map(|_| ())
        .map_err(|_| "the installer didn't start (it may have been blocked).".into())
}

pub fn cancel(app: &AppHandle) {
    state::lock(&app.state::<App>().updates).cancel.store(true, Ordering::Relaxed);
}
