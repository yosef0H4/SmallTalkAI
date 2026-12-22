<script lang="ts">
  import { onMount } from "svelte";
  import { api } from "../lib/api";
  import { t } from "../lib/i18n";
  import { notice, save as saveSettings, ui } from "../lib/state.svelte";
  import { accepted, localHost, reader, readFile, type Opened, type ReaderHost } from "../lib/reader.svelte";
  import Group from "./Group.svelte";
  import Icon from "./Icon.svelte";
  let { host = localHost }: { host?: ReaderHost } = $props();
  type Status = { state?: string; sentence_text?: string; error?: string } | null;
  let status = $state<Status>(null);
  /** Only the phone reports this; its audio files are made in the background. */
  let progress = $state<{ done: number; total: number } | null>(null);
  let working = $state("");
  let dragging = $state(false);
  let match = $state(0);
  let picker: HTMLInputElement;
  let editor: HTMLTextAreaElement;
  let finder: HTMLInputElement;
  const playing = $derived(["preparing", "reading"].includes(status?.state ?? ""));
  const paused = $derived(status?.state === "paused");
  const active = $derived(playing || paused);
  const making = $derived(reader.making || !!progress);
  const matches = $derived.by(() => {
    const needle = reader.query.trim().toLowerCase();
    const found: number[] = [];
    if (!needle) return found;
    const text = reader.text.toLowerCase();
    for (let at = text.indexOf(needle); at >= 0 && found.length < 9999; at = text.indexOf(needle, at + needle.length)) found.push(at);
    return found;
  });

  function failed(error: unknown) { notice(t("reading.failed"), "error", String(error instanceof Error ? error.message : error)); }
  async function refresh() {
    const wasActive = active;
    const answer = await api<{ status: Status; making?: typeof progress }>("/api/reader-status");
    status = answer.status;
    progress = answer.making ?? null;
    if (wasActive && status?.state === "idle" && status.error) failed(status.error);
  }
  async function act(action: string) {
    try {
      if (action === "read_text") status = { state: "preparing" };
      await api("/api/reader-action", { action, text: action === "read_text" ? reader.text : "" });
      await refresh();
    } catch (error) { status = null; failed(error); }
  }
  async function take(name: string, open: () => Promise<Opened | null>, aloud?: boolean) {
    if (working) return;
    working = name;
    try {
      const opened = await open();
      if (!opened) return;
      if (!opened.text.trim()) { notice(t("reader.no_text"), "info"); return; }
      reader.text = opened.text;
      reader.name = opened.name;
      // A recording was just heard; its text is what was wanted.
      if (aloud ?? (reader.readOnOpen && opened.extracted !== "audio")) await act("read_text");
    } catch (error) { failed(error); }
    finally { working = ""; }
  }
  // ---- Recording ----
  let session = $state<number | null>(null);
  let recordBusy = $state(false);
  let waveform = $state("");
  /** With one model per keyboard language, uses the interface language's model. */
  const spoken = () => {
    const speech = ui.config?.speech;
    if (speech?.selection_mode !== "follow_keyboard") return "single";
    const languages = Object.keys(speech.language_models).filter(code => speech.language_models[code]);
    const wanted = [document.documentElement.lang, speech.fallback_language ?? ""].find(code => languages.includes(code));
    return wanted ?? languages[0] ?? "single";
  };
  const recordRequest = (action: string, session_id: number, signal?: AbortSignal, keepalive = false) =>
    api<{ text: string; waveform: string }>("/api/dictation-preview", { action, session_id, language: spoken(), ...host.record }, signal, keepalive);
  const cancelRecording = () => { if (session !== null) void recordRequest("cancel", session, undefined, true).catch(() => {}); };
  /** Adds what was said to the text, so several recordings can follow each other. */
  async function record() {
    recordBusy = true;
    const current = session;
    try {
      if (current === null) {
        if (ui.dirty) { await saveSettings(); if (ui.dirty) return; }
        if (active) await act("stop");
        const id = crypto.getRandomValues(new Uint32Array(1))[0] + 2 ** 52;
        await recordRequest("start", id);
        session = id;
      } else {
        const said = (await recordRequest("stop", current)).text.trim();
        if (said) reader.text = reader.text.trim() ? `${reader.text.trimEnd()}\n${said}` : said;
        else notice(t("reader.no_text"), "info");
      }
    } catch (error) { failed(error); }
    finally {
      if (current !== null) session = null;
      waveform = "";
      recordBusy = false;
    }
  }
  $effect(() => {
    if (session === null || recordBusy) return;
    const id = session;
    const controller = new AbortController();
    let timer: ReturnType<typeof setTimeout>;
    const read = async () => {
      try {
        const answer = await recordRequest("waveform", id, controller.signal);
        if (controller.signal.aborted) return;
        waveform = answer.waveform;
        timer = setTimeout(read, 80);
      } catch { waveform = ""; }
    };
    void read();
    return () => { controller.abort(); clearTimeout(timer); };
  });
  const takeFile = (file?: File | null) => { if (file) void take(file.name, () => readFile(file)); };
  function openFile() {
    if (host.open) void take(" ", host.open);
    else picker.click();
  }
  function go(step: number) {
    if (!matches.length) return;
    match = (match + step + matches.length) % matches.length;
    const at = matches[match];
    // Focusing after moving the selection is what scrolls it into view.
    editor.setSelectionRange(at, at + reader.query.trim().length);
    editor.blur();
    editor.focus();
    finder.focus();
  }
  async function copy() {
    try { await navigator.clipboard.writeText(reader.text); }
    catch { editor.select(); document.execCommand("copy"); }
    notice(t("reader.copied"), "success");
  }
  const title = () => reader.name || reader.text.trim().split(/\s+/).slice(0, 6).join(" ").slice(0, 60) || "SmallTalkAI";
  const fileName = () => `${title()}.txt`;
  async function makeAudio(share: boolean) {
    if (making) return;
    reader.making = true;
    try {
      if (share) await host.shareAudio?.(title(), reader.text);
      else {
        const path = await host.saveAudio(title(), reader.text);
        if (path) notice(t("reader.saved", { path }), "success");
      }
    } catch (error) { failed(error); }
    finally { reader.making = false; }
  }
  async function save() {
    try {
      const path = await host.save(fileName(), reader.text);
      if (path) notice(t("reader.saved", { path }), "success");
    } catch (error) { failed(error); }
  }
  async function share() {
    try { await host.share?.(fileName(), reader.text); } catch (error) { failed(error); }
  }
  $effect(() => {
    const incoming = reader.incoming;
    if (!incoming || working) return;
    reader.incoming = null;
    void take(incoming.name || " ", incoming.open, incoming.aloud);
  });
  onMount(() => {
    let stopped = false;
    let timer: ReturnType<typeof setTimeout>;
    // Ask often only while something is being read, and never while hidden.
    const poll = async () => {
      if (!document.hidden) await refresh().catch(() => {});
      if (!stopped) timer = setTimeout(poll, active || making ? 500 : 2000);
    };
    void poll();
    window.addEventListener("pagehide", cancelRecording);
    return () => { stopped = true; clearTimeout(timer); window.removeEventListener("pagehide", cancelRecording); cancelRecording(); };
  });
</script>

<svelte:window onpaste={event => {
  const file = [...(event.clipboardData?.files ?? [])][0];
  if (file) { event.preventDefault(); takeFile(file); }
}} />

<div data-setting-path="converter">
<Group title="reader.title" icon="text">
  <input bind:this={picker} type="file" accept={accepted} hidden
    onchange={event => { takeFile(event.currentTarget.files?.[0]); event.currentTarget.value = ""; }} />
  <div class="reading-actions top">
    <button type="button" class="primary" disabled={!!working || session !== null || recordBusy} onclick={openFile}><Icon name="folder" size={16} />{t("reader.open")}</button>
    <button type="button" disabled={!!working || recordBusy || ui.state?.service_online === false} aria-busy={recordBusy} aria-pressed={session !== null} onclick={record}>
      <Icon name="audio" size={16} />{t(session === null ? "ui.record.1c5413" : recordBusy ? "setup.processing_recording" : "setup.stop_recording")}
    </button>
    {#if session !== null && waveform}<span class="wave" dir="ltr" aria-hidden="true">{waveform}</span>{/if}
    <label class="option"><input type="checkbox" bind:checked={reader.readOnOpen} />{t("reader.read_on_open")}</label>
  </div>
  <p class="hint">{t("reader.hint")}</p>
  {#if reader.text}<div class="find" role="search">
    <input bind:this={finder} type="search" bind:value={reader.query} oninput={() => (match = -1)}
      placeholder={t("reader.find")} aria-label={t("reader.find")}
      onkeydown={event => { if (event.key === "Enter") { event.preventDefault(); go(event.shiftKey ? -1 : 1); } }} />
    {#if reader.query.trim()}
      <span role="status">{matches.length ? `${Math.max(match, 0) + 1} / ${matches.length}` : t("reader.no_matches")}</span>
      <button type="button" disabled={!matches.length} aria-label={t("reader.previous_match")} title={t("reader.previous_match")} onclick={() => go(-1)}>↑</button>
      <button type="button" disabled={!matches.length} aria-label={t("reader.next_match")} title={t("reader.next_match")} onclick={() => go(1)}>↓</button>
    {/if}
  </div>{/if}
  <div class="paper" class:dragging role="group" aria-label={t("reader.text")}
    ondragover={event => { event.preventDefault(); dragging = true; }}
    ondragleave={() => (dragging = false)}
    ondrop={event => { event.preventDefault(); dragging = false; takeFile(event.dataTransfer?.files[0]); }}>
    <textarea bind:this={editor} rows="6" dir="auto" bind:value={reader.text} readonly={!!working}
      aria-label={t("reader.text")} placeholder={t("reader.placeholder")}></textarea>
    {#if working}<div class="busy" role="status">{t("reader.working", { name: working.trim() })}</div>{/if}
  </div>
  <div class="reading-actions">
    {#if active}
      <button type="button" class="primary" onclick={() => act(paused ? "resume" : "pause")}>{t(paused ? "reading.resume" : "reading.pause")}</button>
      <button type="button" onclick={() => act("stop")}>{t("reading.stop")}</button>
      <button type="button" onclick={() => act("previous")}>{t("reading.previous")}</button>
      <button type="button" onclick={() => act("next")}>{t("reading.next")}</button>
    {:else}
      <button type="button" class="primary" disabled={!reader.text.trim() || !!working} onclick={() => act("read_text")}><Icon name="play" size={16} />{t("reader.read")}</button>
    {/if}
    <button type="button" disabled={!reader.text.trim() || !!working || making} aria-busy={making} onclick={() => makeAudio(false)}><Icon name="download" size={16} />{t("reader.save_audio")}</button>
    {#if host.shareAudio}<button type="button" disabled={!reader.text.trim() || !!working || making} onclick={() => makeAudio(true)}>{t("reader.share_audio")}</button>{/if}
  </div>
  <div class="reading-actions as-text">
    <button type="button" disabled={!reader.text} onclick={copy}><Icon name="copy" size={16} />{t("reader.copy")}</button>
    <button type="button" disabled={!reader.text} onclick={save}>{t("reader.save")}</button>
    {#if host.share}<button type="button" disabled={!reader.text} onclick={share}>{t("reader.share")}</button>{/if}
    <span class="gap"></span>
    <button type="button" class="quiet" disabled={!reader.text || !!working} onclick={() => { reader.text = ""; reader.name = ""; }}>{t("reader.clear")}</button>
  </div>
  {#if making}
    <div class="making" role="status">
      <span>{t("reader.making_audio")} {progress && progress.total > 1 ? `${progress.done + 1} / ${progress.total}` : ""}</span>
      <progress max={progress?.total || undefined} value={progress?.total ? progress.done : undefined}></progress>
      {#if host.cancelAudio}<button type="button" onclick={() => host.cancelAudio?.()}>{t("reader.cancel_audio")}</button>{/if}
    </div>
  {/if}
  {#if active}<p class="now" role="status" dir="auto">{status?.state === "preparing" ? t("reading.preparing") : status?.sentence_text || t(`reading.${status?.state}`)}</p>{/if}
</Group>
</div>

<style>
  .top { align-items: center; margin-block: 8px 4px; }
  .wave { color: var(--accent); font: 16px/1 ui-monospace, "Cascadia Mono", Consolas, monospace; letter-spacing: 1px; white-space: nowrap; }
  .option { display: inline-flex; align-items: center; gap: 8px; }
  .hint { margin-block: 0 12px; color: var(--muted); line-height: 1.5; }
  .find { display: flex; align-items: center; gap: 6px; margin-block-end: 8px; }
  .find input { flex: 1; min-width: 0; }
  .find span { color: var(--muted); white-space: nowrap; font-variant-numeric: tabular-nums; }
  .paper { position: relative; }
  .paper.dragging { outline: 2px dashed var(--accent); outline-offset: 2px; }
  textarea { width: 100%; box-sizing: border-box; min-height: 140px; resize: vertical; line-height: 1.6; }
  .busy { position: absolute; inset: 0; display: grid; place-items: center; padding: 16px; background: var(--paper); opacity: .92; text-align: center; overflow-wrap: anywhere; }
  .as-text { margin-block-start: -8px; }
  .making { display: flex; flex-wrap: wrap; align-items: center; gap: 12px; margin-block-end: 16px; color: var(--muted); }
  .making progress { flex: 1; min-width: 80px; accent-color: var(--accent); }
  .gap { flex: 1; }
  .now { padding: 8px 10px; background: var(--accent-soft); line-height: 1.6; overflow-wrap: anywhere; }
</style>
