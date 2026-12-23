import { t } from './i18n';
import { backendName } from './module-labels';
import { ui } from './state.svelte';
import { dawnAdapters, modules, type Binding, type Feature, type Runtime } from './modules.svelte';

/** A processor or graphics card, with the runtime the app uses on it. */
export interface DeviceOption {
  value: string;
  name: string;
  label: string;
  meta: string;
  search: string;
  runtime: Runtime;
  binding: Pick<Binding, 'runtime' | 'device' | 'vulkan_adapter' | 'webgpu_adapter'>;
}
interface Card { value: string; name: string; driverName: string; nvidia: boolean; vulkan?: string; webgpu?: number }

const NVIDIA_VENDOR = 0x10de;

/** Graphics built into the processor go by the processor's name, so "CPU name · Vulkan" reads as one device. */
function ownName(name: string, kind: number | null): string {
  return kind === 2 && modules.cpuName ? modules.cpuName : name;
}

function cards(feature: Feature): Card[] {
  if (feature === 'stt') return modules.vulkanAdapters.map(adapter => ({
    value: adapter.id, name: ownName(adapter.name, adapter.kind), driverName: adapter.name,
    nvidia: adapter.vendor_id === NVIDIA_VENDOR, vulkan: adapter.id,
  }));
  const adapters = dawnAdapters.items.filter(adapter => adapter.available);
  return adapters.map(adapter => {
    const number = `${t('module.gpu_adapter_number')} ${adapter.index}`;
    const repeated = adapters.some(other => other.index !== adapter.index && other.name === adapter.name);
    return {
      value: `webgpu:${adapter.index}`, driverName: adapter.name ?? '', webgpu: adapter.index,
      name: repeated && adapter.name ? `${adapter.name} · ${number}` : ownName(adapter.name ?? number, adapter.kind),
      nvidia: /nvidia|geforce/i.test(adapter.name ?? ''),
    };
  });
}

export function processorLabel(): string {
  return modules.cpuName ? `${modules.cpuName} · CPU` : 'CPU';
}

export function deviceLabel(name: string, runtime: Runtime): string {
  return `${name} · ${backendName(runtime.backend)}`;
}

/** Devices that can run a feature, or one engine of it. An NVIDIA card is also listed with CUDA once installed. */
export function deviceOptions(feature: Feature, engine?: string): DeviceOption[] {
  const installed = modules.runtimes.filter(runtime => runtime.feature === feature && runtime.installed
    && (!engine || runtime.engine === engine));
  const find = (...backends: string[]) =>
    backends.map(backend => installed.find(runtime => runtime.backend === backend)).find(Boolean);
  const cpu = find('cpu') ?? (feature === 'stt' ? find('vulkan', 'cuda') : undefined);
  const native = find('vulkan', 'webgpu');
  const cuda = find('cuda');
  const named = modules.vulkanAdapters.filter(adapter => adapter.vendor_id === NVIDIA_VENDOR);
  const options: DeviceOption[] = [];
  if (cuda) options.push({
    value: 'cuda', name: named.length === 1 ? named[0].name : 'NVIDIA', label: '', runtime: cuda,
    meta: feature === 'tts' ? t('module.runtime.cuda_tradeoff') : '', search: 'NVIDIA',
    binding: { runtime: cuda.id, device: 'gpu', webgpu_adapter: undefined },
  });
  if (native) for (const card of cards(feature)) {
    options.push({
      value: card.value, name: card.name, label: '', runtime: native,
      meta: '', search: card.driverName,
      binding: { runtime: native.id, device: 'gpu', webgpu_adapter: card.webgpu,
        ...(card.vulkan ? { vulkan_adapter: card.vulkan } : {}) },
    });
  }
  for (const option of options) option.label = deviceLabel(option.name, option.runtime);
  // Phones run these models faster on the processor, so it comes first there.
  if (cpu) options.splice(ui.state?.platform === 'android' ? 0 : options.length, 0, {
    value: 'cpu', name: 'CPU', label: processorLabel(), meta: '', search: t('module.processor'), runtime: cpu,
    binding: { runtime: cpu.id, device: 'cpu', webgpu_adapter: undefined },
  });
  return options;
}

/** The device a saved binding runs on, whichever runtime it names. */
export function currentDevice(feature: Feature, binding: Binding, runtime?: Runtime): string {
  if (!runtime) return '';
  if (runtime.backend === 'cpu' || binding.device === 'cpu' || (feature === 'ocr' && binding.device === 'auto')) return 'cpu';
  if (runtime.backend === 'cuda') return 'cuda';
  const all = cards(feature);
  if (runtime.backend === 'webgpu') return binding.webgpu_adapter == null ? all[0]?.value ?? '' : `webgpu:${binding.webgpu_adapter}`;
  return binding.vulkan_adapter ?? all[0]?.value ?? '';
}

/** Find the same device among another engine's options. A CUDA choice falls back to that card's own entry. */
export function matchDevice(feature: Feature, options: DeviceOption[], device: string): DeviceOption | undefined {
  const card = device === 'cuda' ? cards(feature).find(card => card.nvidia)?.value : undefined;
  return options.find(option => option.value === device) ?? options.find(option => option.value === card);
}

export function cardName(feature: Feature, device: string): string | undefined {
  return cards(feature).find(card => card.value === device)?.name;
}
