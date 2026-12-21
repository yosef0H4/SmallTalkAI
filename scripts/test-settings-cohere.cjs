const assert = require('node:assert/strict');
const { chromium } = require('playwright');
const fixture = require('./settings-fixture.cjs');

const modelId = 'cohere-transcribe-2-nano-q8_0.gguf';
const arabicModelId = 'cohere-transcribe-arabic-q4_k-imatrix.gguf';
const whisperModelId = 'ggml-tiny-q5_1.bin';
const nvidia = fixture.nvidiaAdapter;
const cpu = 'Intel Core i7-12700H';
const intel = { id: 'b'.repeat(32), name: 'Intel(R) Iris(R) Xe Graphics (ADL GT2)', vendor_id: 0x8086, kind: 2 };

(async () => {
  const config = fixture.makeConfig();
  config.speech.selection_mode = 'single_model';
  config.speech.runtime_dir = '/assets/parakeet-vulkan';
  config.speech.inference_device = 'gpu';
  for (const id of ['parakeet-vulkan', 'english-q8.gguf']) fixture.installFixture(id);
  let cuda = false;
  fixture.setConfig(config);
  await new Promise(resolve => fixture.server.listen(0, '127.0.0.1', resolve));
  const browser = await chromium.launch();
  try {
    const page = await browser.newPage();
    page.setDefaultTimeout(7000);
    await page.route('**/api/modules', route => {
      const inventory = fixture.inventory();
      inventory.vulkan_adapters = [nvidia, intel];
      inventory.cpu_name = cpu;
      for (const [backend, label] of [['cpu', 'CPU'], ['vulkan', 'Vulkan'], ['cuda', 'CUDA']]) {
        const id = `crispasr-${backend}`;
        inventory.runtimes.push({ id, asset: id, action_asset: id, installed: backend !== 'cuda' || cuda, feature: 'stt',
          engine: 'crispasr', backend, label: `CrispASR · ${label}`, directory: `/assets/${id}` });
      }
      inventory.models.push({ id: modelId, label: 'Cohere Transcribe 2.0 Nano · q8_0', feature: 'stt',
        engine: 'crispasr', languages: ['en', 'ar', 'fr'], installed: true, recommended: true });
      inventory.models.push({ id: arabicModelId, label: 'Cohere Transcribe Arabic · q4_k-imatrix', feature: 'stt',
        engine: 'crispasr', languages: ['ar', 'en'], installed: true, recommended: false });
      inventory.models.push({ id: whisperModelId, label: 'Whisper Tiny · q5_1', feature: 'stt',
        engine: 'crispasr', languages: ['ar', 'en'], installed: true, recommended: false });
      return route.fulfill({ json: inventory });
    });
    const open = async () => {
      await page.goto(`http://127.0.0.1:${fixture.server.address().port}/#token=${fixture.token}`);
      await page.locator('[data-page=models]').click();
      await page.locator('[data-catalog-feature=stt]').click();
    };
    const field = name => page.locator(`[data-setting-path="stt.single.${name}"] [role=combobox]`);
    const save = () => Promise.all([
      page.waitForResponse(response => response.url().endsWith('/api/save')),
      page.locator('#savebar button[type=submit]').click(),
    ]);
    const saved = () => fixture.getConfig().speech;

    const choices = async () => {
      await field('device').click();
      const names = await page.locator('[data-combo-list="stt.single.device"] [role=option]')
        .evaluateAll(nodes => nodes.map(node => node.getAttribute('aria-label') || node.textContent.trim()));
      await field('device').press('Escape');
      return names;
    };

    await open();
    assert.equal(await page.locator('[data-setting-path="stt.single.runtime"]').count(), 0);
    assert.equal(await field('device').inputValue(), `${nvidia.name} · Vulkan`);
    let names = await choices();
    assert.equal(names.length, 3, names.join('\n'));
    for (const name of [`${nvidia.name} · Vulkan`, `${cpu} · Vulkan`, `${cpu} · CPU`]) {
      assert(names.includes(name), name);
    }

    // Changing the model keeps the device and swaps the runtime underneath.
    await fixture.setChoice(field('model'), 'english-q8.gguf');
    assert.equal(await field('transcription_language').count(), 0);
    await fixture.setChoice(field('device'), intel.id);
    await fixture.setChoice(field('model'), modelId);
    assert.equal(await field('device').inputValue(), `${cpu} · Vulkan`);
    assert.equal(await field('transcription_language').inputValue(), 'Auto (detect)');
    await fixture.setChoice(field('transcription_language'), 'ar');
    await save();
    assert.equal(saved().runtime_dir, '/assets/crispasr-vulkan');
    assert.equal(saved().vulkan_adapter, intel.id);
    assert.equal(saved().transcription_language, 'ar');

    // The processor always uses a CPU build when the engine has one.
    await fixture.setChoice(field('device'), 'cpu');
    await save();
    assert.equal(saved().runtime_dir, '/assets/crispasr-cpu');
    assert.equal(saved().inference_device, 'cpu');
    await fixture.setChoice(field('model'), 'english-q8.gguf');
    await save();
    assert.equal(saved().runtime_dir, '/assets/parakeet-vulkan');
    assert.equal(saved().inference_device, 'cpu');
    await fixture.setChoice(field('model'), modelId);
    await save();
    assert.equal(saved().runtime_dir, '/assets/crispasr-cpu');

    // Installing CUDA lists the NVIDIA card twice: once per runtime.
    cuda = true;
    await page.reload();
    await open();
    assert.equal(await field('transcription_language').inputValue(), 'Arabic');
    names = await choices();
    assert.equal(names.length, 4, names.join('\n'));
    assert(names.some(name => name.startsWith(`${nvidia.name} · CUDA`)));
    assert(names.includes(`${nvidia.name} · Vulkan`));
    await fixture.setChoice(field('device'), 'cuda');
    await save();
    assert.equal(saved().runtime_dir, '/assets/crispasr-cuda');
    assert.equal(saved().inference_device, 'gpu');
    assert.equal(saved().single_model_filename, modelId);
    await fixture.setChoice(field('model'), arabicModelId);
    await save();
    assert.equal(saved().single_model_filename, arabicModelId);
    assert.equal(saved().runtime_dir, '/assets/crispasr-cuda');
    await fixture.setChoice(field('model'), whisperModelId);
    await save();
    assert.equal(saved().single_model_filename, whisperModelId);
    assert.equal(saved().runtime_dir, '/assets/crispasr-cuda');
    // Parakeet has no CUDA here, so the same card falls back to Vulkan.
    await fixture.setChoice(field('model'), 'english-q8.gguf');
    assert.equal(await field('device').inputValue(), `${nvidia.name} · Vulkan`);
    await save();
    assert.equal(saved().runtime_dir, '/assets/parakeet-vulkan');
    assert.equal(saved().vulkan_adapter, nvidia.id);
    await fixture.setChoice(field('model'), modelId);
    await save();
    assert.equal(saved().runtime_dir, '/assets/crispasr-vulkan', 'the app never switches to CUDA by itself');

    for (const code of ['en', 'auto']) {
      await fixture.setChoice(field('transcription_language'), code);
      await save();
      assert.equal(saved().transcription_language, code);
    }
    if (process.argv[2]) await field('device').click();
    if (process.argv[2]) await page.screenshot({ path: process.argv[2], fullPage: true });
    console.log('PASS one device picker resolves the runtime for each model, and spoken-language choices save and reload');
  } finally {
    await browser.close();
    fixture.server.close();
  }
})().catch(error => { console.error(error); fixture.server.close(); process.exitCode = 1; });
