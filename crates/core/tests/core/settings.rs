use crate::{json, text, Folders};
use overseer_core::{claude_files, integration, settings};
use std::path::Path;

const EXE: &str = "/opt/overseer/Overseer";

fn root() -> settings::Object {
    settings::read().unwrap()
}

#[test]
fn set_keeps_other_keys_and_order() {
    let f = Folders::new();
    let file = f.settings(r#"{"theme":"dark","modelSettings":{"claude-opus-5-5":{"effortLevel":"medium"}},"z":1}"#);
    assert!(settings::set_str(Some("opus"), &["model"]).ok);
    assert!(settings::set_str(Some("high"), &["modelSettings", "claude-opus-5-5", "effortLevel"]).ok);
    assert_eq!(root().keys().collect::<Vec<_>>(), ["theme", "modelSettings", "z", "model"]);
    assert!(settings::set_str(None, &["theme"]).ok);
    assert_eq!(root().keys().collect::<Vec<_>>(), ["modelSettings", "z", "model"]); // removing keeps the order too
    let o = json(file);
    assert_eq!(o["modelSettings"]["claude-opus-5-5"]["effortLevel"], "high");
    assert_eq!(o["z"], 1);
}

#[test]
fn removing_a_value_prunes_empty_parents() {
    let f = Folders::new();
    let file = f.settings(r#"{"theme":"dark"}"#);
    settings::set_str(Some("plan"), &["permissions", "defaultMode"]);
    settings::set_str(None, &["permissions", "defaultMode"]);
    assert_eq!(json(file), serde_json::json!({ "theme": "dark" }));
}

#[test]
fn refuses_to_touch_invalid_json() {
    let f = Folders::new();
    for bad in ["{ this is not json", "[1, 2]", r#"{"a": 1} extra"#] {
        let file = f.settings(bad);
        assert!(!settings::set_str(Some("opus"), &["model"]).ok);
        assert_eq!(text(file), bad);
    }
}

#[test]
fn allows_comments_trailing_commas_and_a_byte_order_mark() {
    let o = settings::parse("\u{feff}{ // why\n \"url\": \"http://x/*y*/,}\", /* a */ \"list\": [1, 2, ],\n}").unwrap();
    assert_eq!(o["url"], "http://x/*y*/,}");
    assert_eq!(o["list"], serde_json::json!([1, 2]));
}

#[test]
fn keeps_windows_line_endings() {
    let f = Folders::new();
    let file = f.settings("{\r\n  \"a\": 1\r\n}\r\n");
    settings::set_str(Some("opus"), &["model"]);
    assert_eq!(text(file), "{\r\n  \"a\": 1,\r\n  \"model\": \"opus\"\r\n}\r\n");
}

#[test]
fn permission_rules_add_and_remove() {
    let f = Folders::new();
    let file = f.settings("{}");
    assert!(settings::add_rule("allow", "Bash(npm test:*)").ok);
    assert!(settings::add_rule("allow", "Bash(npm test:*)").ok); // no duplicates
    assert_eq!(settings::rules(&root(), "allow"), ["Bash(npm test:*)"]);
    settings::remove_rule("allow", "Bash(npm test:*)");
    assert!(settings::rules(&root(), "allow").is_empty());
    assert_eq!(text(file).trim(), "{}");
}

#[test]
fn hooks_install_and_uninstall_leave_other_hooks_alone() {
    let f = Folders::new();
    f.settings(r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"say done"}]}]}}"#);
    let exe = Path::new(EXE);
    assert!(integration::install_hooks(exe).ok);
    assert!(integration::installed_now().hooks);
    let rows = settings::hook_rows(&root());
    assert!(rows.iter().any(|r| r.event == "Stop" && r.command == "say done"));
    assert!(rows.iter().any(|r| r.event == "PreToolUse" && r.matcher.as_deref() == Some("*") && r.command.ends_with(" hook")));

    integration::install_hooks(exe); // twice is the same as once
    assert_eq!(settings::hook_rows(&root()).len(), integration::HOOK_EVENTS.len() + 1);

    assert!(integration::uninstall_hooks().ok);
    assert!(!integration::installed_now().any_hook);
    let rows = settings::hook_rows(&root());
    assert_eq!(rows, [settings::HookRow { event: "Stop".into(), matcher: None, command: "say done".into() }]);
}

#[test]
fn removes_a_partial_install() {
    let f = Folders::new();
    let file = f.settings(
        r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"say done"}]},{"hooks":[{"type":"command","command":"\"C:/x/Overseer.exe\" hook"}]}]}}"#,
    );
    let now = integration::installed_now();
    assert!(now.any_hook && !now.hooks);
    assert!(integration::uninstall_hooks().ok);
    assert!(!integration::installed_now().any_hook);
    assert!(text(file).contains("say done"));
}

#[test]
fn the_permission_hook_is_synchronous_and_separate() {
    let f = Folders::new();
    let file = f.settings("{}");
    let exe = Path::new(r"C:\x\Overseer.exe");
    assert!(integration::install_hooks(exe).ok);
    assert!(integration::install_permission_hook(exe, 60).ok);
    assert!(integration::installed_now().permission);
    let o = json(file);
    let groups = o["hooks"]["PermissionRequest"].as_array().unwrap();
    assert_eq!(groups.len(), 2);
    let mine = &groups[1]["hooks"][0];
    assert_eq!(mine["command"], "\"C:/x/Overseer.exe\" permission");
    assert!(mine["async"].is_null());
    assert_eq!(mine["timeout"], 75);

    assert!(integration::uninstall_permission_hook().ok);
    let now = integration::installed_now();
    assert!(!now.permission && now.hooks); // the event hooks stay
}

#[test]
fn the_status_line_is_not_replaced_without_consent() {
    let f = Folders::new();
    f.settings(r#"{"statusLine":{"type":"command","command":"my-line.sh"}}"#);
    assert!(!integration::install_status_line(Path::new(EXE), false).ok);
    assert_eq!(integration::installed_now().status_line_command.as_deref(), Some("my-line.sh"));
    assert!(integration::install_status_line(Path::new(EXE), true).ok);
    assert!(integration::installed_now().status_line);
}

#[test]
fn skill_overrides() {
    let f = Folders::new();
    let file = f.settings("{}");
    settings::set_skill_state("pdf", "off");
    assert_eq!(settings::skill_state(&root(), "pdf"), "off");
    settings::set_skill_state("pdf", "on");
    assert_eq!(settings::skill_state(&root(), "pdf"), "on");
    assert_eq!(text(file).trim(), "{}");
}

#[test]
fn a_backup_is_written_once_and_can_be_restored() {
    let f = Folders::new();
    let file = f.settings(r#"{"original":true}"#);
    settings::set_str(Some("opus"), &["model"]);
    settings::set_str(Some("haiku"), &["model"]);
    assert_eq!(text(settings::backup_path()), r#"{"original":true}"#);
    assert!(settings::restore_backup().ok);
    assert_eq!(text(file), r#"{"original":true}"#);
}

#[test]
fn removes_one_allow_rule_from_a_project_file() {
    let f = Folders::new();
    let file = f.overseer().join("settings.local.json");
    std::fs::write(&file, r#"{"permissions":{"allow":["Read(./src/**)","Bash(npm test:*)"]},"model":"opus"}"#).unwrap();
    assert!(settings::remove_allow_rule(&file, "Bash(npm test:*)").ok);
    let o = json(&file);
    assert_eq!(o["permissions"]["allow"], serde_json::json!(["Read(./src/**)"]));
    assert_eq!(o["model"], "opus");
    assert!(!settings::remove_allow_rule(&file, "Bash(npm test:*)").ok);
}

#[test]
fn memory_files_keep_line_endings_and_a_backup() {
    let f = Folders::new();
    let file = f.claude().join("CLAUDE.md");
    std::fs::write(&file, "a\r\nb\r\n").unwrap();
    assert!(claude_files::save_text(&file, "a\nc\n").ok);
    assert_eq!(text(&file), "a\r\nc\r\n");
    assert_eq!(text(f.claude().join("CLAUDE.md.overseer-backup")), "a\r\nb\r\n");
}

#[test]
fn skills_install_and_trash() {
    let f = Folders::new();
    let src = f.overseer().join("my-skill");
    std::fs::create_dir_all(src.join("more")).unwrap();
    assert!(!claude_files::install_skill_from(&src).ok); // no SKILL.md
    std::fs::write(src.join("SKILL.md"), "---\nname: my-skill\n---\n").unwrap();
    std::fs::write(src.join("more/a.txt"), "x").unwrap();
    assert!(claude_files::install_skill_from(&src).ok);
    let installed = f.claude().join("skills/my-skill");
    assert_eq!(text(installed.join("more/a.txt")), "x");
    assert!(!claude_files::install_skill_from(&src).ok); // already there
    assert!(claude_files::trash(&installed.join("more/a.txt")).ok);
    assert!(!installed.join("more/a.txt").exists());
    assert_eq!(std::fs::read_dir(f.overseer().join("trash")).unwrap().count(), 1);
}
