// "Use one model" can be told the reading language, and only voices of that language are offered.
const assert = require('node:assert/strict');
const { chromium } = require('playwright');
const f = require('./settings-fixture.cjs');

(async () => {
  let browser;
  try {
    await new Promise(resolve => f.server.listen(0, '127.0.0.1', resolve));
    for (const id of ['sherpa-cpu', 'supertonic3', 'kokoro']) f.installFixture(id);
    f.getReaderConfig().speech.selection = { mode: 'single_model', languages: {},
      single: { runtime: 'sherpa-cpu', model: 'kokoro', device: 'cpu', voice: 'bf_emma' } };
    browser = await chromium.launch({ headless: true });
    const page = await browser.newPage();
    const errors = []; page.on('pageerror', error => errors.push(error.message));
    await page.goto(`http://127.0.0.1:${f.server.address().port}/#token=${f.token}`);
    await page.locator('[data-page=models]').click();
    await page.locator('[data-catalog-feature=tts]').click();
    const input = name => page.locator(`[data-setting-path="tts.single.${name}"] .combo-input`);
    const options = name => page.locator(`[data-combo-list="tts.single.${name}"]`).getByRole('option');
    await input('language').waitFor();
    assert.equal(await input('language').inputValue(), 'Auto (detect)');
    await input('voice').click();
    assert.equal(await options('voice').count(), 22, 'detecting offers every voice');
    await page.keyboard.press('Escape');
    await f.setChoice(input('language'), 'fr');
    assert.equal(await input('voice').inputValue(), 'ff_siwis', 'another language needs its own voice');
    await input('voice').click();
    assert.equal(await options('voice').count(), 1);
    await page.keyboard.press('Escape');
    await page.locator('#savebar button').click();
    await page.locator('#savebar').waitFor({ state: 'detached' });
    assert.equal(f.getReaderConfig().speech.selection.single.language, 'fr');
    await f.setChoice(input('language'), 'en');
    assert.equal(await input('voice').inputValue(), 'bf_emma', 'the earlier choice comes back');
    assert.deepEqual(errors, []);
    console.log('PASS one reading model can be told its language');
  } finally {
    await browser?.close();
    f.server.close();
  }
})().catch(error => { console.error(error); process.exitCode = 1; });
