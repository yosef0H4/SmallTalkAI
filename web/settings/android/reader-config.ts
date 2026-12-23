import { emptyBinding } from "../src/lib/modules.svelte";
import type { ReaderConfig } from "../src/lib/reader";

/** What phones use of the shared reader config; the shared core fills in the rest (reader-core/src/config.rs). */
const defaults = () => ({
  revision: 1,
  speech: { processing_mode: "chunked", speed: 1, selection: { mode: "single_model", single: emptyBinding(), languages: {} },
    provider: { kind: "local_kokoro" }, fallback_to_local: true },
  ocr: { selection: { mode: "single_model", single: emptyBinding(), languages: {} },
    provider: { kind: "local_paddle" }, fallback_to_local: true, idle_timeout_secs: 300 },
  playback: { keep_warm_seconds: 300 },
  privacy: { read_private_copies: false },
});

type Tree = Record<string, unknown>;
const isTree = (value: unknown): value is Tree => !!value && typeof value === "object" && !Array.isArray(value);
function merge(base: Tree, saved: Tree): Tree {
  for (const [key, value] of Object.entries(saved)) base[key] = isTree(value) && isTree(base[key]) ? merge(base[key], value) : value;
  return base;
}
export const readerConfig = (saved: object) => merge(defaults(), saved as Tree) as unknown as ReaderConfig;
