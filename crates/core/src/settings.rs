//! Safe edits to Claude Code's user settings.json:
//!   * re-reads the file before every change (never writes a stale copy)
//!   * keeps every other key, their order and the file's line endings
//!   * writes a one-time backup (settings.json.overseer-backup) before the first change
//!   * refuses to touch a file that isn't valid JSON
//!   * writes atomically (temp file + replace)

use crate::{paths, ActionResult};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

static WRITE: Mutex<()> = Mutex::new(());
pub type Object = Map<String, Value>;

pub fn backup_path() -> PathBuf {
    let mut p = paths::settings_file().into_os_string();
    p.push(".overseer-backup");
    p.into()
}

/// The settings, an empty object when there is no file, or None when the file isn't a JSON object.
pub fn read() -> Option<Object> {
    read_object(&paths::settings_file())
}

fn read_object(file: &Path) -> Option<Object> {
    match std::fs::read_to_string(file) {
        Ok(text) => parse(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(Object::new()),
        Err(_) => None,
    }
}

/// Like JSON.parse, but allows comments and trailing commas, which people add by hand.
pub fn parse(text: &str) -> Option<Object> {
    let text = text.trim_start_matches('\u{feff}');
    if text.trim().is_empty() {
        return Some(Object::new());
    }
    serde_json::from_str(text).or_else(|_| serde_json::from_str(&plain_json(text))).ok()
}

/// Takes out comments and trailing commas, leaving strings alone.
fn plain_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    let mut in_string = false;
    while let Some(c) = it.next() {
        if in_string {
            out.push(c);
            match c {
                '\\' => out.extend(it.next()),
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match (c, it.peek()) {
            ('/', Some('/')) => {
                while it.peek().is_some_and(|c| *c != '\n') {
                    it.next();
                }
            }
            ('/', Some('*')) => {
                it.next();
                let mut prev = ' ';
                for c in it.by_ref() {
                    if prev == '*' && c == '/' {
                        break;
                    }
                    prev = c;
                }
            }
            ('}' | ']', _) => {
                let end = out.trim_end().len();
                if out[..end].ends_with(',') {
                    out.truncate(end - 1);
                }
                out.push(c);
            }
            _ => {
                in_string = c == '"';
                out.push(c);
            }
        }
    }
    out
}

pub fn get(path: &[&str]) -> Option<Value> {
    get_in(&read()?, path).cloned()
}

pub fn get_in<'a>(root: &'a Object, path: &[&str]) -> Option<&'a Value> {
    let (first, rest) = path.split_first()?;
    rest.iter().try_fold(root.get(*first)?, |v, k| v.get(k))
}

pub fn get_str(path: &[&str]) -> Option<String> {
    get(path)?.as_str().map(str::to_string)
}

/// Sets a nested value. None removes the key, and any parents left empty.
pub fn set(value: Option<Value>, path: &[&str]) -> ActionResult {
    update(|root| set_in(root, value, path), format!("Saved {}", path.join(".")))
}

fn set_in(o: &mut Object, value: Option<Value>, path: &[&str]) {
    match (path, value) {
        ([], _) => {}
        ([key], Some(v)) => {
            o.insert(key.to_string(), v);
        }
        ([key], None) => {
            o.shift_remove(*key);
        }
        ([key, rest @ ..], value) => {
            if !o.get(*key).is_some_and(Value::is_object) {
                if value.is_none() {
                    return;
                }
                o.insert(key.to_string(), json!({}));
            }
            let Some(child) = o.get_mut(*key).and_then(Value::as_object_mut) else { return };
            set_in(child, value, rest);
            if child.is_empty() {
                o.shift_remove(*key);
            }
        }
    }
}

pub fn set_str(value: Option<&str>, path: &[&str]) -> ActionResult {
    set(value.map(Into::into), path)
}

/// Applies `edit` to a fresh copy of the file and saves it.
pub fn update(edit: impl FnOnce(&mut Object), ok_message: impl Into<String>) -> ActionResult {
    let _one_at_a_time = WRITE.lock();
    let file = paths::settings_file();
    let Some(mut root) = read_object(&file) else {
        return ActionResult::bad("settings.json isn't valid JSON, so Overseer won't touch it. Fix it by hand first.");
    };
    let save = || -> std::io::Result<()> {
        let backup = backup_path();
        if file.exists() && !backup.exists() {
            std::fs::copy(&file, backup)?;
        }
        edit(&mut root);
        write_object(&file, &root)
    };
    match save() {
        Ok(()) => ActionResult::good(ok_message),
        Err(e) => ActionResult::bad(format!("Couldn't save settings: {e}")),
    }
}

/// Saves pretty-printed JSON with the line endings the file already has.
fn write_object(file: &Path, root: &Object) -> std::io::Result<()> {
    let crlf = std::fs::read(file).is_ok_and(|b| b.windows(2).any(|w| w == b"\r\n"));
    let mut text = serde_json::to_string_pretty(root)? + "\n";
    if crlf {
        text = text.replace('\n', "\r\n");
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    paths::write_atomic(file, text, ".overseer-tmp")
}

/// Restores the backup made before Overseer's first change.
pub fn restore_backup() -> ActionResult {
    let _one_at_a_time = WRITE.lock();
    if !backup_path().exists() {
        return ActionResult::bad("There's no backup yet. One is made before Overseer's first change.");
    }
    match std::fs::copy(backup_path(), paths::settings_file()) {
        Ok(_) => ActionResult::good("Restored settings.json from the backup."),
        Err(e) => ActionResult::bad(format!("Couldn't restore the backup: {e}")),
    }
}

// ---------- skills ----------

pub fn set_skill_state(name: &str, state: &str) -> ActionResult {
    let r = set_str((state != "on").then_some(state), &["skillOverrides", name]);
    let label = match state {
        "name-only" => "name only".to_string(),
        "user-invocable-only" => format!("only via /{name}"),
        "off" => "off".into(),
        _ => "on".into(),
    };
    r.say(format!("{name}: {label} in new sessions."))
}

pub fn skill_state(root: &Object, name: &str) -> String {
    get_in(root, &["skillOverrides", name]).and_then(Value::as_str).unwrap_or("on").to_string()
}

// ---------- permission rules ----------

pub fn rules(root: &Object, kind: &str) -> Vec<String> {
    let list = get_in(root, &["permissions", kind]).and_then(Value::as_array);
    list.into_iter().flatten().filter_map(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string).collect()
}

pub fn add_rule(kind: &str, rule: &str) -> ActionResult {
    let rule = rule.trim();
    if rule.is_empty() {
        return ActionResult::bad("Type a rule first, e.g. Bash(npm test:*)");
    }
    update(
        |root| {
            let perms = object_at(root, "permissions");
            let list = array_at(perms, kind);
            if !list.iter().any(|r| r == rule) {
                list.push(rule.into());
            }
        },
        format!("Added to {kind}: {rule}"),
    )
}

pub fn remove_rule(kind: &str, rule: &str) -> ActionResult {
    update(
        |root| {
            remove_rule_in(root, kind, rule);
        },
        format!("Removed from {kind}: {rule}"),
    )
}

/// Takes one rule out. Returns false when it wasn't there.
fn remove_rule_in(root: &mut Object, kind: &str, rule: &str) -> bool {
    let Some(perms) = root.get_mut("permissions").and_then(Value::as_object_mut) else { return false };
    let Some(list) = perms.get_mut(kind).and_then(Value::as_array_mut) else { return false };
    let before = list.len();
    list.retain(|r| r != rule);
    let removed = list.len() < before;
    if list.is_empty() {
        perms.shift_remove(kind);
    }
    if perms.is_empty() {
        root.shift_remove("permissions");
    }
    removed
}

/// Undoes "Always allow": removes one rule from permissions.allow in a user or project settings file.
pub fn remove_allow_rule(file: &Path, rule: &str) -> ActionResult {
    const DONE: &str = "Rule removed. Future runs will ask again.";
    if file == paths::settings_file() {
        return remove_rule("allow", rule).say(DONE);
    }
    let missing = || ActionResult::bad(format!("The rule wasn't found in {}", file.display()));
    let Some(mut root) = read_object(file) else { return missing() };
    if !remove_rule_in(&mut root, "allow", rule) {
        return missing();
    }
    match write_object(file, &root) {
        Ok(()) => ActionResult::good(DONE),
        Err(e) => ActionResult::bad(format!("Couldn't remove the rule: {e}")),
    }
}

// ---------- hooks ----------

/// The object at `key`, created (or replaced, when it's something else) if needed.
pub fn object_at<'a>(o: &'a mut Object, key: &str) -> &'a mut Object {
    if !o.get(key).is_some_and(Value::is_object) {
        o.insert(key.to_string(), json!({}));
    }
    o.get_mut(key).and_then(Value::as_object_mut).expect("just made it an object")
}

pub fn array_at<'a>(o: &'a mut Object, key: &str) -> &'a mut Vec<Value> {
    if !o.get(key).is_some_and(Value::is_array) {
        o.insert(key.to_string(), json!([]));
    }
    o.get_mut(key).and_then(Value::as_array_mut).expect("just made it an array")
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct HookRow {
    pub event: String,
    pub matcher: Option<String>,
    pub command: String,
}

/// Every configured hook.
pub fn hook_rows(root: &Object) -> Vec<HookRow> {
    let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    let mut rows = vec![];
    for (event, groups) in root.get("hooks").and_then(Value::as_object).into_iter().flatten() {
        for g in groups.as_array().into_iter().flatten() {
            for h in g.get("hooks").and_then(Value::as_array).into_iter().flatten() {
                let command = text(h, "command").or_else(|| text(h, "type")).unwrap_or_else(|| "?".into());
                rows.push(HookRow { event: event.clone(), matcher: text(g, "matcher"), command });
            }
        }
    }
    rows
}

/// Removes the hooks of one event whose command matches, and anything left empty.
pub fn remove_hooks_in(root: &mut Object, event: &str, matches: impl Fn(&str) -> bool) {
    let Some(hooks) = root.get_mut("hooks").and_then(Value::as_object_mut) else { return };
    let Some(groups) = hooks.get_mut(event).and_then(Value::as_array_mut) else { return };
    groups.retain_mut(|g| {
        let Some(list) = g.get_mut("hooks").and_then(Value::as_array_mut) else { return true };
        let before = list.len();
        list.retain(|h| !h.get("command").and_then(Value::as_str).is_some_and(&matches));
        !(list.is_empty() && before > 0)
    });
    if groups.is_empty() {
        hooks.shift_remove(event);
    }
    if hooks.is_empty() {
        root.shift_remove("hooks");
    }
}

pub fn remove_hook(event: &str, command: &str) -> ActionResult {
    update(|root| remove_hooks_in(root, event, |c| c == command), format!("Removed {event} hook"))
}
