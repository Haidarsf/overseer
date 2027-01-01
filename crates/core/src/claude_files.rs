//! Skills, agents, slash commands and CLAUDE.md files.

use crate::{paths, system, time, ActionResult};
use std::fs;
use std::path::Path;

fn slug(name: &str) -> String {
    let s: String = name.trim().to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { '-' }).collect();
    s.trim_matches('-').to_string()
}

fn file_name(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

pub fn create_skill(name: &str) -> ActionResult {
    let slug = slug(name);
    if slug.is_empty() {
        return ActionResult::bad("Type a name for the skill first.");
    }
    let dir = paths::skills_dir().join(&slug);
    if dir.exists() {
        return ActionResult::bad(format!("A skill named '{slug}' already exists."));
    }
    let md = dir.join("SKILL.md");
    let body = format!(
        "---\nname: {slug}\ndescription: Describe when Claude should use this skill.\n---\n\n# {slug}\n\nWrite the instructions Claude should follow here.\n"
    );
    match fs::create_dir_all(&dir).and_then(|()| fs::write(&md, body)) {
        Ok(()) => {
            system::open(&md);
            ActionResult::good(format!("Created skill {slug} and opened its SKILL.md"))
        }
        Err(e) => ActionResult::bad(format!("Couldn't create the skill: {e}")),
    }
}

pub fn install_skill_from(src: &Path) -> ActionResult {
    if !src.join("SKILL.md").is_file() {
        return ActionResult::bad("That folder has no SKILL.md, so it isn't a skill.");
    }
    let name = file_name(src);
    let target = paths::skills_dir().join(&name);
    if target.exists() {
        return ActionResult::bad(format!("A skill named '{name}' is already installed."));
    }
    if target.starts_with(src) {
        return ActionResult::bad("Pick the skill's own folder.");
    }
    match copy_dir(src, &target) {
        Ok(()) => ActionResult::good(format!("Installed skill {name} (available in new sessions)")),
        Err(e) => ActionResult::bad(format!("Couldn't copy the skill: {e}")),
    }
}

fn copy_dir(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for e in fs::read_dir(src)? {
        let e = e?;
        let to = dst.join(e.file_name());
        if e.path().is_dir() {
            copy_dir(&e.path(), &to)?;
        } else {
            fs::copy(e.path(), to)?;
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Agent,
    Command,
}

/// Creates ~/.claude/agents/<name>.md or ~/.claude/commands/<name>.md from a template.
pub fn create_markdown(kind: Kind, name: &str) -> ActionResult {
    let slug = slug(name);
    if slug.is_empty() {
        return ActionResult::bad("Type a name first.");
    }
    let (dir, word, body) = match kind {
        Kind::Agent => (
            paths::agents_dir(),
            "agent",
            format!(
                "---\nname: {slug}\ndescription: When Claude should hand work to this agent.\ntools: Read, Grep, Glob\n---\n\n\
                 You are a focused helper. Describe the agent's job and how it should report back.\n"
            ),
        ),
        Kind::Command => (
            paths::commands_dir(),
            "command",
            format!(
                "---\ndescription: What this command does.\n---\n\n\
                 The prompt Claude runs when you type /{slug}. Use $ARGUMENTS for anything typed after it.\n"
            ),
        ),
    };
    let file = dir.join(format!("{slug}.md"));
    if file.exists() {
        return ActionResult::bad(format!("'{slug}' already exists."));
    }
    match fs::create_dir_all(&dir).and_then(|()| fs::write(&file, body)) {
        Ok(()) => {
            system::open(&file);
            ActionResult::good(format!("Created {word} '{slug}' and opened it"))
        }
        Err(e) => ActionResult::bad(format!("Couldn't create it: {e}")),
    }
}

/// Moves a file into ~/.overseer/trash instead of deleting it.
pub fn trash(file: &Path) -> ActionResult {
    let name = file_name(file);
    let dest = paths::trash_dir().join(format!("{}-{name}", time::format(time::now(), "%Y%m%d-%H%M%S")));
    // a rename fails when the two folders are on different drives
    let moved = fs::rename(file, &dest).or_else(|_| fs::copy(file, &dest).and_then(|_| fs::remove_file(file)));
    match moved {
        Ok(()) => ActionResult::good(format!("Moved {name} to Overseer's trash ({})", paths::trash_dir().display())),
        Err(e) => ActionResult::bad(format!("Couldn't move it: {e}")),
    }
}

pub fn read_text(file: &Path) -> String {
    fs::read_to_string(file).unwrap_or_default()
}

/// Saves a CLAUDE.md, keeping the previous version and the file's line endings.
pub fn save_text(file: &Path, text: &str) -> ActionResult {
    let old = fs::read(file).ok();
    let crlf = old.as_ref().is_some_and(|b| b.windows(2).any(|w| w == b"\r\n"));
    let text = text.replace("\r\n", "\n");
    let text = if crlf { text.replace('\n', "\r\n") } else { text };
    let save = || -> std::io::Result<()> {
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir)?;
        }
        if old.is_some() {
            let mut backup = file.as_os_str().to_owned();
            backup.push(".overseer-backup");
            fs::copy(file, backup)?;
        }
        paths::write_atomic(file, text, ".overseer-tmp")
    };
    match save() {
        Ok(()) => ActionResult::good(format!("Saved {} (previous version kept as .overseer-backup)", file_name(file))),
        Err(e) => ActionResult::bad(format!("Couldn't save: {e}")),
    }
}
