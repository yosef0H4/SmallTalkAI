import type { Config } from "../src/lib/types";

/** The shared instructions, read from src/config.rs when this page is built. */
declare const DEFAULT_CLEANUP_PROMPT: string;

/** What the app saves. Its shared settings pages edit these sections of the desktop's config. */
export type SavedConfig = Pick<Config, "speech"> & { [Section in "general" | "audio" | "output" | "cleanup"]?: Partial<Config[Section]> };
export const savedConfig = ({ speech, general, audio, output, cleanup }: Config): SavedConfig => ({ speech, general, audio, output, cleanup });

/** The desktop's defaults for the settings a phone has; the rest completes the shared schema. */
export function androidConfig(saved: SavedConfig): Config {
  const config = complete(saved.speech);
  for (const section of ["general", "audio", "output", "cleanup"] as const) Object.assign(config[section], saved[section]);
  return config;
}

export function defaultConfig(speech: Config["speech"]): Config {
  return complete({ ...speech, idle_worker_timeout_secs: 180, watchdog: { enabled: true, patience_percent: 100 } });
}

function complete(speech: Config["speech"]): Config {
  return {
    schema_version: 10,
    general: {
      enabled: true, recording_mode: "toggle", record_hotkey: "", toggle_delivery_hotkey: "", cancel_hotkey: "",
      toggle_cleanup_hotkey: "", retry_delivery_hotkey: "", show_shortcuts_hotkey: "", show_shortcuts_mode: "press",
      shortcut_reminders: false, linux_hotkey_backend: "auto", capslock_behavior: "preserve_tap",
      start_at_login: false, ui_theme: "auto", ui_language: "auto",
    },
    audio: { preferred_device_id: "", gain: 1, stop_grace_ms: 250 },
    speech,
    output: {
      delivery_mode: "type", enabled_delivery_modes: ["type"], smart_paste_rules: [], paced_typing_enabled: false,
      typing_speed_wpm: 0, preserve_clipboard: true, trailing_space: false, remove_punctuation: false,
      capitalize_i: true, lowercase: false,
    },
    cleanup: {
      enabled: false, provider: "open_ai_compatible", prompt: DEFAULT_CLEANUP_PROMPT, timeout_ms: 30_000, max_output_tokens: 2_048,
      openai_compatible: { base_url: "", model: "", reasoning_effort: "none" },
      chatgpt: { model: "", reasoning_effort: "none" },
      screenshot: { enabled: false, scope: "active_window", excluded_apps: [], max_edge_pixels: 0, jpeg_quality: 0 },
    },
    diagnostics: { log_level: "normal", diagnostic_overlay: false, log_transcripts: false, clipboard_buffer_notices: false },
  };
}
