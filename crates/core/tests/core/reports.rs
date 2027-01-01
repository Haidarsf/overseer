use overseer_core::config::{Config, PriceTable};
use overseer_core::models::Usage;
use overseer_core::redact::Redactor;
use overseer_core::reports::{build, to_csv, Group};
use overseer_core::{claude_cli, text, time};
use std::collections::HashMap;
use std::sync::Arc;

#[test]
fn prices_match_the_longest_prefix() {
    let p = PriceTable::default();
    assert_eq!(p.find("claude-opus-5-5").unwrap().input, 4.0);
    assert_eq!(p.find("claude-opus-5").unwrap().input, 5.0);
    assert_eq!(p.find("claude-opus-5-5[1m]").unwrap().input, 4.0);
    assert!(p.find("gpt-something").is_none());
    let u = Usage { model: Some("claude-sonnet-5-5".into()), input: 1_000_000, output: 1_000_000, ..Default::default() };
    assert!((p.cost(&u) - 12.0).abs() < 0.001);
    assert!((p.total([&u, &u]) - 24.0).abs() < 0.001);
}

#[test]
fn reports_group_and_export_csv() {
    let d = time::date_start("2026-11-24".parse().unwrap()) + 10 * time::HOUR;
    let record = |time, model: &str, project: &str, input, output| Usage {
        time,
        model: Some(model.into()),
        project: Some(project.into()),
        input,
        output,
        ..Default::default()
    };
    let usage: Vec<(Arc<str>, Usage)> = vec![
        ("1".into(), record(d, "claude-opus-5-5", "/a", 100, 10)),
        ("1".into(), record(d + time::HOUR, "claude-opus-5-5", "/a", 50, 5)),
        ("2".into(), record(d - time::DAY, "claude-haiku-5-5", "/b, c", 7, 0)),
    ];
    let titles = HashMap::from([("1", "First")]);
    let report = |by| build(usage.iter().map(|(o, u)| (o, u)), d - 2 * time::DAY, d + time::DAY, by, &PriceTable::default(), &titles);

    let projects = report(Group::Project);
    assert_eq!((projects[0].key.as_str(), projects[0].billable(), projects[0].calls), ("/a", 165, 2));
    assert!(to_csv(&projects, "project").contains("\"/b, c\",1,7,0,0,0,0.0000"));
    let keys = |by| report(by).into_iter().map(|r| r.key).collect::<Vec<_>>();
    assert_eq!(keys(Group::Day), ["2026-11-23", "2026-11-24"]);
    assert_eq!(keys(Group::Model), ["Opus 5.5", "Haiku 5.5"]);
    assert_eq!(keys(Group::Session), ["First", "2"]);
}

#[test]
fn redactor_hides_paths_emails_and_prompts() {
    let on = Redactor { enabled: true };
    assert_eq!(on.text(r"open C:\Users\me\secret\notes.txt now"), r"open …\notes.txt now");
    assert_eq!(on.text("edit /home/me/project/app.ts"), "edit …/app.ts");
    assert_eq!(on.text("mail me@example.com"), "mail •••@•••");
    assert_eq!(on.prompt("my private prompt"), "••••••••");
    assert_ne!(on.title("a", "id-1"), on.title("a", "id-2"));
    assert_eq!(Redactor::default().prompt("my prompt"), "my prompt");
}

#[test]
fn formats() {
    for (n, s) in [(999, "999"), (1000, "1k"), (1500, "1.5k"), (2_340_000, "2.34M"), (2_300_000, "2.3M"), (3_000_000_000, "3.0B")] {
        assert_eq!(text::tokens(n), s);
    }
    for (id, name) in [("claude-opus-5-5", "Opus 5.5"), ("claude-sonnet-4-6[1m]", "Sonnet 4.6"), ("custom-model", "custom-model")] {
        assert_eq!(text::pretty_model(Some(id)), name);
    }
    assert_eq!(text::thousands(-1_234_567), "-1,234,567");
    assert_eq!(text::one_line("  a \n\n b\tc ", 80), "a b c");
    assert_eq!(text::one_line("abcdef", 4), "abc…");
    assert_eq!(claude_cli::sh("it's; rm -rf /"), r"'it'\''s; rm -rf /'");
}

#[test]
fn config_reads_old_files_and_keeps_unknown_settings() {
    let c: Config = serde_json::from_str(r#"{"Theme":"dark","ContextAlertPercent":90,"FromTheFuture":[1]}"#).unwrap();
    assert_eq!((c.theme.as_str(), c.context_alert_percent, c.close_to_tray), ("dark", 90, true));
    assert_eq!(serde_json::to_value(&c).unwrap()["FromTheFuture"], serde_json::json!([1]));
}

#[test]
fn mcp_arguments_and_plugins() {
    let args = claude_cli::mcp_add_args("fs", "stdio", "user", "npx", &["-y", "server"]);
    assert_eq!(args, ["mcp", "add", "--scope", "user", "fs", "--", "npx", "-y", "server"]);
    let args = claude_cli::mcp_add_args("gh", "http", "user", "https://x", &[]);
    assert_eq!(args, ["mcp", "add", "--scope", "user", "--transport", "http", "gh", "https://x"]);

    let list = claude_cli::parse_plugins(
        r#"note {"installed":[{"id":"a@m","enabled":true,"scope":"user"}],"available":[{"pluginId":"a@m","name":"a","description":"A"},{"pluginId":"b@m","name":"b"}]} done"#,
    );
    let short: Vec<_> = list.iter().map(|p| (p.name.as_str(), p.installed, p.description.as_str())).collect();
    assert_eq!(short, [("a", true, "A"), ("b", false, "")]);
}
