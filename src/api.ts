// Thin, typed wrappers around Tauri IPC commands.
import { invoke } from "@tauri-apps/api/core";
import type {
  GenerationResult,
  Settings,
  InsertOutcome,
  AppError,
} from "./types";

/** Normalize whatever Rust throws into an AppError with a message we can show. */
export function toAppError(e: unknown): AppError {
  if (e && typeof e === "object" && "code" in e && "message" in e) {
    return e as AppError;
  }
  return { code: "unknown", message: String(e) };
}

export async function generate(
  input: string,
  genId: number,
  forcedProvider?: string | null
): Promise<GenerationResult> {
  return invoke<GenerationResult>("generate", {
    input,
    genId,
    forcedProvider: forcedProvider ?? null,
  });
}

export async function acceptAndInsert(text: string): Promise<InsertOutcome> {
  return invoke<InsertOutcome>("accept_and_insert", { text });
}

export async function cancelPopup(): Promise<void> {
  return invoke("cancel_popup");
}

export async function getSettings(): Promise<Settings> {
  return invoke<Settings>("get_settings");
}

export async function saveSettings(settings: Settings): Promise<void> {
  return invoke("save_settings", { settings });
}

export async function hasApiKey(): Promise<boolean> {
  return invoke<boolean>("has_api_key");
}

export async function saveApiKey(key: string): Promise<void> {
  return invoke("save_api_key", { key });
}

export async function deleteApiKey(): Promise<void> {
  return invoke("delete_api_key");
}

export async function openSettingsWindow(): Promise<void> {
  return invoke("open_settings_window");
}
