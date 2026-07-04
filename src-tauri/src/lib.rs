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
use tauri::menu::{MenuBuilder, MenuItemBuilder};
use tauri::tray::TrayIconBuilder;
use tauri::Manager;
use tauri_plugin_global_shortcut::ShortcutState;
use tauri_plugin_log::log;
use tauri_plugin_log::{RotationStrategy, Target, TargetKind};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Rotating file log in the app log dir — release builds have no console,
    // so this is the only trace of hotkey/popup/insert failures. Keep stdout
    // in debug builds for development. NEVER log key material or request
    // bodies (they can embed the Bearer header).
    let mut log_targets = vec![Target::new(TargetKind::LogDir {
        file_name: Some("attest".into()),
    })];
    if cfg!(debug_assertions) {
        log_targets.push(Target::new(TargetKind::Stdout));
    }

    tauri::Builder::default()
        .plugin(
            tauri_plugin_log::Builder::new()
                .targets(log_targets)
                .rotation_strategy(RotationStrategy::KeepOne)
                .max_file_size(1_000_000)
                .level(log::LevelFilter::Info)
                .build(),
        )
        .plugin(tauri_plugin_opener::init())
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
            // If the platform can't give us a config dir (very rare), fall
            // back to a stable per-user location — never the process CWD,
            // which changes with how the app is launched.
            let config_dir = handle
                .path()
                .app_config_dir()
                .ok()
                .or_else(|| handle.path().home_dir().ok().map(|h| h.join(".attest")))
                .unwrap_or_else(|| std::env::temp_dir().join("attest"));
            let settings = settings::load(&config_dir);
            let hotkey_accel = settings.hotkey.clone();
            app.manage(AppState::new(settings, config_dir));

            // Register the global hotkey; fall back to the default if the
            // saved one is invalid. If BOTH fail, the app would be a tray icon
            // that never responds — say so where the user will see it.
            let mut hotkey_error: Option<String> = None;
            if let Err(e) = hotkey::register(&handle, &hotkey_accel) {
                log::warn!("hotkey '{hotkey_accel}' failed: {e}");
                let default_hotkey = model::Settings::default().hotkey;
                let retry = if hotkey_accel != default_hotkey {
                    hotkey::register(&handle, &default_hotkey)
                } else {
                    Err(e)
                };
                if let Err(e) = retry {
                    log::error!("no global hotkey could be registered: {e}");
                    hotkey_error = Some(e);
                }
            }

            build_tray(&handle, hotkey_error.is_some())?;

            // As the popup grows (frontend autosize), slide it back inside the
            // monitor work area so the proof panel and Accept button can never
            // expand past the screen edge.
            if let Some(popup_win) = app.get_webview_window(popup::POPUP_LABEL) {
                let win = popup_win.clone();
                popup_win.on_window_event(move |event| {
                    if matches!(event, tauri::WindowEvent::Resized(_)) {
                        popup::reclamp(&win);
                    }
                });
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::generate,
            commands::accept_and_insert,
            commands::cancel_popup,
            commands::get_settings,
            commands::save_settings,
            commands::key_status,
            commands::providers_meta,
            commands::save_api_key,
            commands::delete_api_key,
            commands::open_settings_window,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Attest");
}

fn build_tray(app: &tauri::AppHandle, hotkey_broken: bool) -> tauri::Result<()> {
    let open = MenuItemBuilder::with_id("open", "Show popup (hotkey)").build(app)?;
    let settings = MenuItemBuilder::with_id("settings", "Settings…").build(app)?;
    let quit = MenuItemBuilder::with_id("quit", "Quit Attest").build(app)?;
    let menu = MenuBuilder::new(app)
        .items(&[&open, &settings, &quit])
        .build()?;

    let tooltip = if hotkey_broken {
        "Attest — global hotkey failed to register. Open Settings to pick another."
    } else {
        "Attest"
    };
    let mut builder = TrayIconBuilder::new()
        .tooltip(tooltip)
        .menu(&menu)
        .on_menu_event(|app, event| match event.id().as_ref() {
            // Opened from the tray, the "previously focused window" is the
            // taskbar — not a real insertion target, so don't capture one.
            "open" => popup::show_from_tray(app),
            "settings" => {
                if let Err(e) = commands::open_settings_impl(app) {
                    log::error!("couldn't open the Settings window from the tray: {e}");
                }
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
