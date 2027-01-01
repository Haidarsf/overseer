//! Writes a realistic but entirely made-up Claude Code folder, so Overseer can be tried (and screenshotted)
//! without real sessions: `overseer --demo`.

use crate::text;
use crate::time::{self, Ms};
use serde_json::{json, Value};
use std::fs;
use std::io::Result;
use std::path::{Path, PathBuf};

struct Script {
    title: &'static str,
    project: &'static str,
    model: &'static str,
    age_minutes: i64,
    steps: usize,
    /// The status of an open session.
    live: Option<&'static str>,
    tools: &'static [(&'static str, &'static str)],
}

const SCRIPTS: [Script; 6] = [
    Script {
        title: "Add dark mode to the settings page",
        project: "acme-web",
        model: "claude-opus-5-5",
        age_minutes: 0,
        steps: 34,
        live: Some("busy"),
        tools: &[
            ("Read", "src/settings/SettingsPage.tsx"),
            ("Grep", "useTheme"),
            ("Edit", "src/theme/tokens.ts"),
            ("Bash", "Run the unit tests"),
            ("Edit", "src/settings/SettingsPage.tsx"),
            ("mcp__github__create_pull_request", "Dark mode for settings"),
            ("Bash", "Run the linter"),
            ("Skill", "frontend-design"),
        ],
    },
    Script {
        title: "Why is the nightly import slow?",
        project: "data-pipeline",
        model: "claude-sonnet-5-5",
        age_minutes: 7,
        steps: 22,
        live: Some("idle"),
        tools: &[
            ("Bash", "Profile the import job"),
            ("Read", "pipeline/import.py"),
            ("Grep", "executemany"),
            ("Edit", "pipeline/import.py"),
            ("Bash", "Re-run the import on a sample"),
        ],
    },
    Script {
        title: "Write release notes for v2.4",
        project: "acme-web",
        model: "claude-haiku-5-5",
        age_minutes: 95,
        steps: 9,
        live: None,
        tools: &[("Bash", "List commits since v2.3"), ("Read", "CHANGELOG.md"), ("Write", "docs/release-notes/2.4.md")],
    },
    Script {
        title: "Migrate CI to the new runners",
        project: "infra",
        model: "claude-opus-5-5",
        age_minutes: 260,
        steps: 41,
        live: None,
        tools: &[
            ("Read", ".github/workflows/ci.yml"),
            ("Edit", ".github/workflows/ci.yml"),
            ("WebFetch", "Runner migration guide"),
            ("Agent", "Check every workflow for old labels"),
            ("Bash", "Validate workflow syntax"),
            ("mcp__github__list_workflow_runs", "Recent runs"),
        ],
    },
    Script {
        title: "Fix flaky checkout test",
        project: "shop-api",
        model: "claude-sonnet-5-5",
        age_minutes: 1500,
        steps: 28,
        live: None,
        tools: &[
            ("Bash", "Run the checkout tests 20 times"),
            ("Read", "tests/checkout.test.ts"),
            ("Edit", "tests/checkout.test.ts"),
            ("Bash", "Run the checkout tests 20 times"),
        ],
    },
    Script {
        title: "Explain the billing module",
        project: "shop-api",
        model: "claude-fable-5-2",
        age_minutes: 2900,
        steps: 12,
        live: None,
        tools: &[("Glob", "src/billing/**/*.ts"), ("Read", "src/billing/invoice.ts"), ("Read", "src/billing/tax.ts")],
    },
];

/// A small repeatable random number generator, so the demo looks the same every time.
struct Random(u64);
impl Random {
    fn below(&mut self, n: i64) -> i64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as i64
    }
}

/// Replaces `root` with a new demo folder and returns (Claude's folder, Overseer's folder).
pub fn create(root: &Path) -> Result<(PathBuf, PathBuf)> {
    let (claude, overseer) = (root.join("claude"), root.join("overseer"));
    if root.exists() {
        fs::remove_dir_all(root)?;
    }
    for d in [claude.join("sessions"), claude.join("agents"), overseer.join("statusline"), overseer.join("pending")] {
        fs::create_dir_all(d)?;
    }
    let mut random = Random(42);
    let pid = std::process::id();
    for (n, sc) in SCRIPTS.iter().enumerate() {
        let id = format!("00000000-0000-4000-8000-{:012}", n + 1);
        let dir = claude.join("projects").join(format!("-home-demo-code-{}", sc.project));
        let cwd = format!("/home/demo/code/{}", sc.project);
        fs::create_dir_all(dir.join(&id))?;
        let (lines, context) = transcript(sc, n, &cwd, &mut random);
        fs::write(dir.join(format!("{id}.jsonl")), lines)?;
        fs::write(dir.join(&id).join("custom-title.json"), json!({ "customTitle": sc.title }).to_string())?;

        let Some(status) = sc.live else { continue };
        // a live-session file pointing at this process, so it shows as running
        let live = json!({ "pid": pid, "sessionId": id, "cwd": cwd, "version": "2.1.330", "entrypoint": "cli", "name": sc.title, "status": status });
        fs::write(claude.join("sessions").join(format!("{}.json", pid as usize + n)), live.to_string())?;
        let now = time::now() / time::SEC;
        let line = json!({
            "session_id": id,
            "model": { "id": sc.model, "display_name": text::pretty_model(Some(sc.model)) },
            "context_window": { "used_percentage": context as f64 / 10_000.0, "context_window_size": 1_000_000 },
            "rate_limits": {
                "five_hour": { "used_percentage": 46, "resets_at": now + 134 * 60 },
                "seven_day": { "used_percentage": 23, "resets_at": now + 3 * 86_400 },
            },
            "cost": { "total_cost_usd": 3.12 },
        });
        fs::write(overseer.join("statusline").join(format!("{id}.json")), line.to_string())?;
    }

    let request = json!({
        "session_id": "00000000-0000-4000-8000-000000000001", "cwd": "/home/demo/code/acme-web", "hook_event_name": "PermissionRequest",
        "tool_name": "Bash",
        "tool_input": { "command": "npm test -- --watch=false", "description": "Run the test suite after changing the theme tokens" },
        "permission_suggestions": [{ "type": "addRules", "rules": [{ "toolName": "Bash", "ruleContent": "npm test:*" }], "behavior": "allow" }],
        "_overseer_time": time::to_iso_utc(time::now()),
    });
    fs::write(overseer.join("pending").join("demo1.json"), request.to_string())?;

    for (name, description) in [
        ("frontend-design", "Build polished, accessible UIs"),
        ("release-notes", "Write release notes from commits"),
        ("pdf", "Read and create PDF files"),
    ] {
        let d = claude.join("skills").join(name);
        fs::create_dir_all(&d)?;
        fs::write(d.join("SKILL.md"), format!("---\nname: {name}\ndescription: {description}\n---\n\n# {name}\n"))?;
    }
    fs::write(
        claude.join("agents").join("reviewer.md"),
        "---\nname: reviewer\ndescription: Reviews diffs for bugs before you commit\n---\n",
    )?;
    let settings = json!({
        "model": "opus",
        "modelSettings": { "claude-opus-5-5": { "effortLevel": "high" } },
        "permissions": { "allow": ["Bash(npm test:*)", "Read(./src/**)"], "deny": ["Read(./.env)"] },
    });
    fs::write(claude.join("settings.json"), serde_json::to_string_pretty(&settings)?)?;
    fs::write(
        claude.join("CLAUDE.md"),
        "# My preferences\n\n- Run the tests before saying something works.\n- Keep pull requests small.\n",
    )?;
    Ok((claude, overseer))
}

fn transcript(sc: &Script, n: usize, cwd: &str, random: &mut Random) -> (String, i64) {
    let mut out = String::new();
    let mut line = |t: Ms, mut o: Value| {
        o["timestamp"] = time::to_iso_utc(t).into();
        o["cwd"] = cwd.into();
        o["version"] = "2.1.330".into();
        o["entrypoint"] = "cli".into();
        o["permissionMode"] = "default".into();
        out += &o.to_string();
        out.push('\n');
    };
    let end = time::now() - sc.age_minutes * time::MIN;
    let mut t = end - sc.steps as i64 * 66 * time::SEC;
    let skills = "- frontend-design: Build polished UIs\n- release-notes: Write release notes\n- pdf: Work with PDF files\n- deep-research: Research a topic";
    line(t, json!({ "type": "attachment", "attachment": { "type": "skill_listing", "content": skills } }));
    line(t, json!({ "type": "user", "message": { "role": "user", "content": sc.title } }));
    let mut context = 18_000;
    for i in 0..sc.steps {
        t = (t + (20 + random.below(60)) * time::SEC).min(end);
        let (tool, detail) = sc.tools[i % sc.tools.len()];
        context += 2_000 + random.below(9_000);
        let input = match tool {
            "Read" | "Edit" | "Write" => json!({ "file_path": format!("{cwd}/{detail}") }),
            "Skill" => json!({ "skill": detail }),
            _ => json!({ "description": detail }),
        };
        let mut content = vec![];
        if i % 5 == 0 {
            let words = if i == 0 { "I'll start by looking at how this works today." } else { "That worked. Moving on to the next part." };
            content.push(json!({ "type": "text", "text": words }));
        }
        content.push(json!({ "type": "tool_use", "id": format!("t{i}"), "name": tool, "input": input }));
        let usage = json!({
            "input_tokens": 6 + random.below(40), "output_tokens": 150 + random.below(1400),
            "cache_read_input_tokens": context - 3_000, "cache_creation_input_tokens": 3_000,
        });
        line(
            t,
            json!({ "type": "assistant", "message": { "model": sc.model, "id": format!("msg_{n}_{i}"), "content": content, "usage": usage } }),
        );
        t = (t + (3 + random.below(20)) * time::SEC).min(end);
        let failed = tool == "Bash" && i % 7 == 3;
        let result = json!({ "type": "tool_result", "tool_use_id": format!("t{i}"), "is_error": failed, "content": if failed { "2 tests failed" } else { "ok" } });
        line(t, json!({ "type": "user", "message": { "role": "user", "content": [result] } }));
    }
    (out, context)
}
