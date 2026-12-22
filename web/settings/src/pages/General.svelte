<script lang="ts">
  import Combo from "../components/Combo.svelte";
  import { ui, platformAction, run, set, markDirty, notice, resetPaths } from "../lib/state.svelte";
  import { t } from "../lib/i18n";
  import { onMount, type Snippet } from "svelte";
  import type { ReaderHost } from "../lib/reader.svelte";
  import { loadReading, reading } from "../lib/reading-state.svelte";
  import type { ReaderConfig } from "../lib/reader";
  onMount(() => { void loadReading().catch(() => {}); });
  import { fields, hotkeys, readerHotkeys } from "../lib/settings";
  import Converter from "../components/Converter.svelte";
  import Group from "../components/Group.svelte";
  import Field from "../components/Field.svelte";
  import Shortcut from "../components/Shortcut.svelte";
  import IconButton from "../components/IconButton.svelte";
  import Icon from "../components/Icon.svelte";
  /** Android passes its own file handling, and its own groups in place of shortcuts. */
  let { setupShortcuts = false, host, children }: { setupShortcuts?: boolean; host?: ReaderHost; children?: Snippet } = $props();
  const android = $derived(ui.state?.platform === "android");
  const tools = $derived(ui.state?.linux_automation || {});
  const selected = $derived(ui.config?.general.linux_hotkey_backend || "auto");
  const backend = $derived(
    ui.state?.linux_hotkeys?.requested === selected &&
      ui.state.linux_hotkeys.active
      ? ui.state.linux_hotkeys.active
      : selected === "auto"
        ? tools.session === "X11"
          ? "x11"
          : "portal"
        : selected,
  );
  const portalShortcuts = $derived(ui.state?.platform === "linux" && backend === "portal");
  const desktopCommands = $derived(ui.state?.platform === "linux" && backend === "desktop");
  const capsOnlyHint = $derived(ui.config?.general.show_shortcuts_hotkey.trim().toLowerCase() === "capslock");
  const shortcutPaths = [
    "general.enabled",
    "general.shortcut_reminders",
    "general.linux_hotkey_backend",
    "general.recording_mode",
    "general.show_shortcuts_mode",
    ...hotkeys.map(([path]) => path),
  ];
  let configuringShortcuts = $state(false);
  async function resetShortcuts() {
    const resetReader = !portalShortcuts && !desktopCommands;
    await resetPaths(shortcutPaths);
    if (resetReader && reading.config) {
      for (const [, key] of readerHotkeys) reading.config.shortcuts[key] = "None";
      markDirty();
    }
  }
  function setReaderShortcut(key: keyof ReaderConfig["shortcuts"], value: string) {
    if (reading.config) {
      reading.config.shortcuts[key] = value;
      markDirty();
    }
  }
  async function configureShortcuts() {
    configuringShortcuts = true;
    try {
      await platformAction("configure_shortcuts");
    } finally {
      configuringShortcuts = false;
    }
  }
</script>

{#snippet linuxShortcut(path: string, label: string, id: string, command: string)}
  {#if desktopCommands}
    {@const text = `smalltalkai ${command}`}
    <div class="command-row" data-setting-path={path}>
      <span>{t(label)}</span>
      <code dir="ltr">{text}</code>
      <IconButton icon="copy" label={t("settings.copy_command", { command: text })} onclick={async () => {
        await navigator.clipboard.writeText(text);
        notice(t("reader.copied"));
      }} />
    </div>
  {:else}
    <div class="field" data-setting-path={path}>
      <span>{t(label)}</span>
      <output>{ui.state?.shortcut_state?.[id] || t("ui.not_assigned.b781e6")}</output>
    </div>
  {/if}
{/snippet}

{#snippet appShortcut(index: number)}
  {@const [path, label] = hotkeys[index]}
  {#if portalShortcuts || desktopCommands}
    {@const id = ["record", "cancel", "delivery", "cleanup", "retry", "shortcuts"][index]}
    {@const command = ["toggle", "cancel", "cycle-delivery", "toggle-cleanup", "repeat", "show-shortcuts"][index]}
    {@render linuxShortcut(portalShortcuts ? `linux.shortcut.${id}` : path, label, id, command)}
  {:else}
    <Shortcut {path} {label} />
  {/if}
{/snippet}

{#snippet readerShortcut([id, key]: (typeof readerHotkeys)[number])}
  {#if portalShortcuts || desktopCommands}
    {@render linuxShortcut(`reader.shortcuts.${key}`, `reading.${key}`, id, id)}
  {:else if reading.config}
    {#if ui.state?.platform === "windows"}
      <Shortcut path={`reader.shortcuts.${key}`} inputId={`reader-shortcut-${key}`} label={`reading.${key}`}
        value={reading.config.shortcuts[key]} onchange={(value)=>setReaderShortcut(key,value)} />
    {:else}
      <div class="field" data-setting-path={`reader.shortcuts.${key}`}><label for={`reader-shortcut-${key}`}>{t(`reading.${key}`)}</label><div class="control"><input id={`reader-shortcut-${key}`} dir="ltr" value={reading.config.shortcuts[key]} oninput={(e)=>setReaderShortcut(key,e.currentTarget.value)} /></div></div>
    {/if}
  {/if}
{/snippet}

{#snippet cardHeading(id: string, label: string, icon: string)}
  <h3 id={id}><Icon name={icon} size={17} />{t(label)}</h3>
{/snippet}

{#if !setupShortcuts}<Converter {host} />{/if}
{@render children?.()}
{#if !android}<Group
  title="ui.shortcuts.90c935"
  icon="keyboard"
  onreset={() => run(resetShortcuts)}
>
  {#snippet actions()}{#if ui.state?.platform === "linux"}<IconButton
        icon="refresh"
        label="ui.refresh_or_register_system_shortcuts.5cdfff"
        onclick={() => platformAction("sync_shortcuts")}
      /><button
        class="shortcut-setup quiet"
        type="button"
        aria-busy={configuringShortcuts}
        disabled={configuringShortcuts}
        onclick={() => run(configureShortcuts)}
      ><Icon name="keyboard" size={15} /><span>{t("ui.set_up_shortcuts.a104f9")}</span></button
      >{/if}{/snippet}
  <div class="shortcut-quick-actions">
    <Field spec={fields.enabled} />
    <Field spec={fields.shortcutReminders} />
    <button type="button" class="quiet" onclick={() => run(() => platformAction("show_shortcuts"))}>{t("ui.show_shortcuts")}</button>
  </div>
  {#if setupShortcuts && ui.state?.platform === "windows"}
    <Field spec={{ ...fields.caps, help: "setup.caps_help" }} />
  {/if}
  {#if ui.state?.platform === "linux"}
    <Field spec={fields.shortcutSystem} />
    <details class="guide">
      <summary>{t("ui.setup_guide.6b2f07")}</summary>
      <p>
        {tools.desktop} · {tools.session} · {ui.state.linux_hotkeys?.status ||
          t("ui.not_started.db2c45")}
      </p>
      {#if ui.state.linux_hotkeys?.error}<p>
          {ui.state.linux_hotkeys.error}
        </p>{/if}
      <p>
        {t("ui.desktop_portal_shortcuts_are_assigned.48b1ea")}
      </p>
      <p>
        {t("ui.linux_support_is_experimental_kde.199d9c")}
      </p>
      <code
        >{tools.start_command ||
          "systemctl --user start smalltalkai-linux.service"}</code
      ><code>{tools.stop_command || "smalltalkai-linux shutdown"}</code>
    </details>
  {/if}
  <div class="shortcut-cards" class:setup-cards={setupShortcuts} class:command-cards={desktopCommands}>
    <section class="shortcut-card" aria-labelledby="shortcuts-app-heading">
      {@render cardHeading("shortcuts-app-heading", "settings.app_wide_shortcuts", "keyboard")}
      {@render appShortcut(5)}
      {#if ui.state?.platform === "windows"}
        <Field spec={{ ...fields.showShortcutsMode, disabled: capsOnlyHint,
          help: capsOnlyHint ? "ui.caps_lock_hint_hold_only" : fields.showShortcutsMode.help }} />
      {/if}
      {#each [1, 4] as index}{@render appShortcut(index)}{/each}
    </section>
    <section class="shortcut-card" aria-labelledby="shortcuts-dictation-heading">
      {@render cardHeading("shortcuts-dictation-heading", "settings.dictation", "audio")}
      {#if ui.state?.platform !== "linux"}<Field spec={fields.recordingMode} />{/if}
      {#each [0, 2, 3] as index}{@render appShortcut(index)}{/each}
    </section>
    {#if portalShortcuts || desktopCommands || reading.config}
      <section class="shortcut-card" aria-labelledby="shortcuts-reading-heading">
        {@render cardHeading("shortcuts-reading-heading", "settings.reading", "text")}
        {#each readerHotkeys as shortcut}
          {#if shortcut[1] !== "copy_region" && shortcut[1] !== "read_region"}{@render readerShortcut(shortcut)}{/if}
        {/each}
      </section>
      <section class="shortcut-card" aria-labelledby="shortcuts-image-heading">
        {@render cardHeading("shortcuts-image-heading", "module.ocr", "screen")}
        {#each readerHotkeys as shortcut}
          {#if shortcut[1] === "copy_region" || shortcut[1] === "read_region"}{@render readerShortcut(shortcut)}{/if}
        {/each}
      </section>
    {/if}
  </div>
</Group>{/if}
{#if !setupShortcuts}
<Group
  title="ui.system.bc0792"
  icon="system"
  paths={[
    ...(android ? [] : ["general.capslock_behavior", "general.start_at_login"]),
    "general.ui_theme",
    "general.ui_language",
  ]}
>
  {#if ui.state?.platform !== "linux" && !android}<Field spec={fields.caps} />{/if}<Combo selectOnly id="ui-language" path="general.ui_language" label="ui.language.89b86a"
    value={ui.config?.general.ui_language || "auto"}
    items={[
      { value: "auto", label: "ui.system.bc0792" },
      { value: "en", label: "ui.english.649df0" },
      { value: "ar", label: "ui.label.997063" },
    ]}
    onselect={value => set("general.ui_language", value)}
  />{#if !android}<Field spec={fields.startup} />{/if}<Field spec={fields.theme} />
</Group>
{/if}

<style>
  .shortcut-cards {
    display: grid;
    gap: 14px;
    margin-block-start: 18px;
  }

  .shortcut-cards.command-cards {
    grid-template-columns: repeat(auto-fit, minmax(min(100%, max(340px, 45%)), 1fr));
    align-items: start;
    gap: 14px;
  }

  .command-row {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: center;
    gap: 4px 12px;
    padding-block: 8px;
  }

  .command-row code {
    grid-column: 1;
    overflow-wrap: anywhere;
  }

  .command-row :global(.icon-button) {
    grid-area: 1 / 2 / span 2;
  }

  .shortcut-card {
    min-inline-size: 0;
    padding: 0 12px 6px;
    border: 1px solid var(--frame);
    border-radius: var(--radius);
    background: var(--paper);
    box-shadow: inset 1px 1px var(--line), inset -1px -1px var(--bevel-light);
  }

  .shortcut-card h3 {
    display: flex;
    align-items: center;
    gap: 9px;
    margin: 0 -12px 4px;
    padding: 6px 12px;
    background: var(--paper);
    border-block-end: 1px solid var(--frame);
    font-size: 14px;
    font-weight: 650;
  }

  .shortcut-card h3 :global(svg) {
    color: inherit;
  }

  .shortcut-card :global(.field) {
    padding-block: 8px;
  }

  .setup-cards {
    grid-template-columns: repeat(auto-fit, minmax(min(100%, 296px), 1fr));
    align-items: start;
    gap: 8px;
    margin-block-start: 8px;
  }

  .setup-cards .shortcut-card :global(.field) { padding-block: 4px; }

  .shortcut-quick-actions > button {
    display: block;
    margin-inline-start: auto;
  }

  @media (max-width: 1120px), (max-height: 720px) {
    .shortcut-quick-actions {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: 4px 14px;
      padding-block: 4px;
    }

    .shortcut-quick-actions :global(.field) {
      flex: 1 1 164px;
      grid-template-columns: minmax(0, 1fr) 34px;
    }

    .shortcut-cards {
      grid-template-columns: repeat(auto-fit, minmax(min(100%, 296px), 1fr));
      align-items: start;
      gap: 10px;
      margin-block-start: 9px;
    }

    .shortcut-card :global(.field) {
      grid-template-columns: minmax(84px, 1fr) minmax(0, 1.75fr);
      padding-block: 4px;
    }

    .shortcut-card :global(.field:has(.combo)) {
      grid-template-columns: minmax(100px, 1fr) minmax(0, 1.2fr);
    }

    .shortcut-card :global(.control > .icon-button) {
      inline-size: 26px;
      min-block-size: 28px;
    }

    .shortcut-card :global(.control > input:not([type="checkbox"])) {
      padding-inline: 6px;
    }

  }


  .shortcut-setup {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    white-space: nowrap;
    flex: 0 0 auto;
  }

  .shortcut-setup :global(svg) {
    flex: 0 0 auto;
  }

  @media (max-width: 500px) {
    :global(.group-head:has(.shortcut-setup)) {
      flex-wrap: wrap;
    }

    :global(.group-head:has(.shortcut-setup) .group-actions) {
      margin-inline-start: auto;
    }
  }
</style>
