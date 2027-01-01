//! `overseer`             opens the app
//! `overseer hook`        called by Claude Code's hooks: records the event, prints nothing, exits 0
//! `overseer statusline`  called by Claude Code's status line: records the numbers, prints one line
//! `overseer permission`  called for permission prompts: waits for an answer from the window
//! `overseer --version`
//! `overseer --demo`      opens the app with made-up sessions

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod desktop;
mod extensions;
mod state;
mod updater;
mod views;

use overseer_core::config::Config;
use overseer_core::paths::error_log;
use overseer_core::{demo, integration, permissions, VERSION};
use std::io::{stdin, stdout, Write};
use std::process::ExitCode;
use std::time::Duration;
use tauri::{Manager, RunEvent};
use tauri_plugin_dialog::DialogExt;

fn main() -> ExitCode {
    let mode = std::env::args().nth(1);
    match mode.as_deref() {
        // hooks run for every tool call, so they must stay quick: nothing of the window is started for them
        Some("hook") => integration::run_hook(stdin()),
        Some("statusline") => integration::run_status_line(stdin(), stdout()),
        Some("permission") => permissions::run_hook(stdin(), stdout(), Config::load().permission_wait(), Duration::from_millis(150)),
        Some("--version") => say(&format!("Overseer {VERSION}")),
        Some("--remove-integration") => {
            // used by the uninstaller: takes out only what Overseer added to Claude Code's settings
            let results = integration::remove_all();
            results.iter().for_each(|r| say(&r.message));
            return if results.iter().all(|r| r.ok) { ExitCode::SUCCESS } else { ExitCode::FAILURE };
        }
        Some("--demo") => {
            // made-up sessions in a temp folder; your real ~/.claude is not read or changed
            match demo::create(&std::env::temp_dir().join("overseer-demo")) {
                Ok((claude, overseer)) => {
                    std::env::set_var("CLAUDE_CONFIG_DIR", claude);
                    std::env::set_var("OVERSEER_HOME", overseer);
                }
                Err(e) => {
                    say(&format!("Couldn't write the demo folder: {e}"));
                    return ExitCode::FAILURE;
                }
            }
            open(true);
        }
        _ => open(false),
    }
    ExitCode::SUCCESS
}

/// println! would panic when nobody is listening.
fn say(line: &str) {
    let _ = writeln!(stdout(), "{line}");
}

fn open(demo: bool) {
    std::panic::set_hook(Box::new(|p| error_log::write(&p.to_string(), "crash")));
    let mut builder = tauri::Builder::default();
    // a second start shows the window of the first one; the demo may run next to the real thing
    if !demo {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _, _| desktop::show_main(app, serde_json::Value::Null)));
    }
    let app = builder
        .plugin(tauri_plugin_dialog::init())
        .manage(state::App::new())
        .register_uri_scheme_protocol("overseer-ext", |ctx, request| {
            extensions::serve(ctx.app_handle().state::<state::App>().config().load_extensions, &request)
        })
        .invoke_handler(tauri::generate_handler![
            commands::frame,
            commands::overview,
            commands::usage,
            commands::session,
            commands::read_conversation,
            commands::report,
            commands::settings_page,
            commands::start_options,
            commands::search,
            commands::take_go,
            commands::show_main,
            commands::toggle_mini,
            commands::fit_mini,
            commands::hide_window,
            commands::quit,
            commands::page_error,
            commands::set_config,
            commands::set_wait,
            commands::test_notification,
            commands::set_default,
            commands::set_live,
            commands::restore_backup,
            commands::change_rule,
            commands::remove_hook,
            commands::set_skill,
            commands::create,
            commands::install_skill,
            commands::trash_item,
            commands::memory_text,
            commands::save_memory,
            commands::plugins,
            commands::plugin,
            commands::mcp_list,
            commands::mcp_remove,
            commands::mcp_add,
            commands::launch,
            commands::apply_preset,
            commands::pick_folder,
            commands::session_action,
            commands::fork,
            commands::show_changed_file,
            commands::answer,
            commands::undo_always,
            commands::export_csv,
            commands::reload_prices,
            commands::clear_history,
            commands::open_place,
            commands::open_text,
            commands::check_updates,
            commands::install_update,
            commands::cancel_update,
            commands::list_extensions,
        ])
        .setup(|app| {
            let app = app.handle();
            if tauri::webview_version().is_err() {
                // only possible on older Windows 10 without Edge; the installer checks too
                app.dialog()
                    .message("Overseer needs Microsoft Edge WebView2 to show its window. Get it from Microsoft: https://go.microsoft.com/fwlink/p/?LinkId=2124703")
                    .title("Overseer")
                    .show({
                        let app = app.clone();
                        move |_| state::quit(&app)
                    });
                return Ok(());
            }
            if let Err(e) = desktop::make_tray(app) {
                error_log::write(&e.to_string(), "tray");
            }
            state::start(app);
            if !app.state::<state::App>().config().start_minimized {
                desktop::show_main(app, serde_json::Value::Null);
            }
            Ok(())
        })
        .build(tauri::generate_context!());
    match app {
        // with every window closed Overseer lives on in the tray
        Ok(app) => app.run(|app, e| {
            if let RunEvent::ExitRequested { api, code: None, .. } = e {
                if !app.state::<state::App>().quitting.load(std::sync::atomic::Ordering::Relaxed) {
                    api.prevent_exit();
                }
            }
        }),
        Err(e) => error_log::write(&e.to_string(), "start"),
    }
}
