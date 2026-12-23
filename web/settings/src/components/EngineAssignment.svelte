<script lang="ts">
 import Combo from './Combo.svelte';
 import {localVoice,localVoiceOptions,matchesSupertonicVoice} from '../lib/voices';
 import ModelTest from './ModelTest.svelte';
 import ModelPicker from './ModelPicker.svelte';
 import {cardName,currentDevice,deviceLabel,deviceOptions,matchDevice,processorLabel} from '../lib/devices';
 import IconButton from './IconButton.svelte';
 import Help from './Help.svelte';
 import RangeInput from './RangeInput.svelte';
 import {dawnAdapters,loadDawnAdapters,modules,refreshModules,type Feature,type Binding} from '../lib/modules.svelte';
 import {spokenLanguageOptions,t} from '../lib/i18n';
 import {notice} from '../lib/state.svelte';
 let {feature,binding,language='',path,onchange}:{feature:Feature;binding:Binding;language?:string;path:string;onchange:(binding:Binding)=>void}=$props();
 const defaultRuntime = $derived(modules.runtimes.find(r => r.feature === feature && r.default));
 const installedRuntimes = $derived(modules.runtimes.filter(r => r.feature === feature && r.installed));
 const runtime = $derived(modules.runtimes.find(r => r.id === (binding.runtime || defaultRuntime?.id)));
 const selectedModel = $derived(modules.models.find(m => m.feature === feature && m.id === binding.model));
 const devices = $derived(deviceOptions(feature, selectedModel?.engine));
 const device = $derived(currentDevice(feature, binding, runtime));
 const selectedDevice = $derived(matchDevice(feature, devices, device));
 const scans = $derived(feature !== 'stt' && installedRuntimes.some(r => r.backend === 'webgpu'));
 const deviceName = $derived.by(() => {
   if (!runtime) return device ? undefined : 'None';
   if (device === 'cpu') return processorLabel();
   if (!runtime.installed) return undefined;
   if (device === 'cuda' && selectedModel && selectedModel.engine !== runtime.engine) return selectedDevice?.label;
   const name = cardName(feature, device) ?? (device === 'cuda' ? selectedDevice?.name ?? 'NVIDIA' : undefined);
   if (name) return deviceLabel(name, runtime);
   if (runtime.backend !== 'webgpu') return 'module.gpu_scan_unavailable';
   return dawnAdapters.status === 'ready' ? 'module.gpu_scan_unavailable'
     : dawnAdapters.status === 'failed' ? 'module.gpu_scan_failed' : 'module.gpu_scan_loading';
 });
 $effect(() => { if (runtime?.backend === 'webgpu' && device !== 'cpu') void loadDawnAdapters(); });
 async function refresh() {
   try { await Promise.all([refreshModules(), scans && loadDawnAdapters(true)]); }
   catch (error) { notice(t('ui.operation_failed.c4e6ed'), 'error', String(error)); }
 }
 function changeDevice(value: string) {
   const option = devices.find(entry => entry.value === value);
   if (option) onchange({ ...binding, ...option.binding });
 }
 function changeModel(value: string) {
   const model = modules.models.find(m => m.feature === feature && m.id === value);
   // Models from another engine keep the device and get that engine's runtime.
   const options = model && model.engine !== runtime?.engine ? deviceOptions(feature, model.engine) : [];
   const target = matchDevice(feature, options, device) ?? options.find(o => o.value === 'cpu') ?? options[0];
   const same = value === binding.model;
   onchange({
     ...binding, ...target?.binding, model: value || null,
     voice: same ? binding.voice : null, language: model?.languages.includes(binding.language ?? '') ? binding.language : undefined, steps: same ? binding.steps : null, lowercase: same ? binding.lowercase : false,
   });
 }
 const spokenLanguages = $derived.by(() => {
   const model = selectedModel;
   if (feature !== 'stt' || language || model?.engine !== 'crispasr') return [];
   return spokenLanguageOptions(model.languages, true);
 });
 // A route for one language already knows it; "one model" can be told instead of guessing.
 const readingLanguages = $derived(feature === 'tts' && !language && selectedModel && selectedModel.languages.length > 1
   ? spokenLanguageOptions(selectedModel.languages, true) : []);
 const readingLanguage = $derived(language || (binding.language === 'auto' ? '' : binding.language ?? ''));
 const voices=$derived(localVoiceOptions(binding.model, readingLanguage));
</script>
<div class="engine-assignment" data-module={feature} data-language={language||'single'}>
 <Combo label="module.device" path={`${path}.device`} value={selectedDevice?.value ?? device} selectedLabel={deviceName}
   items={devices} help="module.device.help" unavailable onopen={() => { if (scans) void loadDawnAdapters(); }} onselect={changeDevice}>
 {#snippet extra()}<IconButton icon="refresh" label="module.refresh" onclick={refresh}/>{/snippet}
 </Combo>
 {#if scans && (dawnAdapters.status === 'loading' || dawnAdapters.status === 'failed')}
   <p class="inline-status">{t(dawnAdapters.status === 'loading' ? 'module.gpu_scan_loading' : 'module.gpu_scan_failed')}</p>
 {/if}
 {#if !installedRuntimes.length}<p class="inline-status">{t('module.install_runtime_first')}</p>{/if}
 <ModelPicker {feature} {language} path={`${path}.model`} value={binding.model} onchange={changeModel}>
 {#snippet extra()}<IconButton icon="refresh" label="module.refresh" onclick={refresh}/>{/snippet}
 </ModelPicker>
 {#if spokenLanguages.length}
   <Combo label="module.spoken_language" path={`${path}.transcription_language`} value={binding.transcription_language ?? 'auto'}
     items={spokenLanguages} help="module.spoken_language.help"
     onselect={(code) => onchange({...binding, transcription_language: code})} />
 {/if}
 {#if readingLanguages.length}
   <Combo label="module.reading_language" path={`${path}.language`} value={binding.language ?? 'auto'}
     items={readingLanguages} help="module.reading_language.help"
     onselect={(code) => onchange({...binding, language: code})} />
 {/if}
 {#if feature==='tts' && (binding.model==='kokoro'||binding.model==='supertonic3')}
 <Combo label="reading.voice" path={`${path}.voice`} value={localVoice(binding.model,binding.voice,readingLanguage)} items={voices} searchMatcher={binding.model==='supertonic3'?matchesSupertonicVoice:undefined} onselect={(value)=>onchange({...binding,voice:value})}/>
 {#if binding.model==='kokoro'}
 <div class="field"><div class="field-copy"><label for={`${path}.lowercase`}>{t('module.lowercase')}</label><Help text="module.lowercase_help"/></div><div class="control"><input id={`${path}.lowercase`} type="checkbox" disabled={!(binding.clean_text??true)} checked={binding.lowercase??false} onchange={(e)=>onchange({...binding,lowercase:e.currentTarget.checked})}/></div></div>
 {/if}
 {#if binding.model==='supertonic3'}
 <div class="field"><div class="field-copy"><label for={`${path}.steps`}>{t('module.steps')} · {binding.steps??5}</label><Help text="module.steps_help"/></div><div class="control"><RangeInput id={`${path}.steps`} min={5} max={12} value={binding.steps??5} oninput={(steps) => onchange({...binding,steps})}/></div></div>
 {/if}
 {/if}
 <ModelTest {feature} {binding} {language} />

</div>
