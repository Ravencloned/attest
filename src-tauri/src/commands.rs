//! Tauri command handlers — the IPC surface used by the frontend.

use crate::error::{AppError, AppResult};
use crate::llm::{stream_chat, ChatConfig};
use crate::model::{
    Artifact, GenChunk, GenerationResult, InsertOutcome, KeyStatus, Proof, ProviderMeta, Settings,
};
use crate::popup;
use crate::providers::{registry, route, Provider};
use crate::state::{lock_or_recover, AppState};
use crate::{hotkey, platform, secrets, settings as settings_store};
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_log::log;

const EVT_GEN_CHUNK: &str = "attest://gen-chunk";

/// Hard cap on how long a proof may run before we refuse to attest.
const PROOF_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// Run `provider.prove(artifact)` on a blocking thread with a hard timeout.
///
/// Proofs execute model-shaped programs (jq especially) that can be
/// pathologically slow — e.g. `reduce range(0; 1e10) as $x (0; .+1)` or
/// `last(repeat(.))` — so never run them inline on a tokio worker: that would
/// pin the runtime and hang the popup with no way to Esc out. On timeout the
/// artifact comes back with an honest unverified proof — refusing to verify
/// is honest; hanging (or faking success) is not.
///
/// Residual limitation: a timed-out proof thread lingers until its
/// computation actually ends (threads can't be killed safely). Full
/// containment would need running proofs in a subprocess.
async fn prove_with_timeout(
    provider: &'static dyn Provider,
    artifact: &Artifact,
    timeout: std::time::Duration,
) -> Proof {
    let proof_artifact = artifact.clone();
    match tokio::time::timeout(
        timeout,
        tauri::async_runtime::spawn_blocking(move || provider.prove(&proof_artifact)),
    )
    .await
    {
        Ok(Ok(proof)) => proof,
        Ok(Err(join_err)) => {
            log::error!("proof task failed: {join_err}");
            Proof::unverified(
                "proof",
                format!("'{}'", artifact.content),
                format!(
                    "The proof task failed to complete ({join_err}) — refusing to claim this \
                     output is verified."
                ),
            )
        }
        Err(_elapsed) => Proof::unverified(
            "proof",
            format!("'{}'", artifact.content),
            format!(
                "The proof did not finish within {} seconds — refusing to claim this output is \
                 verified. The program may loop forever or be extremely slow.",
                timeout.as_secs()
            ),
        ),
    }
}

/// Construction-time gate: no artifact whose content contains a control or
/// invisible/directional character may EVER leave `generate` — by any path.
///
/// The Accept path re-validates inside `platform::insert_text`, but the
/// popup's Copy button ships `artifact.content` to the clipboard directly,
/// and the popup renders content collapsed (an embedded newline is invisible
/// there and EXECUTES when pasted into a terminal). So the defense must sit
/// at the source, with the exact same rule set as insertion
/// ([`platform::unsafe_content_char`]) — a hostile artifact is rejected
/// before it can reach the UI, the proof runner, or the clipboard.
fn validate_generated(artifact: &Artifact) -> AppResult<()> {
    if let Some(c) = platform::unsafe_content_char(&artifact.content) {
        return Err(AppError::MalformedOutput(format!(
            "the model produced an artifact containing control characters (U+{:04X}). Attest \
             artifacts are single-line and visually honest; refusing to display or prove it.",
            c as u32
        )));
    }
    Ok(())
}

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

    // Parse, gate, then PROVE (actually runs; never faked). The gate comes
    // BEFORE the proof: a control-character artifact must never reach the
    // proof runner, the popup, or the clipboard.
    let artifact = provider.parse(&raw, &route.cleaned_input, &tz)?;
    validate_generated(&artifact)?;
    let proof = prove_with_timeout(provider, &artifact, PROOF_TIMEOUT).await;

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

/// Registry-derived provider metadata so the popup's badge, example chips
/// and prefix detection stay in lockstep with what is actually registered —
/// adding a provider never requires a hardcoded frontend mirror.
#[tauri::command]
pub fn providers_meta() -> Vec<ProviderMeta> {
    registry()
        .iter()
        .map(|p| ProviderMeta {
            id: p.id().to_string(),
            aliases: p.aliases().iter().map(|a| a.to_string()).collect(),
            hint: p.hint().to_string(),
            example: p.example().to_string(),
        })
        .collect()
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

#[cfg(test)]
mod tests {
    use super::{prove_with_timeout, validate_generated};
    use crate::error::AppResult;
    use crate::llm::Message;
    use crate::model::{Artifact, Proof};
    use crate::providers::Provider;
    use std::time::Duration;

    /// Prover that sleeps for `delay` before returning a verified proof —
    /// stands in for a pathological jq program pinning a CPU.
    struct TimedProver {
        delay: Duration,
    }

    impl Provider for TimedProver {
        fn hint(&self) -> &'static str {
            "test"
        }

        fn example(&self) -> &'static str {
            "test"
        }

        fn id(&self) -> &'static str {
            "timed"
        }
        fn detect(&self, _input: &str) -> f32 {
            0.0
        }
        fn build_messages(&self, _input: &str, _tz: &str) -> Vec<Message> {
            Vec::new()
        }
        fn parse(&self, _raw: &str, _input: &str, _tz: &str) -> AppResult<Artifact> {
            unreachable!("not exercised by these tests")
        }
        fn prove(&self, _artifact: &Artifact) -> Proof {
            std::thread::sleep(self.delay);
            Proof::verified("timed", "ran to completion", Vec::new())
        }
    }

    /// Leak a prover to get the `&'static dyn Provider` the registry normally
    /// provides (test-only; a few bytes per test run).
    fn leaked(delay: Duration) -> &'static dyn Provider {
        Box::leak(Box::new(TimedProver { delay }))
    }

    fn artifact() -> Artifact {
        Artifact::new("timed", "reduce range(0; 1e10) as $x (0; .+1)", "spin")
    }

    #[test]
    fn fast_proof_passes_through_untouched() {
        let proof = tauri::async_runtime::block_on(prove_with_timeout(
            leaked(Duration::ZERO),
            &artifact(),
            Duration::from_secs(5),
        ));
        assert!(proof.verified);
        assert_eq!(proof.kind, "timed");
    }

    #[test]
    fn hung_proof_times_out_as_honestly_unverified() {
        // 2s sleep vs 100ms budget: the call must return promptly (the
        // lingering thread is the documented residual limitation).
        let start = std::time::Instant::now();
        let proof = tauri::async_runtime::block_on(prove_with_timeout(
            leaked(Duration::from_secs(2)),
            &artifact(),
            Duration::from_millis(100),
        ));
        assert!(start.elapsed() < Duration::from_secs(2));
        assert!(!proof.verified);
        assert_eq!(proof.kind, "proof");
        // The refusal must carry the artifact content and say WHY.
        assert!(proof.summary.contains("reduce range(0; 1e10)"));
        assert!(proof.error.as_deref().unwrap().contains("did not finish"));
    }

    #[test]
    fn parsed_artifact_with_embedded_newline_never_reaches_proof() {
        // The copy-path bypass: a regex with an internal newline compiles,
        // passes its own tests, and renders collapsed in the popup — but a
        // paste into a terminal executes the second line. `generate` runs
        // `validate_generated(&artifact)?` immediately after parse, so this
        // error returns BEFORE `prove_with_timeout` is ever awaited.
        let bad = Artifact::new("regex", "^ok$\nrm -rf /", "looks innocent when collapsed");
        let err = validate_generated(&bad).unwrap_err();
        let v = serde_json::to_value(&err).unwrap();
        assert_eq!(v["code"], "malformed_output");
        let msg = v["message"].as_str().unwrap();
        assert!(
            msg.contains("U+000A"),
            "must name the offending char: {msg}"
        );
        assert!(msg.contains("control characters"));
    }

    #[test]
    fn trojan_source_and_zero_width_artifacts_are_rejected_at_construction() {
        // Same rule set as insertion — bidi controls and invisibles must be
        // stopped at the source, not just at the Accept boundary.
        for content in ["user_\u{202E}exe.txt", "in\u{200B}visible", "bom\u{FEFF}"] {
            let bad = Artifact::new("regex", content, "sneaky");
            let err = validate_generated(&bad).unwrap_err();
            let v = serde_json::to_value(&err).unwrap();
            assert_eq!(v["code"], "malformed_output", "{content:?}");
        }
    }

    #[test]
    fn honest_unicode_artifacts_pass_the_construction_gate() {
        // The gate applies to CONTENT only; explanations may hold anything.
        let a = Artifact::new(
            "regex",
            "^café-日本語$",
            "matches café or 日本語 🎉\nwith a multi-line explanation",
        );
        assert!(validate_generated(&a).is_ok());
        assert!(validate_generated(&Artifact::new("cron", "0 18 * * 1-5", "")).is_ok());
    }
}
