const assert = require("node:assert/strict");
const { chromium } = require("playwright");
const fixture = require("./settings-fixture.cjs");

async function main() {
  const config = fixture.makeConfig();
  config.speech.selection_mode = "single_model";
  config.speech.inference_device = "gpu";
  config.speech.runtime_dir = "/assets/parakeet-vulkan";
  fixture.setConfig(config);
  fixture.installFixture("parakeet-vulkan");
  fixture.installFixture("sherpa-cpu");
  await new Promise(resolve => fixture.server.listen(0, "127.0.0.1", resolve));

  const browser = await chromium.launch({ headless: true });
  try {
    const page = await browser.newPage();
    page.setDefaultTimeout(8000);
    const dedicated = { id: "a".repeat(32), name: "AMD Radeon RX 6600", vendor_id: 0x1002, kind: 1 };
    const integrated = { id: "b".repeat(32), name: "AMD Radeon Graphics", vendor_id: 0x1002, kind: 2 };
    const adapters = [dedicated];
    await page.route("**/api/modules", route => {
      const catalog = fixture.inventory();
      catalog.vulkan_adapters = adapters;
      catalog.runtimes.push({
        id: "sherpa-webgpu", feature: "tts", backend: "webgpu",
        engine: "sherpa", label: "Dawn", installed: true,
      });
      return route.fulfill({ json: catalog });
    });
    let dawnRequests = 0;
    const nvidiaName = "NVIDIA GeForce RTX 3050 Ti Laptop GPU";
    const intelName = "Intel Iris Xe Graphics";
    await page.route("**/api/webgpu-adapters", route => {
      dawnRequests += 1;
      return route.fulfill({ json: { adapters: [
        { index: 1, name: nvidiaName, kind: 1, available: true },
        { index: 3, name: null, kind: null, available: true },
        { index: 4, name: integrated.name, kind: 2, available: true },
        { index: 6, name: intelName, kind: 2, available: true },
        ...(dawnRequests > 1 ? [{ index: 8, name: nvidiaName, kind: 1, available: true }] : []),
      ] } });
    });

    await page.goto(`http://127.0.0.1:${fixture.server.address().port}/#token=${fixture.token}`);
    await page.locator("[data-page=models]").click();
    await page.locator('[data-catalog-feature="stt"]').click();

    const device = feature => page.locator(`[data-setting-path="${feature}.single.device"] [role=combobox]`);
    const list = feature => page.locator(`[data-combo-list="${feature}.single.device"]`);
    const waitForValue = (feature, expected) => page.waitForFunction(
      ({ selector, value }) => document.querySelector(selector)?.value === value,
      { selector: `[data-setting-path="${feature}.single.device"] [role=combobox]`, value: expected },
    );
    const card = device("stt");
    await waitForValue("stt", `${dedicated.name} · Vulkan`);
    await card.click();
    assert.equal(await list("stt").getByRole("option").count(), 2, "one card and the CPU");
    await card.press("Escape");
    adapters.push(integrated);
    await page.locator('[data-setting-path="stt.single.device"]').getByRole("button", { name: /refresh/i }).click();
    await page.waitForResponse(response => response.url().endsWith("/api/modules"));
    assert.equal(await card.inputValue(), `${dedicated.name} · Vulkan`);
    await card.click();
    await list("stt").getByRole("option", { name: integrated.name }).click();
    assert.equal(await card.inputValue(), `${integrated.name} · Vulkan`);

    await page.locator('[data-catalog-feature="tts"]').click();
    await fixture.setChoice(page.locator("#tts-mode"), "single_model");
    assert.equal(dawnRequests, 0, "cards are scanned only when needed");
    const voice = device("tts");
    await voice.click();
    await list("tts").getByRole("option", { name: nvidiaName }).waitFor();
    assert.equal(dawnRequests, 1);
    assert.equal(await list("tts").getByRole("option").count(), 5);
    for (const name of [integrated.name, intelName]) {
      assert.equal(await list("tts").getByRole("option", { name }).count(), 1);
    }
    await list("tts").getByRole("option", { name: "Adapter 3" }).click();
    await waitForValue("tts", "Adapter 3 · Dawn");
    await page.locator('[data-catalog-feature="stt"]').click();
    await page.locator('[data-catalog-feature="tts"]').click();
    await voice.waitFor();
    assert.equal(dawnRequests, 1, "the scan is cached");
    await Promise.all([
      page.waitForResponse(response => response.url().endsWith("/api/webgpu-adapters")),
      page.locator('[data-setting-path="tts.single.device"]').getByRole("button", { name: /refresh/i }).click(),
    ]);
    assert.equal(dawnRequests, 2);
    await waitForValue("tts", "Adapter 3 · Dawn");
    await voice.click();
    for (const index of [1, 8]) {
      await list("tts").getByRole("option", { name: `${nvidiaName} · Adapter ${index} · Dawn` }).waitFor();
    }
    console.log("PASS single- and multi-GPU device picker, on-demand Dawn scan, cached reopening, and manual refresh");
  } finally {
    await browser.close();
    await new Promise(resolve => fixture.server.close(resolve));
  }
}

main().catch(error => {
  fixture.server.close();
  console.error(error);
  process.exitCode = 1;
});
