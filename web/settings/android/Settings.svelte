<script lang="ts">
  import { onMount, untrack } from "svelte";
  import App from "../src/App.svelte";
  import Models from "../src/pages/Models.svelte";
  import General from "../src/pages/General.svelte";
  import Dictation from "../src/pages/Audio.svelte";
  import Reading from "../src/pages/Reading.svelte";
  import Cleanup from "../src/pages/Cleanup.svelte";
  import System from "../src/pages/Advanced.svelte";
  import { searchEntries } from "../src/lib/settings";
  import catalog from "../../../assets/catalog/modules.json";
  import recommended from "../../../assets/catalog/recommended.json";
  import { reader } from "../src/lib/reader.svelte";
  import { reading, loadReading } from "../src/lib/reading-state.svelte";
  import Combo from "../src/components/Combo.svelte";
  import Group from "../src/components/Group.svelte";
  import { modules, type Feature, type LanguageTools, type Runtime } from "../src/lib/modules.svelte";
  import { markDirty, notice, ui } from "../src/lib/state.svelte";
  import type { Config, Page, SettingsState } from "../src/lib/types";
  import { connect, openShared, readerFrom, readerHost, send } from "./bridge.svelte";
  import { androidConfig, savedConfig, type SavedConfig } from "./config";

  type Model = {file: string; family: string; engine: string; languages: string[]; quant: string; mb: number; installed: boolean};
  type Toggle = "autoStart" | "autoReturn" | "haptics" | "moveByWords" | "deleteWords";
  type State = Record<Toggle, boolean> & {
    lang: "en" | "ar"; labels: Record<string, string>; mic: boolean; keyboard: boolean; floatingAllowed: boolean; floating: boolean;
    models: Model[]; languages: string[]; allLanguages: string[];
    config: SavedConfig; speechRevision: number;
    downloading: string | null; queued: string[]; downloadedBytes: number; downloadTotalBytes: number;
    readerAssets: { id: string; bytes: number; installed: boolean }[]; reader: object; readerRevision: number; readOnOpen: boolean;
    shared: { id: number; name: string; aloud: boolean } | null; showReader: boolean; extracting: boolean;
    notice?: string; error: string; theme: string; gpu: boolean; gpuError: string; talkMode: string; cleanupKey: boolean;
  };
  let phone = $state<State>();
  let revision = -1;
  let saved = "";
  let readerRevision = -1;
  let savedReader = "";
  let sharedId = 0;
  let loaded = $state(false);
  readerFrom(() => phone?.reader ?? {});

  /** Voices and recognition models come from the same catalog as on the desktop. */
  const recommendation = (id: string) => {
    const reason = recommended.find(entry => entry.id === id)?.reason ?? null;
    return { recommended: reason !== null, recommendation: reason };
  };
  const readerModels = (assets: State["readerAssets"]) => catalog.models.flatMap(model => {
    const asset = assets.find(entry => entry.id === model.asset);
    return asset ? [{ id: model.id, feature: model.feature as Feature, engine: model.engine, label: model.label, languages: model.languages,
      asset: model.asset, installed: asset.installed, ...recommendation(model.id), size_mb: asset.bytes / 1024 / 1024,
      benchmark_score: "benchmark_score" in model ? model.benchmark_score as number : null }] : [];
  });
  const readerRuntime = (id: string, feature: Feature, engine: string, backend = "cpu"): Runtime => ({
    id, feature, engine, backend, label: "ONNX Runtime", asset: null, installed: true, bundled: true, default: backend === "cpu", directory: `android/${id}`,
  });

  const runtime = (engine: string, backend: string, label: string): Runtime => ({
    id: `${engine}-${backend}`, feature: "stt", engine, backend, label, asset: null, installed: true, bundled: true,
    default: engine === "crispasr" && backend === "cpu", directory: `android/${engine}-${backend}`,
  });

  function useConfig(value: SavedConfig, languages: string[]) {
    const config = androidConfig(value);
    saved = JSON.stringify(savedConfig(config));
    ui.config = config;
    ui.baseline = JSON.parse(JSON.stringify(config));
    ui.state = {
      config, config_hash: "", platform: "android", service_online: true, models: [], microphones: [],
      cleanup: { compatible_key_saved: phone?.cleanupKey ?? false, history: [] },
      ui_localization: { system_locale: phone?.lang ?? "en", locale: phone?.lang ?? "en", direction: phone?.lang === "ar" ? "rtl" : "ltr" },
      keyboard_languages: { available: true, message: "", languages: languages.map(id => ({ id, name: id })) },
    } satisfies SettingsState;
    ui.ready = true;
    markDirty();
  }

  onMount(() => {
    const host = window as Window & { receiveSettings?: (value: State) => void };
    const disconnect = connect(() => savedConfig($state.snapshot(ui.config!) as Config));
    host.receiveSettings = (value) => {
      phone = value;
      modules.models = [...value.models.map(entry => ({
        id: entry.file, feature: "stt" as Feature, engine: entry.engine, asset: entry.file as string | null,
        label: `${entry.engine === "parakeet" && !entry.family.startsWith("Lemura") ? "Parakeet " : ""}${entry.family} ${entry.quant.toUpperCase()}`,
        languages: entry.languages, installed: entry.installed, ...recommendation(entry.file),
        size_mb: entry.mb,
      })), ...readerModels(value.readerAssets)];
      modules.runtimes = [
        readerRuntime("sherpa-cpu", "tts", "sherpa"), readerRuntime("paddle-cpu", "ocr", "paddleocr"),
        runtime("crispasr", "cpu", "CrispASR"),
        ...(value.gpu ? [readerRuntime("sherpa-webgpu", "tts", "sherpa", "webgpu"), readerRuntime("paddle-webgpu", "ocr", "paddleocr", "webgpu"),
          runtime("crispasr", "vulkan", "CrispASR")] : []),
        ...(value.models.some(entry => entry.engine === "parakeet") ? [runtime("parakeet", "cpu", "Parakeet")] : []),
      ];
      modules.vulkanAdapters = value.gpu ? [{ id: "gpu", name: "GPU", vendor_id: 0, kind: 1 }] : [];
      modules.assets = {
        assets: modules.models.map(entry => ({id: entry.id, label: entry.label, kind: "model",
          bytes: (entry.size_mb ?? 0) * 1024 * 1024, installed: entry.installed, available: true, directory: "", dependencies: []})),
        progress: {id: value.downloading ?? "", phase: value.downloading ? value.extracting ? "extracting" : "downloading" : "idle",
          downloaded: value.downloadedBytes, total: value.downloadTotalBytes, error: ""},
        jobs: [...(value.downloading ? [value.downloading] : []), ...value.queued].map((id, index) => ({id,
          phase: value.downloading && index === 0 ? value.extracting ? "extracting" : "downloading" : "queued", error: "",
          downloaded: index ? 0 : value.downloadedBytes, total: index ? 0 : value.downloadTotalBytes})),
      };
      const root = document.documentElement;
      root.dataset.settingsPlatform = "android";
      root.lang = value.lang;
      root.dir = value.lang === "ar" ? "rtl" : "ltr";
      root.dataset.theme = value.theme;
      // The page owns these settings; the app only replaces them after changing them itself.
      if (value.speechRevision !== revision) {
        revision = value.speechRevision;
        useConfig(value.config, value.languages);
      } else if (ui.state?.keyboard_languages) {
        ui.state.keyboard_languages.languages = value.languages.map(id => ({ id, name: id }));
      }
      if (ui.state) ui.state.ui_localization = { system_locale: value.lang, locale: value.lang, direction: value.lang === "ar" ? "rtl" : "ltr" };
      if (value.readerRevision !== readerRevision) {
        readerRevision = value.readerRevision;
        reading.config = null;
        void loadReading().then(() => { savedReader = JSON.stringify(reading.config); });
      }
      if (reader.readOnOpen !== value.readOnOpen && !loaded) reader.readOnOpen = value.readOnOpen;
      loaded = true;
      if (value.showReader) ui.page = "general";
      if (value.shared && value.shared.id !== sharedId) {
        sharedId = value.shared.id;
        ui.page = "general";
        reader.incoming = { name: value.shared.name, open: openShared, aloud: value.shared.aloud };
      }
      if (value.notice) notice(value.notice, "success");
    };
    send("read");
    return () => { delete host.receiveSettings; disconnect(); };
  });

  // Phone settings apply at once, without a Save button.
  $effect(() => {
    if (!ui.config) return;
    const config = JSON.stringify(savedConfig(ui.config));
    if (config === saved) return;
    saved = config;
    send("saveConfig", { body: JSON.parse(config) });
    untrack(() => {
      ui.baseline = JSON.parse(JSON.stringify(ui.config));
      markDirty();
    });
  });

  $effect(() => {
    const config = JSON.stringify(reading.config);
    // Reading every value first keeps this effect watching them, also before the first load finishes.
    if (!reading.config || !savedReader || config === savedReader) return;
    savedReader = config;
    send("saveReader", { request: 0, body: { config: JSON.parse(config) } });
    reading.baseline = config;
  });
  $effect(() => { if (loaded && phone && reader.readOnOpen !== phone.readOnOpen) send("readOnOpen", { value: reader.readOnOpen }); });

  const isReader = (id: string) => phone?.readerAssets.some(asset => asset.id === id);
  const languageTools: LanguageTools = $derived({
    addable: (phone?.allLanguages ?? []).filter(code => !phone?.languages.includes(code)),
    removable: (phone?.languages.length ?? 0) > 1 ? phone!.languages : [],
    add: code => send("addLanguage", { value: code }),
    remove: code => send("removeLanguage", { value: code }),
  });
  /** The desktop's settings that a phone has too, for "Find a setting". */
  const shared = ["general.ui_", "audio.", "output.trailing_space", "output.remove_punctuation", "output.lowercase", "output.capitalize_i",
    "reading.", "tts.voice", "tts.steps", "tts.processing_mode", "speech.idle_worker_timeout_secs", "speech.watchdog.",
    "cleanup.enabled", "cleanup.openai_compatible.", "cleanup.timeout_ms", "cleanup.max_output_tokens", "cleanup.prompt"];
  function label(key: string) { return phone?.labels[key] ?? key; }
</script>

{#snippet toggle(key: Toggle, message: string, disabled = false)}
  <label class="field" class:field-disabled={disabled}>
    <span>{label(message)}</span>
    <input type="checkbox" role="switch" checked={phone?.[key] ?? false} {disabled}
      onchange={(event) => send(key, { value: event.currentTarget.checked })} />
  </label>
{/snippet}

{#snippet pageContent(page: Page)}
{#if phone}
  {#if page === "general"}
    <General host={readerHost}>
      <div data-setting-path="android.screen"><Group title={label("android.setup.screen")} icon="screen">
        <p class="note">{label("android.setup.screenHint")}</p>
        <div class="field"><span>{label(!phone.floatingAllowed ? "android.setup.screenOff" : phone.floating ? "android.setup.screenShown" : "android.setup.screenOn")}</span>
          <button type="button" onclick={() => send("floating")}>{label(!phone.floatingAllowed ? "android.setup.screenEnable" : phone.floating ? "android.setup.screenHide" : "android.setup.screenShow")}</button>
        </div>
        {#if !phone.floatingAllowed}
          <div class="field"><span>{label("android.setup.screenRestricted")}</span>
            <button type="button" onclick={() => send("appInfo")}>{label("android.setup.appInfo")}</button>
          </div>
        {/if}
      </Group></div>
    <div data-setting-path="android.keyboard"><Group title={label("android.setup.keyboard")} icon="keyboard" onreset={() => send("reset", { value: "keyboard" })}>
      <div class="field"><span>{label(phone.mic ? "android.setup.micReady" : "android.setup.micMissing")}</span>
        {#if !phone.mic}<button type="button" onclick={() => send("mic")}>{label("android.setup.grantMic")}</button>{/if}
      </div>
      <div class="field"><span>{label(phone.keyboard ? "android.setup.keyboardReady" : "android.setup.keyboardMissing")}</span>
        <button type="button" onclick={() => send(phone?.keyboard ? "chooseKeyboard" : "enableKeyboard")}>
          {label(phone.keyboard ? "android.setup.chooseKeyboard" : "android.setup.enableKeyboard")}
        </button>
      </div>
      <label class="field entry"><span>{label("android.setup.try")}</span>
        <input type="text" placeholder={label("android.setup.tryHint")} />
      </label>
      <Combo selectOnly path="android.talk_mode" label={label("android.setup.talkMode")} value={phone.talkMode}
        items={["both", "toggle", "hold"].map(value => ({value, label: label(`android.setup.talk_${value}`)}))}
        onselect={value => send("talkMode", { value })} />
      {@render toggle("autoStart", "android.setup.autoStart", phone.talkMode === "hold")}
      {@render toggle("autoReturn", "android.setup.autoReturn")}
      {@render toggle("moveByWords", "android.setup.moveByWords")}
      {@render toggle("deleteWords", "android.setup.deleteWords")}
      {@render toggle("haptics", "android.setup.haptics")}
    </Group>

    </div>
    </General>
  {:else if page === "models"}
    {#if phone.gpuError}<p class="note failed" role="status" dir="auto">{phone.gpuError}</p>{/if}
    <Models local={{ busy: false, languages: languageTools,
      download: id => send(isReader(id) ? "downloadReader" : "download", { value: id }), cancel: id => send("cancelDownload", { value: id }),
      remove: id => send(isReader(id) ? "removeReader" : "removeModel", { value: id }), unload: () => send("unload") }} />
  {:else if page === "audio"}<Dictation />
  {:else if page === "reading"}<Reading />
  {:else if page === "cleanup"}<Cleanup />
  {:else if page === "advanced"}
    <System />
    <div data-setting-path="android.log"><Group title={label("android.setup.log")} icon="diagnostics">
      <p class="note">{label("android.setup.logHint")}</p>
      {#if phone.gpuError}<p class="note failed" dir="auto">{phone.gpuError}</p>{/if}
      <div class="log-actions">
        <button type="button" onclick={() => send("copyLog")}>{label("android.setup.copyLog")}</button>
        <button type="button" onclick={() => send("shareLog")}>{label("android.setup.shareLog")}</button>
      </div>
    </Group></div>
  {/if}
  {#if phone.error}<p class="error" role="alert">{phone.error}</p>{/if}
{/if}
{/snippet}

{#if phone}
  <App embedded={{ ready: true, pages: ["general", "audio", "reading", "models", "cleanup", "advanced"], content: pageContent, search: [
    { page: "general", label: label("android.setup.screen"), path: "android.screen", aliases: "floating overlay on top box screenshot copied text any app" },
    { page: "general", label: label("android.setup.keyboard"), path: "android.keyboard" },
    { page: "general", label: label("android.setup.talkMode"), path: "android.talk_mode" },
    { page: "advanced", label: label("android.setup.log"), path: "android.log" },
    ...searchEntries.filter(entry => shared.some(path => entry.path.startsWith(path))),
    { page: "general", label: "reader.title", path: "converter", aliases: "read aloud text image audio file record share" },
    { page: "models", label: "ui.mode.a7b93d", path: "stt.mode", aliases: "follow keyboard one model language" },
    { page: "models", label: "settings.run_model", path: "speech.provider", aliases: "remote local OpenAI server" },
    { page: "models", label: "processing.mode", path: "speech.processing_mode", aliases: "chunked one shot" },
    { page: "models", label: "module.search_models", path: "model-search", aliases: "download" },
  ] }} />
{/if}

<style>
  .entry { display: grid; grid-template-columns: minmax(0, 1fr); gap: .35rem; }
  input { max-width: 100%; }
  .note { margin: 0 0 .75rem; overflow-wrap: anywhere; }
  .failed { color: var(--danger); }
  .log-actions { display: flex; flex-wrap: wrap; gap: .5rem; }
  .error { position: sticky; bottom: 0; padding: .75rem; background: var(--paper); }
  /* While typing, the phone's keyboard needs the room of the page buttons. */
  @media (max-height: 620px) {
    :global(html:has(main :is(textarea, input:not([type="checkbox"], [type="range"])):focus) nav) { display: none; }
  }
</style>
