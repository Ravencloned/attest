//! Tauri command handlers — the IPC surface used by the frontend.

use crate::error::{AppError, AppResult};
use crate::llm::{stream_chat, ChatConfig};
use crate::model::{GenChunk, GenerationResult, InsertOutcome, KeyStatus, Settings};
use crate::popup;
use crate::providers::{registry, route};
use crate::state::{lock_or_recover, AppState};
use crate::{hotkey, platform, secrets, settings as settings_store};
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_log::log;

const EVT_GEN_CHUNK: &str = "attest://gen-chunk";

/// Only the Settings window may touch secrets or persisted settings. The popup
/// renders LLM-derived content, so it gets the least privilege that still
/// works — defense-in-depth if its webview is ever compromised.
fn require_settings_window(window: &tauri::Window) -> AppResult<()> {
    if window.label() == "settings" {
        Ok(())
    } else {
        Err(AppError::Other(
            "This action is only available from the Settings window.".into(),
        ))
    }
}

/// Generate an artifact for `input`, streaming tokens to the popup, then run
/// its proof. Returns the artifact + proof together.
///
/// `gen_id` is the popup's own sequence number for this request (monotonic,
/// starting at 1): every chunk is emitted tagged with it (so the popup can
/// drop strays from an abandoned generation), and the stream aborts
/// server-side as soon as a newer generation or a cancel supersedes it.
#[tauri::command]
pub async fn generate(
    app: AppHandle,
    state: State<'_, AppState>,
    input: String,
    gen_id: u64,
    forced_provider: Option<String>,
) -> AppResult<GenerationResult> {
    let input = input.trim().to_string();
    if input.is_empty() {
        return Err(AppError::Other("Type something to generate.".into()));
    }

    // Claim ownership. If a newer generation (or a cancel) already owns the
    // slot — e.g. this command was delayed in the IPC queue — abort without
    // disturbing it.
    if !state.gen.begin(gen_id) {
        return Err(AppError::Cancelled);
    }

    // Pull config up front (don't hold the settings lock across await).
    let (base_url, model) = {
        let s = lock_or_recover(&state.settings);
        (s.base_url.clone(), s.model.clone())
    };
    if base_url.trim().is_empty() || model.trim().is_empty() {
        return Err(AppError::Other(
            "No model configured. Set a provider and model in Settings.".into(),
        ));
    }
    // Defense-in-depth: even a hand-edited settings.json can't send the key
    // over plaintext HTTP to a public host.
    settings_store::validate_base_url(&base_url)?;
    let api_key = secrets::get_api_key()?; // -> NoApiKey if unset
    let tz = state.resolved_timezone();

    // Route to a provider.
    let route = route(registry(), &input, forced_provider.as_deref())?;
    let provider = route.provider;

    let messages = provider.build_messages(&route.cleaned_input, &tz);
    let cfg = ChatConfig {
        base_url,
        model,
        api_key,
    };

    // Stream generation, forwarding each token to the popup.
    let sink = app.clone();
    let raw = stream_chat(
        &state.http,
        &cfg,
        messages,
        |delta| {
            if let Err(e) = sink.emit_to(
                popup::POPUP_LABEL,
                EVT_GEN_CHUNK,
                GenChunk {
                    id: gen_id,
                    delta: delta.to_string(),
                },
            ) {
                // Streaming keeps working (the full text returns at the end);
                // only the live typing effect is degraded.
                log::warn!("failed to emit gen chunk to popup: {e}");
            }
        },
        || state.gen.is_superseded(gen_id),
    )
    .await?;

    // Parse + PROVE (actually runs; never faked).
    let artifact = provider.parse(&raw, &route.cleaned_input, &tz)?;
    let proof = provider.prove(&artifact);

    Ok(GenerationResult {
        provider_id: provider.id().to_string(),
        artifact,
        proof,
        raw: Some(raw),
    })
}

/// Hide the popup, restore focus to the original window, and insert `text`.
#[tauri::command]
pub async fn accept_and_insert(
    app: AppHandle,
    state: State<'_, AppState>,
    text: String,
) -> AppResult<InsertOutcome> {
    let handle = *lock_or_recover(&state.original_focus);

    // Hide first so focus can return to the target app.
    popup::hide(&app);
    // Do the OS-level work off the UI thread (it sleeps briefly). The text is
    // control-character-checked at the Rust boundary inside insert_text.
    let joined =
        tauri::async_runtime::spawn_blocking(move || platform::insert_text(handle.as_ref(), &text))
            .await;

    match joined {
        // Insertion succeeded by typing/paste — the popup stays hidden.
        Ok(Ok(outcome)) if outcome.method != "clipboard" => Ok(outcome),
        // Text landed on the clipboard but we couldn't auto-insert: the user
        // needs to SEE that, so bring the popup back to show the notice.
        Ok(Ok(outcome)) => {
            popup::reveal(&app);
            Ok(outcome)
        }
        // Real error: re-show the popup so the error panel isn't lost to a
        // hidden window (non-negotiable: nothing fails silently).
        Ok(Err(e)) => {
            popup::reveal(&app);
            Err(e)
        }
        Err(join_err) => {
            popup::reveal(&app);
            Err(AppError::Insert(format!(
                "insertion task failed: {join_err}"
            )))
        }
    }
}

#[tauri::command]
pub fn cancel_popup(app: AppHandle, state: State<'_, AppState>) -> AppResult<()> {
    // Abort any in-flight generation. This raises a monotonic cancel fence,
    // so a racing (late) `generate` can't resurrect a cancelled gen — and
    // future gen ids are unaffected.
    state.gen.cancel_all();
    popup::hide(&app);
    // Best-effort: hand focus back to where it came from.
    if let Some(h) = lock_or_recover(&state.original_focus).as_ref() {
        platform::restore_focus(h);
    }
    Ok(())
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Settings {
    lock_or_recover(&state.settings).clone()
}

#[tauri::command]
pub fn save_settings(
    app: AppHandle,
    window: tauri::Window,
    state: State<'_, AppState>,
    settings: Settings,
) -> AppResult<()> {
    require_settings_window(&window)?;
    settings_store::validate_base_url(&settings.base_url)?;

    // Empty = auto-detect; anything else must be a real IANA zone, or every
    // cron proof would silently fall back and attest times in the wrong zone.
    let tz = settings.timezone.trim();
    if !tz.is_empty() && tz.parse::<chrono_tz::Tz>().is_err() {
        return Err(AppError::Settings(format!(
            "'{tz}' is not a valid IANA timezone (e.g. 'Asia/Kolkata'). Leave it empty to auto-detect."
        )));
    }

    let old_hotkey = lock_or_recover(&state.settings).hotkey.clone();
    settings_store::save(&state.config_dir, &settings)?;

    let new_hotkey = settings.hotkey.clone();
    *lock_or_recover(&state.settings) = settings;

    if new_hotkey != old_hotkey {
        // Re-register; if the new accelerator is invalid, roll back the field
        // so the app keeps a working hotkey and report the problem.
        if let Err(e) = hotkey::register(&app, &new_hotkey) {
            lock_or_recover(&state.settings).hotkey = old_hotkey.clone();
            if let Err(save_err) =
                settings_store::save(&state.config_dir, &lock_or_recover(&state.settings))
            {
                log::warn!("couldn't persist hotkey rollback: {save_err}");
            }
            // Rolling back can itself fail (register() unregisters everything
            // before it errors). NEVER claim a hotkey works when it doesn't.
            return match hotkey::register(&app, &old_hotkey) {
                Ok(()) => Err(AppError::Other(format!(
                    "Couldn't set hotkey '{new_hotkey}': {e}. Kept the previous one."
                ))),
                Err(rollback_err) => {
                    log::error!("hotkey rollback to '{old_hotkey}' also failed: {rollback_err}");
                    Err(AppError::Other(format!(
                        "Couldn't set hotkey '{new_hotkey}': {e}. Restoring '{old_hotkey}' also \
                         failed ({rollback_err}), so NO hotkey is currently bound — choose \
                         another one and save again."
                    )))
                }
            };
        }
    }
    Ok(())
}

#[tauri::command]
pub fn key_status() -> KeyStatus {
    secrets::key_status()
}

#[tauri::command]
pub fn save_api_key(window: tauri::Window, key: String) -> AppResult<()> {
    require_settings_window(&window)?;
    secrets::set_api_key(&key)
}

#[tauri::command]
pub fn delete_api_key(window: tauri::Window) -> AppResult<()> {
    require_settings_window(&window)?;
    secrets::delete_api_key()
}

/// Async on purpose: window creation from a synchronous command handler is a
/// documented deadlock on Windows (the command blocks the main thread the
/// build needs). The tray menu uses [`open_settings_impl`] directly.
#[tauri::command]
pub async fn open_settings_window(app: AppHandle) -> AppResult<()> {
    open_settings_impl(&app)
}

pub fn open_settings_impl(app: &AppHandle) -> AppResult<()> {
    if let Some(win) = app.get_webview_window("settings") {
        if let Err(e) = win.show() {
            log::warn!("settings window show failed: {e}");
        }
        if let Err(e) = win.set_focus() {
            log::warn!("settings window focus failed: {e}");
        }
        return Ok(());
    }
    WebviewWindowBuilder::new(app, "settings", WebviewUrl::App("index.html".into()))
        .title("Attest Settings")
        .inner_size(680.0, 660.0)
        .min_inner_size(520.0, 480.0)
        .center()
        .resizable(true)
        .build()
        .map_err(|e| AppError::Other(format!("couldn't open settings: {e}")))?;
    Ok(())
}
