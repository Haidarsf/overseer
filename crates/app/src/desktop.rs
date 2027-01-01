//! The windows, the tray icon and desktop notifications.

use crate::state::{self, App};
use overseer_core::paths::error_log;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tauri::menu::{MenuBuilder, MenuItemBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::window::Color;
use tauri::{include_image, AppHandle, Emitter, Manager, Theme, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};

const TRAY: &str = "tray";
/// A window hidden this long is taken down, which frees the memory of its web view. Opening it again takes a moment longer.
const KEEP_HIDDEN: Duration = Duration::from_secs(5 * 60);

/// Something went wrong that the user can't do anything about: keep it for a bug report.
fn log<T>(result: tauri::Result<T>, place: &str) -> Option<T> {
    result.map_err(|e| error_log::write(&e.to_string(), place)).ok()
}

pub fn theme(name: &str) -> Option<Theme> {
    match name {
        "light" => Some(Theme::Light),
        "dark" => Some(Theme::Dark),
        _ => None,
    }
}

fn background(app: &AppHandle) -> Color {
    let dark = match app.state::<App>().config().theme.as_str() {
        "dark" => true,
        "light" => false,
        _ => app.webview_windows().values().next().and_then(|w| w.theme().ok()) == Some(Theme::Dark),
    };
    if dark {
        Color(0x1F, 0x1E, 0x1D, 255)
    } else {
        Color(0xFA, 0xF9, 0xF5, 255)
    }
}

// ---------- main window ----------

/// Shows the main window, making it first if needed. `go` is what it should open ("go" in app.js).
pub fn show_main(app: &AppHandle, go: serde_json::Value) {
    let app = app.clone();
    // windows can't be made from inside an event handler: that would wait for itself
    std::thread::spawn(move || {
        let w = match app.get_webview_window("main") {
            Some(w) => w,
            None => {
                *state::lock(&app.state::<App>().go) = Some(go);
                log(make_main(&app), "window");
                return;
            }
        };
        let _ = w.show();
        if w.is_minimized().unwrap_or(false) {
            let _ = w.unminimize();
        }
        let _ = w.set_focus();
        let _ = app.emit_to("main", "changed", ());
        if !go.is_null() {
            let _ = app.emit_to("main", "go", go);
        }
    });
}

fn make_main(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    let b = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("Overseer")
        .inner_size(1440.0, 900.0)
        .min_inner_size(980.0, 620.0)
        .center()
        .background_color(background(app))
        .theme(theme(&app.state::<App>().config().theme));
    // our own title bar holds the menus and the bell
    #[cfg(windows)]
    let b = b.decorations(false).shadow(true);
    #[cfg(target_os = "macos")]
    let b = b.title_bar_style(tauri::TitleBarStyle::Overlay).hidden_title(true);
    let w = b.build()?;

    let handle = app.clone();
    w.on_window_event(move |e| {
        let state = handle.state::<App>();
        match e {
            WindowEvent::Focused(yes) => state.focused.store(*yes, Ordering::Relaxed),
            WindowEvent::CloseRequested { api, .. } if !state.quitting.load(Ordering::Relaxed) => {
                api.prevent_close();
                if state.config().close_to_tray {
                    hide_main(&handle);
                } else {
                    state::quit(&handle);
                }
            }
            _ => {}
        }
    });
    Ok(w)
}

pub fn hide_main(app: &AppHandle) {
    let Some(w) = app.get_webview_window("main") else { return };
    let _ = w.hide();
    let app = app.clone();
    std::thread::spawn(move || {
        let hidden = Instant::now();
        while hidden.elapsed() < KEEP_HIDDEN {
            std::thread::sleep(Duration::from_secs(5));
            if w.is_visible().unwrap_or(true) {
                return;
            }
        }
        app.state::<App>().focused.store(false, Ordering::Relaxed);
        let _ = w.destroy();
    });
}

// ---------- mini window ----------

pub fn toggle_mini(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        if let Some(w) = app.get_webview_window("mini") {
            let _ = w.destroy();
            return;
        }
        let b = WebviewWindowBuilder::new(&app, "mini", WebviewUrl::App("mini.html".into()))
            .title("Overseer mini")
            .inner_size(320.0, 160.0)
            .resizable(false)
            .maximizable(false)
            .always_on_top(true)
            .background_color(background(&app))
            .theme(theme(&app.state::<App>().config().theme));
        log(b.build(), "mini window");
    });
}

// ---------- tray ----------

pub fn make_tray(app: &AppHandle) -> tauri::Result<()> {
    let item = |id: &str, text: &str| MenuItemBuilder::with_id(id, text).build(app);
    let menu = MenuBuilder::new(app)
        .items(&[&item("open", "Open Overseer")?, &item("mini", "Mini window")?])
        .separator()
        .item(&item("quit", "Quit")?)
        .build()?;
    TrayIconBuilder::with_id(TRAY)
        .tooltip("Overseer")
        .icon(include_image!("icons/tray-idle.png"))
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, e| match e.id().as_ref() {
            "open" => show_main(app, serde_json::Value::Null),
            "mini" => toggle_mini(app),
            _ => state::quit(app),
        })
        .on_tray_icon_event(|tray, e| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                show_main(tray.app_handle(), serde_json::Value::Null);
            }
        })
        .build(app)?;
    Ok(())
}

pub fn set_tray(app: &AppHandle, icon: &str, tooltip: &str) {
    let Some(tray) = app.tray_by_id(TRAY) else { return };
    let image = match icon {
        "attention" => include_image!("icons/tray-attention.png"),
        "working" => include_image!("icons/tray-working.png"),
        _ => include_image!("icons/tray-idle.png"),
    };
    let _ = tray.set_icon(Some(image));
    let _ = tray.set_tooltip(Some(tooltip));
}

// ---------- notifications ----------

/// Shows a desktop notification. On Windows, clicking it opens Overseer.
#[cfg(windows)]
pub fn notify(app: &AppHandle, title: &str, message: &str) {
    use overseer_core::updates;
    use tauri_winrt_notification::Toast;
    // Windows only shows notifications for programs it knows: the installer's Start menu entry carries our id.
    // A copy without one borrows PowerShell's, which every Windows has.
    let installed = updates::can_install_itself(&updates::app_dir());
    let id = if installed { app.config().identifier.as_str() } else { Toast::POWERSHELL_APP_ID };
    let handle = app.clone();
    let shown = Toast::new(id)
        .title(title)
        .text1(message)
        .on_activated(move |_| {
            show_main(&handle, serde_json::Value::Null);
            Ok(())
        })
        .show();
    if let Err(e) = shown {
        error_log::write(&e.to_string(), "notification");
    }
}

#[cfg(target_os = "macos")]
pub fn notify(_: &AppHandle, title: &str, message: &str) {
    let script = ["on run argv", "display notification (item 2 of argv) with title (item 1 of argv)", "end run"];
    let args = script.iter().flat_map(|l| ["-e", l]).chain([title, message]);
    let _ = std::process::Command::new("osascript").args(args).spawn();
}

#[cfg(all(unix, not(target_os = "macos")))]
pub fn notify(_: &AppHandle, title: &str, message: &str) {
    let _ = std::process::Command::new("notify-send").args(["--app-name=Overseer", "--", title, message]).spawn();
}
