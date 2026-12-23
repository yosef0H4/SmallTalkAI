import { setTransport } from "../src/lib/api";
import { modules } from "../src/lib/modules.svelte";
import type { Config } from "../src/lib/types";
import { ui } from "../src/lib/state.svelte";
import { reading } from "../src/lib/reading-state.svelte";
import type { ReaderHost, Opened } from "../src/lib/reader.svelte";
import { androidConfig, defaultConfig, savedConfig, type SavedConfig } from "./config";
import { readerConfig } from "./reader-config";

/** Answers the desktop Settings server's requests from the Android app. */
type Host = Window & {
  AndroidSettings?: { send(json: string): void };
  receiveReply?: (id: number, result: unknown, error: string | null) => void;
};
const host = window as Host;
let last = 0;
const waiting = new Map<number, { resolve: (value: unknown) => void; reject: (error: Error) => void }>();

export function send(action: string, payload: object = {}) {
  host.AndroidSettings?.send(JSON.stringify({ ...payload, action }));
}

function request<T>(name: string, payload: object = {}, signal?: AbortSignal): Promise<T> {
  const id = ++last;
  return new Promise<T>((resolve, reject) => {
    waiting.set(id, { resolve: resolve as (value: unknown) => void, reject });
    signal?.addEventListener("abort", () => {
      if (waiting.delete(id)) reject(new DOMException("Aborted", "AbortError"));
    }, { once: true });
    host.AndroidSettings?.send(JSON.stringify({ action: name, request: id, body: payload }));
  });
}

/** File pickers, Downloads and the share sheet belong to Android; everything else is the shared Reader page. */
export const readerHost: ReaderHost = {
  record: { dictate: true },
  open: () => opened(request("openFile")),
  save: async (name, text) => (await request<{ path: string }>("saveText", { name, text })).path,
  saveAudio: async (name, text) => (await request<{ path: string }>("saveAudio", { name, text })).path,
  shareAudio: async (name, text) => { await request("shareAudio", { name, text }); },
  cancelAudio: () => request("cancelAudio"),
  share: async (name, text) => { await request("shareText", { name, text }); },
};
export const openShared = () => opened(request("openShared"));
async function opened(answer: Promise<Omit<Opened, "text"> & { text: string | null }>): Promise<Opened | null> {
  const { name, text, extracted } = await answer;
  return text === null ? null : { name, text, extracted };
}

let savedReader: () => object = () => ({});
export function readerFrom(source: () => object) { savedReader = source; }

export function connect(saved: () => SavedConfig) {
  host.receiveReply = (id, result, error) => {
    const entry = waiting.get(id);
    waiting.delete(id);
    if (error !== null) entry?.reject(new Error(error));
    else entry?.resolve(result);
  };
  setTransport(async (path, body, signal) => {
    const input = (body ?? {}) as Record<string, unknown>;
    switch (path) {
      case "/api/state": {
        const keys = await request<Record<string, boolean>>("readerKeys");
        return { ...$state.snapshot(ui.state), config: androidConfig(saved()), config_hash: "",
          cleanup: { compatible_key_saved: keys.cleanup, history: [] } };
      }
      case "/api/cleanup-action": return request("cleanup", input, signal);
      case "/api/defaults": return { config: defaultConfig(saved().speech) };
      case "/api/input-devices": return request("inputDevices");
      case "/api/save": {
        const config = input.config as Config;
        await request("saveConfig", savedConfig(config));
        return { config, config_hash: "", reloaded: true };
      }
      case "/api/keyboard-languages": return request("keyboardLanguages");
      case "/api/reader": {
        const keys = await request<Record<"speech" | "ocr" | "stt", boolean>>("readerKeys");
        return { config: readerConfig(savedReader()), status: null,
          speech_key_saved: keys.speech, ocr_key_saved: keys.ocr, stt_key_saved: keys.stt };
      }
      case "/api/reader-save": {
        await request("saveReader", { config: input.config });
        return { config: input.config };
      }
      case "/api/reader-secrets": {
        // The key belongs to the address on the page, so that is saved first.
        if (reading.config) await request("saveReader", { config: $state.snapshot(reading.config) });
        for (const slot of ["stt", "speech", "ocr"])
          if (input[slot] || input[`clear_${slot}`]) await request("key", { slot, value: input[slot], clear: input[`clear_${slot}`] });
        return {};
      }
      case "/api/reader-status": return request("readerStatus");
      case "/api/reader-action": return request("readerAction", input);
      case "/api/preview-voice": return request("previewVoice", input);
      case "/api/preview-voice-level": return request("previewVoiceLevel", {}, signal);
      case "/api/connection-secret": return request("key", input);
      case "/api/provider-discovery": return request("discover", { ...input, key_slot: input.key_slot ?? (input.feature === "tts" ? "speech" : input.feature) }, signal);
      case "/api/dictation-preview": return request("preview", input, signal);
      case "/api/modules": return { ...$state.snapshot(modules), vulkan_adapters: $state.snapshot(modules.vulkanAdapters) };
      case "/api/webgpu-adapters": return { adapters: modules.vulkanAdapters.map((adapter, index) => ({ index, name: adapter.name, kind: adapter.kind, available: true })) };
      case "/api/assets": return $state.snapshot(modules.assets);
    }
    throw new Error(`Unsupported on Android: ${path}`);
  });
  return () => { delete host.receiveReply; setTransport(undefined); };
}
