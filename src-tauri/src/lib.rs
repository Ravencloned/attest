//! Attest — turn plain English into the exact dev artifact you need, and prove
//! it's correct before inserting it at your cursor.
//!
//! This is the Rust core. It owns the OS-level, security-critical work: the
//! global hotkey, the cursor popup, focus capture, insert-at-cursor, clipboard
//! save/restore, keychain secret storage, and the in-process proof engines.

mod commands;
mod error;
mod hotkey;
mod llm;
mod model;
mod platform;
mod popup;
mod providers;
mod secrets;
mod settings;
mod state;

use state::AppState;
use std::path::PathBuf;
use tauri::menu::{MenuBuilder, MenuItemBuilder};
use tauri::tray::TrayIconBuilder;
use tauri::Manager;
use tauri_plugin_global_shortcut::ShortcutState;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    if event.state == ShortcutState::Pressed {
                        popup::show_at_cursor(app);
                    }
                })
                .build(),
        )
        .setup(|app| {
            let handle = app.handle().clone();

            // Load settings from the config dir (defaults if absent/corrupt).
            let config_dir = handle
                .path()
                .app_config_dir()
                .unwrap_or_else(|_| PathBuf::from("."));
            let settings = settings::load(&config_dir);
            let hotkey_accel = settings.hotkey.clone();
            app.manage(AppState::new(settings, config_dir));

            // Register the global hotkey; fall back to the default if the saved
            // one is somehow invalid.
            if let Err(e) = hotkey::register(&handle, &hotkey_accel) {
                eprintln!("[attest] hotkey '{hotkey_accel}' failed: {e}; using default");
                let _ = hotkey::register(&handle, &model::Settings::default().hotkey);
            }

            build_tray(&handle)?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::generate,
            commands::accept_and_insert,
            commands::cancel_popup,
            commands::get_settings,
            commands::save_settings,
            commands::has_api_key,
            commands::save_api_key,
            commands::delete_api_key,
            commands::open_settings_window,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Attest");
}

fn build_tray(app: &tauri::AppHandle) -> tauri::Result<()> {
    let open = MenuItemBuilder::with_id("open", "Show popup (hotkey)").build(app)?;
    let settings = MenuItemBuilder::with_id("settings", "Settings…").build(app)?;
    let quit = MenuItemBuilder::with_id("quit", "Quit Attest").build(app)?;
    let menu = MenuBuilder::new(app)
        .items(&[&open, &settings, &quit])
        .build()?;

    let mut builder = TrayIconBuilder::new()
        .tooltip("Attest")
        .menu(&menu)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => popup::show_at_cursor(app),
            "settings" => {
                let _ = commands::open_settings_window(app.clone());
            }
            "quit" => app.exit(0),
            _ => {}
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}
