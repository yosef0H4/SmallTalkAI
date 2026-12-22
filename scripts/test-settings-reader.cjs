const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { chromium } = require("playwright");
const f = require("./settings-fixture.cjs");
const shots = process.env.SETTINGS_READER_SCREENSHOTS;

(async () => {
  await new Promise(resolve => f.server.listen(0, "127.0.0.1", resolve));
  const browser = await chromium.launch({ headless: true });
  try {
    const page = await browser.newPage({ viewport: { width: 1100, height: 760 } });
    const errors = [];
    page.on("pageerror", error => errors.push(error.message));
    await page.goto(`http://127.0.0.1:${f.server.address().port}/#token=${f.token}`);
    const text = page.getByRole("textbox", { name: "Text", exact: true });
    const read = page.getByRole("button", { name: "Read aloud", exact: true });
    const open = (name, mimeType, buffer) => page.locator('input[type="file"]').setInputFiles({ name, mimeType, buffer });
    const has = value => page.waitForFunction(value => document.querySelector(".paper textarea").value === value, value);
    const shoot = async name => {
      if (!shots) return;
      fs.mkdirSync(shots, { recursive: true });
      await page.screenshot({ path: path.join(shots, `${name}.png`) });
    };
    assert(await read.isDisabled(), "nothing to read yet");
    await shoot("empty");

    await open("notes.txt", "text/plain", Buffer.from("Cats sleep. Dogs run. A cat naps. مرحبا"));
    await has("Cats sleep. Dogs run. A cat naps. مرحبا");
    const find = page.getByRole("searchbox", { name: "Find in text" });
    await find.fill("cat");
    await find.press("Enter");
    await page.getByText("1 / 2", { exact: true }).waitFor();
    await find.press("Enter");
    await page.getByText("2 / 2", { exact: true }).waitFor();
    assert.deepEqual(await text.evaluate(area => [area.selectionStart, area.selectionEnd]), [24, 27]);
    assert(await find.evaluate(input => input === document.activeElement), "typing in the search box is not interrupted");
    await shoot("search");

    // Leaving the page keeps the text.
    await page.locator('nav button[data-page="audio"]').click();
    await page.locator('nav button[data-page="general"]').click();
    await has("Cats sleep. Dogs run. A cat naps. مرحبا");

    await read.click();
    await page.getByRole("button", { name: "Pause", exact: true }).click();
    await page.getByRole("button", { name: "Resume", exact: true }).waitFor();
    await shoot("playing");
    await page.getByRole("button", { name: "Stop", exact: true }).click();
    await read.waitFor();
    assert.deepEqual(f.actions.map(a => a.action), ["read_text", "pause", "stop"]);
    assert.equal(f.actions[0].text, "Cats sleep. Dogs run. A cat naps. مرحبا");

    // Several recordings follow each other in the same box.
    await page.getByRole("button", { name: "Record", exact: true }).click();
    await page.locator('[data-setting-path="converter"]').getByRole("button", { name: "Stop", exact: true }).click();
    await page.waitForFunction(() => document.querySelector(".paper textarea").value.split("\n").length === 2);

    await page.getByRole("button", { name: "Save audio" }).click();
    await page.getByText("Saved to C:\\Downloads\\notes.wav").first().waitFor();
    await page.getByRole("button", { name: "Save text" }).click();
    await page.getByText("Saved to C:\\Downloads\\notes.txt").first().waitFor();

    // A wide photo is shrunk before upload, then read out because the option is on.
    await page.getByRole("checkbox", { name: "Read aloud when opened" }).check();
    const photo = Buffer.from((await page.evaluate(() => {
      const canvas = Object.assign(document.createElement("canvas"), { width: 6000, height: 4000 });
      canvas.getContext("2d").fillRect(0, 0, 10, 10);
      return canvas.toDataURL("image/jpeg");
    })).split(",")[1], "base64");
    await open("photo.jpg", "image/jpeg", photo);
    await has("Text from the image");
    const sent = f.uploads[0].file;
    assert.equal(sent.toString("latin1", 1, 4), "PNG");
    assert(sent.readUInt32BE(16) * sent.readUInt32BE(20) <= 12_010_000, "photo is within the OCR pixel limit");
    await page.getByRole("button", { name: "Stop", exact: true }).click();
    assert.equal(f.actions.filter(a => a.action === "read_text").at(-1).text, "Text from the image");

    await open("voice.wav", "audio/wav", fs.readFileSync(path.join(__dirname, "../fixtures/parakeet-smoke.wav")));
    await has("Words from the recording");
    const wav = f.uploads[1].file;
    assert.equal(wav.toString("latin1", 0, 4) + wav.toString("latin1", 8, 12), "RIFFWAVE");
    assert.equal(wav.readUInt32LE(24), 16000);
    assert.equal(wav.readUInt16LE(22), 1);

    await open("data.bin", "", Buffer.from([1, 0, 2, 0]));
    await page.getByText("This file is not text, an image or audio").first().waitFor();
    await has("Words from the recording");

    await page.setViewportSize({ width: 390, height: 760 });
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > innerWidth), false, "fits a phone");
    await shoot("narrow");
    assert.deepEqual(errors, []);
    console.log("PASS Reader: files, images, recordings, search, playback, saving and layout");
  } finally {
    await browser.close();
    f.server.close();
  }
})().catch(error => { console.error(error); process.exit(1); });
