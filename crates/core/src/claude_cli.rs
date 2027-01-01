//! Runs the official `claude` command. Arguments are passed as a list, so nothing is interpreted by a shell.

use crate::{paths, system, ActionResult};
use serde_json::Value;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const NOT_FOUND: &str = "Couldn't find the claude command-line tool. Install Claude Code first.";

pub fn find() -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) { &["claude.exe", "claude.cmd"] } else { &["claude"] };
    let mut dirs = vec![paths::home().join(".local").join("bin"), paths::home().join(".claude").join("local")];
    if !cfg!(windows) {
        // apps started from the desktop don't get the shell's PATH
        dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"].map(PathBuf::from));
    }
    dirs.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()));
    dirs.iter().flat_map(|d| names.iter().map(move |n| d.join(n))).find(|p| p.is_file())
}

pub fn run(args: &[&str], timeout: Duration) -> ActionResult {
    let Some(exe) = find() else { return ActionResult::bad(NOT_FOUND) };
    let mut cmd = Command::new(exe);
    cmd.args(args).current_dir(paths::home()).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = match system::hidden(&mut cmd).spawn() {
        Ok(c) => c,
        Err(e) => return ActionResult::bad(e.to_string()),
    };
    // read both streams while it runs, or a full pipe would block it
    let reader = |stream: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut bytes = vec![];
            if let Some(mut s) = stream {
                let _ = s.read_to_end(&mut bytes);
            }
            String::from_utf8_lossy(&bytes).into_owned()
        })
    };
    let out = reader(child.stdout.take().map(|s| Box::new(s) as _));
    let err = reader(child.stderr.take().map(|s| Box::new(s) as _));
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() < timeout => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                system::kill_tree(child.id());
                let _ = child.wait();
                return ActionResult::bad(format!("claude {} timed out", args.join(" ")));
            }
        }
    };
    let output = out.join().unwrap_or_default() + &err.join().unwrap_or_default();
    let message = if status.success() {
        "Done".to_string()
    } else {
        output.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("failed").chars().take(220).collect()
    };
    ActionResult { ok: status.success(), message, output: Some(output) }
}

// ---------- plugins ----------

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize)]
pub struct Plugin {
    pub id: String,
    pub name: String,
    pub description: String,
    pub scope: Option<String>,
    pub version: Option<String>,
    pub marketplace: Option<String>,
    pub installed: bool,
    pub enabled: bool,
}

pub fn list_plugins() -> Vec<Plugin> {
    let r = run(&["plugin", "list", "--available", "--json"], Duration::from_secs(90));
    r.output.filter(|_| r.ok).map_or(vec![], |o| parse_plugins(&o))
}

pub fn parse_plugins(output: &str) -> Vec<Plugin> {
    let Some(start) = output.find(['{', '[']) else { return vec![] };
    // there can be more output after the JSON
    let Some(Ok(o)) = serde_json::Deserializer::from_str(&output[start..]).into_iter::<Value>().next() else { return vec![] };
    let text = |v: &Value, k: &str| v[k].as_str().map(str::to_string);
    let list = |k: &str| o[k].as_array().cloned().unwrap_or_default();
    let available = list("available");
    let mut rows: Vec<Plugin> = list("installed")
        .iter()
        .map(|i| {
            let id = text(i, "id").unwrap_or_default();
            let known = available.iter().find(|a| a["pluginId"] == id.as_str());
            let (name, marketplace) = id.split_once('@').map_or((id.as_str(), None), |(n, m)| (n, Some(m.to_string())));
            Plugin {
                name: name.to_string(),
                marketplace,
                description: known.and_then(|k| text(k, "description")).unwrap_or_default(),
                scope: text(i, "scope"),
                version: text(i, "version"),
                installed: true,
                enabled: i["enabled"].as_bool().unwrap_or(false),
                id,
            }
        })
        .collect();
    for a in &available {
        let Some(id) = text(a, "pluginId").filter(|id| !rows.iter().any(|r| r.id == *id)) else { continue };
        rows.push(Plugin {
            name: text(a, "name").unwrap_or_else(|| id.clone()),
            description: text(a, "description").unwrap_or_default(),
            marketplace: text(a, "marketplaceName"),
            id,
            ..Default::default()
        });
    }
    rows
}

/// `verb`: enable, disable, install or uninstall.
pub fn plugin(verb: &str, id: &str) -> ActionResult {
    run(&["plugin", verb, id], Duration::from_secs(180))
}

// ---------- MCP servers ----------

pub fn mcp_list() -> ActionResult {
    run(&["mcp", "list"], Duration::from_secs(90))
}

pub fn mcp_remove(name: &str) -> ActionResult {
    run(&["mcp", "remove", name], Duration::from_secs(60))
}

/// Arguments of `claude mcp add` for a command (stdio, with its arguments) or a URL (http, sse).
pub fn mcp_add_args<'a>(name: &'a str, transport: &'a str, scope: &'a str, target: &'a str, extra: &[&'a str]) -> Vec<&'a str> {
    let mut args = vec!["mcp", "add", "--scope", scope];
    if transport == "stdio" {
        args.extend([name, "--"]);
    } else {
        args.extend(["--transport", transport, name]);
    }
    args.push(target);
    args.extend(extra);
    args
}

pub fn mcp_add(name: &str, transport: &str, scope: &str, target: &str, extra: &[&str]) -> ActionResult {
    run(&mcp_add_args(name, transport, scope, target, extra), Duration::from_secs(60))
}

// ---------- sessions ----------

pub fn session_args(model: Option<&str>, effort: Option<&str>, permission_mode: Option<&str>) -> Vec<String> {
    [("--model", model), ("--effort", effort), ("--permission-mode", permission_mode)]
        .into_iter()
        .filter_map(|(flag, v)| v.filter(|v| !v.is_empty()).map(|v| [flag.to_string(), v.to_string()]))
        .flatten()
        .collect()
}

pub fn open_in_desktop(session_id: &str, cwd: Option<&str>) -> ActionResult {
    let Some(exe) = find() else { return ActionResult::bad(NOT_FOUND) };
    let dir = cwd.map(PathBuf::from).filter(|d| d.is_dir()).unwrap_or_else(paths::home);
    let mut cmd = Command::new(exe);
    cmd.args(["--desktop", "--resume", session_id]).current_dir(dir);
    match system::hidden(&mut cmd).spawn() {
        Ok(_) => ActionResult::good("Asked the Claude desktop app to open this session"),
        Err(e) => ActionResult::bad(e.to_string()),
    }
}

/// Opens a new terminal window running claude.
pub fn launch(cwd: Option<&str>, args: &[String]) -> ActionResult {
    let Some(exe) = find() else { return ActionResult::bad(NOT_FOUND) };
    let dir = cwd.map(PathBuf::from).filter(|d| d.is_dir()).unwrap_or_else(paths::home);
    let shown = format!("claude {}", args.join(" ")).trim_end().to_string();
    match terminal(&dir, &exe, args) {
        Ok(name) => ActionResult::good(format!("Opened {name}: {shown}")),
        Err(e) => ActionResult::bad(format!("Couldn't open a terminal: {e}")),
    }
}

#[cfg(windows)]
fn terminal(dir: &Path, exe: &Path, args: &[String]) -> std::io::Result<&'static str> {
    use std::os::windows::process::CommandExt;
    let wt = std::env::var_os("LOCALAPPDATA").map(|d| Path::new(&d).join(r"Microsoft\WindowsApps\wt.exe"));
    if let Some(wt) = wt.filter(|p| p.symlink_metadata().is_ok()) {
        // Windows Terminal treats ; as the start of another command
        let args = args.iter().map(|a| a.replace(';', "\\;"));
        Command::new(wt).arg("-d").arg(dir).arg(exe).args(args).spawn()?;
        return Ok("Windows Terminal");
    }
    const CREATE_NEW_CONSOLE: u32 = 0x10;
    Command::new(exe).args(args).current_dir(dir).creation_flags(CREATE_NEW_CONSOLE).spawn()?;
    Ok("a console window")
}

#[cfg(target_os = "macos")]
fn terminal(dir: &Path, exe: &Path, args: &[String]) -> std::io::Result<&'static str> {
    let script = [
        "on run argv",
        "tell application \"Terminal\" to do script (item 1 of argv)",
        "tell application \"Terminal\" to activate",
        "end run",
    ];
    Command::new("osascript").args(script.iter().flat_map(|l| ["-e", l])).arg(shell_command(dir, exe, args)).spawn()?;
    Ok("Terminal")
}

#[cfg(all(unix, not(target_os = "macos")))]
fn terminal(dir: &Path, exe: &Path, args: &[String]) -> std::io::Result<&'static str> {
    let known: [(&str, &[&str]); 7] = [
        ("x-terminal-emulator", &["-e"]),
        ("gnome-terminal", &["--"]),
        ("konsole", &["-e"]),
        ("xfce4-terminal", &["-x"]),
        ("kitty", &[]),
        ("alacritty", &["-e"]),
        ("xterm", &["-e"]),
    ];
    let command = shell_command(dir, exe, args);
    for (name, flags) in known {
        let on_path = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).any(|d| d.join(name).is_file());
        if on_path {
            Command::new(name).args(flags).args(["bash", "-lc"]).arg(format!("{command}; exec bash")).current_dir(dir).spawn()?;
            return Ok(name);
        }
    }
    Err(std::io::Error::other(format!("no terminal emulator found. Run this yourself: {command}")))
}

/// A command line for a POSIX shell.
#[cfg_attr(windows, allow(dead_code))]
fn shell_command(dir: &Path, exe: &Path, args: &[String]) -> String {
    let words: Vec<String> = std::iter::once(exe.to_string_lossy().into_owned()).chain(args.iter().cloned()).map(|a| sh(&a)).collect();
    format!("cd {} && {}", sh(&dir.to_string_lossy()), words.join(" "))
}

/// POSIX single-quote escaping.
pub fn sh(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}
