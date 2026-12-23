import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const path = (relative: string) => fileURLToPath(new URL(relative, import.meta.url));
const prompt = /DEFAULT_CLEANUP_PROMPT: &str = r#"([\s\S]*?)"#;/.exec(readFileSync(path("../../../src/config.rs"), "utf8"))?.[1];
if (!prompt) throw Error("src/config.rs has no DEFAULT_CLEANUP_PROMPT");
export default defineConfig({
  root: path("./"),
  publicDir: path("../public"),
  define: { DEFAULT_CLEANUP_PROMPT: JSON.stringify(prompt.replaceAll("\r\n", "\n")) },
  plugins: [svelte()],
  build: {
    outDir: path("../../../android/app/src/main/assets/settings"),
    emptyOutDir: true,
    modulePreload: false,
    assetsInlineLimit: 0,
    cssCodeSplit: false,
  },
});

