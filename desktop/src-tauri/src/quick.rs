//! What works while the window is out of sight: the tray icon, and a small box
//! to ask something from anywhere.

use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use tauri::menu::MenuBuilder;
use tauri::menu::MenuItemBuilder;
use tauri::tray::MouseButton;
use tauri::tray::MouseButtonState;
use tauri::tray::TrayIconBuilder;
use tauri::tray::TrayIconEvent;
use tauri::AppHandle;
use tauri::Emitter;
use tauri::Manager;
use tauri::WebviewUrl;
use tauri::WebviewWindowBuilder;
use tauri::WindowEvent;
use tauri_plugin_global_shortcut::GlobalShortcutExt;
use tauri_plugin_global_shortcut::ShortcutState;

/// Whether closing the window leaves the app in the tray.
#[derive(Default)]
pub struct StayInTray(AtomicBool);

pub fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

fn toggle_box(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("quick") {
        if window.is_visible().unwrap_or(false) {
            let _ = window.hide();
            return;
        }
        let _ = window.center();
        let _ = window.show();
        let _ = window.set_focus();
        let _ = window.emit("quick-shown", ());
        return;
    }
    let made = WebviewWindowBuilder::new(app, "quick", WebviewUrl::App("index.html#quick".into()))
        .title("Ask ramharness")
        .inner_size(640.0, 118.0)
        .resizable(false)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .center()
        .build();
    if let Ok(window) = made {
        let me = window.clone();
        window.on_window_event(move |event| {
            if matches!(event, WindowEvent::Focused(false)) {
                let _ = me.hide();
            }
        });
        let _ = window.set_focus();
    }
}

/// Sets the keys that open the box; empty turns them off.
#[tauri::command]
pub fn quick_keys(app: AppHandle, keys: String) -> Result<(), String> {
    let shortcuts = app.global_shortcut();
    shortcuts.unregister_all().map_err(|err| err.to_string())?;
    if keys.is_empty() {
        return Ok(());
    }
    shortcuts
        .on_shortcut(keys.as_str(), |app, _, event| {
            if event.state == ShortcutState::Pressed {
                toggle_box(app);
            }
        })
        .map_err(|err| format!("{keys} cannot be used: {err}"))
}

/// The box's text, for the main window to start a chat with. No text: just close the box.
#[tauri::command]
pub fn quick_ask(app: AppHandle, text: Option<String>) {
    if let Some(window) = app.get_webview_window("quick") {
        let _ = window.hide();
    }
    if let Some(text) = text {
        show_main(&app);
        let _ = app.emit_to("main", "quick-ask", text);
    }
}

#[tauri::command]
pub fn stay_in_tray(state: tauri::State<'_, StayInTray>, on: bool) {
    state.0.store(on, Ordering::Relaxed);
}

/// Keeps the window inside the free part of its screen: smaller if it must be, and centred.
fn fit(window: &tauri::WebviewWindow) {
    let (Ok(Some(screen)), Ok(at), Ok(outer), Ok(inner)) = (
        window.current_monitor(),
        window.outer_position(),
        window.outer_size(),
        window.inner_size(),
    ) else {
        return;
    };
    let area = screen.work_area();
    let free = area.size;
    // A Mac makes the window smaller by itself, but leaves it where the larger one was.
    let inside = |at: i32, size: u32, start: i32, room: u32| {
        at >= start && at + size as i32 <= start + room as i32
    };
    if inside(at.x, outer.width, area.position.x, free.width)
        && inside(at.y, outer.height, area.position.y, free.height)
    {
        return;
    }
    // The size that is set leaves out the window's frame.
    let (frame_w, frame_h) = (outer.width - inner.width, outer.height - inner.height);
    let width = inner.width.min(free.width.saturating_sub(frame_w));
    let height = inner.height.min(free.height.saturating_sub(frame_h));
    let _ = window.set_size(tauri::PhysicalSize::new(width, height));
    // `center()` would still use the old size here: a Mac applies the new one a moment later.
    let _ = window.set_position(tauri::PhysicalPosition::new(
        area.position.x + (free.width.saturating_sub(width + frame_w) / 2) as i32,
        area.position.y + (free.height.saturating_sub(height + frame_h) / 2) as i32,
    ));
}

/// The tray icon, and what closing the window means.
pub fn setup(app: &tauri::App) -> tauri::Result<()> {
    let handle = app.handle();
    let menu = MenuBuilder::new(app)
        .item(&MenuItemBuilder::with_id("show", "Open ramharness").build(app)?)
        .item(&MenuItemBuilder::with_id("ask", "Quick question").build(app)?)
        .separator()
        .item(&MenuItemBuilder::with_id("quit", "Quit").build(app)?)
        .build()?;
    let mut tray = TrayIconBuilder::with_id("tray")
        .tooltip("ramharness")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "show" => show_main(app),
            "ask" => toggle_box(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main(tray.app_handle());
            }
        });
    if cfg!(target_os = "macos") {
        // A silhouette, which macOS colours to suit the menu bar.
        tray = tray.icon_templated(tauri::include_image!("icons/tray-mac.png"));
    } else if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;

    if let Some(window) = handle.get_webview_window("main") {
        fit(&window);
        // Started with the computer, it waits in the tray.
        if !std::env::args().any(|arg| arg == crate::awake::BACKGROUND) {
            let _ = window.show();
        }
        let app = handle.clone();
        window.on_window_event(move |event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                // A Mac app stays open without a window; the Dock icon brings it back.
                if cfg!(target_os = "macos") || app.state::<StayInTray>().0.load(Ordering::Relaxed) {
                    api.prevent_close();
                    if let Some(window) = app.get_webview_window("main") {
                        let _ = window.hide();
                    }
                } else {
                    // The hidden box is a window too, and would keep the app running.
                    app.exit(0);
                }
            }
        });
    }
    Ok(())
}
