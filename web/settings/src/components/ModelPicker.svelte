<script lang="ts">
  import type { Snippet } from "svelte";
  import Combo from "./Combo.svelte";
  import { modules, type Feature } from "../lib/modules.svelte";
  import { moduleSearchText } from "../lib/search";

  let { feature, language = "", path, value, emptyLabel = "None", onchange, extra }: {
    feature: Feature;
    language?: string;
    path: string;
    value: string | null;
    emptyLabel?: string | null;
    onchange: (value: string) => void;
    extra?: Snippet;
  } = $props();
  const installedEngines = $derived(new Set(modules.runtimes
    .filter(runtime => runtime.feature === feature && runtime.installed)
    .map(runtime => runtime.engine)));
  const options = $derived([
    ...(emptyLabel === null ? [] : [{ value: "", label: emptyLabel }]),
    ...modules.models.filter(model => model.feature === feature && model.installed
      && installedEngines.has(model.engine)
      && (!language || !model.languages.length || model.languages.includes(language)))
      .sort((a, b) => Number(b.recommended) - Number(a.recommended) || a.label.localeCompare(b.label))
      .map(model => ({
        value: model.id, label: model.label,
        search: moduleSearchText(model, modules.models, modules.runtimes, modules.assets?.assets, false),
      })),
  ]);
</script>

<Combo label="ui.model.68c2cc" {path} value={value ?? ""} items={options} unavailable onselect={onchange} {extra} />
