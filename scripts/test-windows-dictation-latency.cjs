// Opt-in desktop test. Use a built Windows portable runtime and an installed VB-CABLE.
const assert = require("node:assert/strict");
const { execFile, execFileSync, spawn } = require("node:child_process");
const fs = require("node:fs");
const net = require("node:net");
const os = require("node:os");
const path = require("node:path");
const { setTimeout: sleep } = require("node:timers/promises");
const { promisify } = require("node:util");
const { chromium } = require("playwright");

const root = path.resolve(__dirname, "..");
const run = promisify(execFile);

async function until(label, check, timeout = 15000) {
  const deadline = Date.now() + timeout;
  while (Date.now() < deadline) {
    const value = await check();
    if (value) return value;
    await sleep(15);
  }
  throw Error(`Timed out waiting for ${label}`);
}

async function freePort() {
  const listener = net.createServer();
  await new Promise(resolve => listener.listen(0, "127.0.0.1", resolve));
  const port = listener.address().port;
  await new Promise(resolve => listener.close(resolve));
  return port;
}

function powershell(command) {
  return execFileSync("powershell.exe", ["-NoProfile", "-Command", command], {
    encoding: "utf8", timeout: 12000, windowsHide: true,
  }).trim();
}

async function main() {
  assert.equal(process.platform, "win32");
  const portable = path.resolve(process.argv[2] || "artifacts/smalltalkai-portable/runtime");
  const repetitions = Number(process.env.SMALLTALKAI_LATENCY_TRIALS || "3");
  assert.ok(Number.isInteger(repetitions) && repetitions > 0 && repetitions <= 10);
  const endpoint = powershell("$m=@(Get-PnpDevice -PresentOnly -Class AudioEndpoint | Where-Object FriendlyName -like 'CABLE Output (VB-Audio Virtual Cable)*'); if($m.Count -eq 1){ $m[0].InstanceId }");
  assert.match(endpoint, /^SWD\\MMDEVAPI\\\{0\.0\.1\./i, "VB-CABLE capture endpoint is required");
  const tempRoot = fs.realpathSync(os.tmpdir());
  const temp = fs.mkdtempSync(path.join(tempRoot, "smalltalk-typing-e2e-"));
  const bin = path.join(temp, "runtime");
  const config = path.join(temp, "config.json");
  const shellHandlePath = path.join(temp, "shell-hwnd.txt");
  const expectedPath = path.join(temp, "delivered.txt");
  const cancelledPath = path.join(temp, "cancelled.txt");
  const fixturePath = path.join(temp, "long-fixture.txt");
  const port = await freePort();
  const cdp = `http://127.0.0.1:${port}`;
  const env = { ...process.env, SMALLTALKAI_CONFIG: config, SMALLTALKAI_RUNTIME_ROOT: bin,
    LOCALAPPDATA: path.join(temp, "data"), SMALLTALKAI_TEST_SHELL_HWND_FILE: shellHandlePath,
    SMALLTALKAI_TEST_EXPECTED_FILE: expectedPath, SMALLTALKAI_TEST_CANCELLED_FILE: cancelledPath,
    SMALLTALKAI_TEST_LONG_FIXTURE: fixturePath,
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}` };
  const pids = new Set();
  let browser;
  function launch(name, args = []) {
    const child = spawn(path.join(bin, name), args, { env, cwd: bin, stdio: "ignore", windowsHide: true });
    pids.add(child.pid);
    return child;
  }
  const ctl = (...args) => execFileSync(path.join(bin, "smalltalkai-ctl.exe"), args, {
    env, encoding: "utf8", timeout: 12000, windowsHide: true,
  });
  try {
    fs.cpSync(portable, bin, { recursive: true });
    if (!process.argv.includes("--packaged-shell")) {
      fs.copyFileSync(path.join(root, "ahk/smalltalkai.ahk"), path.join(bin, "smalltalkai.ahk"));
      fs.cpSync(path.join(root, "ahk/lib"), path.join(bin, "lib"), { recursive: true });
    }
    // Invoke the real recording handlers without injecting a global hotkey while the desktop is in use.
    fs.appendFileSync(path.join(bin, "smalltalkai.ahk"), `
OnMessage(0x8036, TestRecordingAction)
SmallTalkAI.ipc.eventHandler := TestRecordingEvent
FileAppend(A_ScriptHwnd, EnvGet("SMALLTALKAI_TEST_SHELL_HWND_FILE"), "UTF-8-RAW")

TestRecordingAction(action, target, *) {
    switch action {
        case 0: SmallTalkAI.RecordUp()
        case 1: SmallTalkAI.RecordDown()
        case 2: SmallTalkAI.CancelAll()
        case 3:
            if WinActive("A") = target && !FileExist(EnvGet("SMALLTALKAI_TEST_CANCELLED_FILE")) {
                text := FileRead(EnvGet("SMALLTALKAI_TEST_LONG_FIXTURE"), "UTF-8")
                SmallTalkAI.typist.Begin(83001, target, text, false, 2000, false)
            }
    }
}

TestRecordingEvent(event) {
    if event["kind"] = "transcript" && FileExist(EnvGet("SMALLTALKAI_TEST_CANCELLED_FILE")) {
        SmallTalkAI.CancelAll()
        return
    }
    SmallTalkAI.HandleServiceEvent(event)
    if event["kind"] = "transcript"
        FileAppend(SmallTalkAI.lastDeliveryAt . Chr(9) . SmallTalkAI.lastDeliveryText, EnvGet("SMALLTALKAI_TEST_EXPECTED_FILE"), "UTF-8-RAW")
}
`);
    const settings = JSON.parse(ctl("config", "--scope", "app", "defaults"));
    Object.assign(settings.general, { record_hotkey: "Ctrl+F24", hotkey_enabled: false, recording_mode: "hold", ui_language: "en" });
    settings.audio.preferred_device_id = `wasapi:${endpoint.split("\\").at(-1).toLowerCase()}`;
    Object.assign(settings.output, { delivery_mode: "type", paced_typing_enabled: false,
      trailing_space: false, remove_punctuation: false, lowercase: false });
    Object.assign(settings.speech, { selection_mode: "single_model", inference_device: "cpu",
      runtime_dir: path.join(bin, "bundled-runtimes/parakeet-vulkan-windows"),
      model_dir: path.join(root, "external/parakeet-runtime/models"), single_model_filename: "tdt_ctc-110m-q8_0.gguf" });
    assert.ok(fs.existsSync(path.join(settings.speech.model_dir, settings.speech.single_model_filename)), "Local Parakeet fixture model is required");
    fs.writeFileSync(config, JSON.stringify(settings));
    const details = ctl("config-show").split(/\r?\n/).find(line => line.includes("\tshell_log_path\t"));
    assert.ok(details, "Private shell log path is missing");
    const shellLog = details.split("\t").at(-1).replace(/\\\\/g, "\\");
    let latestLog = "";
    const log = () => {
      try { latestLog = fs.readFileSync(shellLog, "utf8"); }
      catch (error) {
        if (error.code !== "ENOENT" && error.code !== "EBUSY") throw error;
      }
      return latestLog;
    };
    const shell = launch("AutoHotkey64.exe", ["/ErrorStdOut=UTF-8", "smalltalkai.ahk"]);
    const capture = await until("private shell to connect to the capture service", () => log().match(/capture-service ready pid=(\d+)/));
    pids.add(Number(capture[1]));
    const shellHwnd = Number(fs.readFileSync(shellHandlePath, "utf8"));
    assert.ok(shellHwnd > 0, "Private shell control window is missing");
    launch("smalltalkai-settings.exe");
    await until("real WebView2 listener", async () => fetch(`${cdp}/json/version`).then(r => r.ok).catch(() => false));
    browser = await chromium.connectOverCDP(cdp);
    const context = browser.contexts()[0];
    const page = await until("real Tauri Settings page", () => context.pages().find(tab => tab.url().includes("127.0.0.1")));
    const health = await page.evaluate(async () => {
      const token = new URLSearchParams(location.hash.slice(1)).get("token");
      return (await fetch("/api/health", { headers: { "X-SmallTalkAI-Token": token } })).json();
    });
    assert.ok(health.ok);
    pids.add(health.pid);
    const captureLog = path.join(path.dirname(shellLog), "smalltalkai-capture.log");
    await page.locator("[data-page=cleanup]").click();
    const target = page.getByRole("textbox", { name: "Test transcript" });
    await target.waitFor();
    await page.exposeFunction("smalltalkCancelTypingTrial", () => {
      fs.writeFileSync(cancelledPath, "");
    });

    async function prepareInput() {
      await page.evaluate(() => window.smalltalkTypingSample?.observer.abort());
      fs.rmSync(cancelledPath, { force: true });
      fs.rmSync(expectedPath, { force: true });
      powershell(`if (-not (New-Object -ComObject WScript.Shell).AppActivate(${health.pid})) { exit 1 }`);
      await target.fill("");
      await target.focus();
      const isFocused = await target.evaluate(input => document.hasFocus() && document.activeElement === input);
      assert.ok(isFocused, "Private Svelte input did not get focus");
      await target.evaluate(input => {
        const observer = new AbortController();
        const sample = { first: 0, last: 0, blurred: false, value: "", observer };
        window.smalltalkTypingSample = sample;
        const options = { signal: observer.signal };
        const cancel = () => {
          sample.blurred = true;
          void window.smalltalkCancelTypingTrial();
        };
        input.addEventListener("blur", cancel, options);
        window.addEventListener("blur", cancel, options);
        input.addEventListener("input", () => {
          sample.last = Date.now();
          sample.first ||= sample.last;
          sample.value = input.value;
        }, options);
      });
    }
    const argumentsForInput = [String(health.pid), String(shellHwnd), String(shell.pid), cancelledPath];
    function testInput(action, fixture) {
      return run(process.env.SMALLTALKAI_TEST_PYTHON || "python", [
        path.join(__dirname, "windows-typing-test-input.py"), action, ...argumentsForInput, ...(fixture ? [fixture] : []),
      ], { timeout: 25000, windowsHide: true });
    }
    function observedInput() {
      return page.evaluate(() => {
        const { first, last, blurred, value } = window.smalltalkTypingSample;
        return { first, last, blurred, value };
      });
    }
    for (let i = 0; i < repetitions; i++) {
      await prepareInput();
      const offset = log().length;
      const played = await testInput("record", path.join(root, "fixtures/parakeet-smoke.wav"));
      const { pressed, released } = JSON.parse(played.stdout);
      let firstMismatch = 0;
      const result = await until("exact dictated text in private Svelte input", async () => {
        const events = log().slice(offset);
        const sample = await observedInput();
        if (sample.blurred) throw Error("Private Svelte input lost focus; this trial was discarded");
        if (fs.existsSync(expectedPath)) {
          const payload = fs.readFileSync(expectedPath, "utf8");
          const divider = payload.indexOf("\t");
          const expected = payload.slice(divider + 1);
          assert.match(expected, /wish to see it any more,?.*very like the old portrait[.!]?$/is, "Recognized text did not match the speech fixture");
          if (sample.value === expected) return { ...sample, expected, shellReceived: Number(payload.slice(0, divider)) };
          // Allow WebView2 time to process the full key stream before comparing.
          firstMismatch ||= Date.now();
          if (Date.now() - firstMismatch > 2500) assert.equal(sample.value, expected);
        }
        if (/foreground-window mismatch|recording start rejected|recording stop rejected/.test(events)) {
          throw Error(`Private dictation did not reach its input. ${events.split("\n").filter(line => /rejected|mismatch/.test(line)).at(-1)}`);
        }
        return null;
      });
      const ready = fs.readFileSync(captureLog, "utf8")
        .match(/\d{4}-\d\d-\d\dT\S+Z[^\r\n]*transcript ready session_id=\d+/g)?.at(-1)?.split(" ")[0];
      assert.ok(ready, "Capture log did not record transcript readiness");
      console.log(JSON.stringify({ trial: i + 1, characters: result.expected.length, hold_ms: released - pressed,
        release_to_first_ms: result.first - released, release_to_complete_ms: result.last - released,
        field_fill_ms: result.last - result.first, ready_to_shell_ms: result.shellReceived - Date.parse(ready),
        shell_to_first_ms: result.first - result.shellReceived }));
    }

    await prepareInput();
    const longFixture = "Windows typing, ^+!#{} café مرحبا 世界 🙂. ".repeat(41).trimEnd();
    fs.writeFileSync(fixturePath, longFixture, "utf8");
    const sent = JSON.parse((await testInput("deliver")).stdout);
    const longResult = await until("all characters of the long Svelte fixture", async () => {
      const sample = await observedInput();
      assert.ok(!sample.blurred, "Private Svelte input lost focus; the long trial was discarded");
      if (sample.value === longFixture) return sample;
      // Instant output must stay a prefix as long as typing is in progress.
      assert.ok(longFixture.startsWith(sample.value), "The long Svelte delivery sent a wrong, duplicate or missing character");
      return null;
    });
    console.log(JSON.stringify({ test: "long Svelte delivery", characters: longFixture.length,
      send_to_first_ms: longResult.first - sent.released, send_to_complete_ms: longResult.last - sent.released,
      field_fill_ms: longResult.last - longResult.first }));

    await prepareInput();
    const cancelledOffset = log().length;
    const interrupted = testInput("record", path.join(root, "fixtures/parakeet-smoke.wav"))
      .then(() => null, error => error.stderr || error.message);
    await until("short recording before the focus-loss check", () => log().slice(cancelledOffset).includes("recording started event"));
    await target.evaluate(input => input.blur());
    assert.match(await interrupted, /Private Tauri input lost focus/, "Focus loss should cancel the fixture recording");
    await until("shell to cancel without transcribing", () => log().slice(cancelledOffset).includes("recording cancelled by global cancel"));
    assert.equal(await target.inputValue(), "");
    assert.ok(!fs.existsSync(expectedPath), "Cancelled recording delivered an unexpected transcript");
    console.log("PASS Svelte field focus loss cancelled recording without sending text");
  } finally {
    for (const pid of [...pids].reverse()) {
      if (pid) await run("taskkill.exe", ["/T", "/F", "/PID", String(pid)], { timeout: 10000, windowsHide: true }).catch(() => {});
    }
    if (browser) await browser.close().catch(() => {});
    assert.equal(path.dirname(fs.realpathSync(temp)), tempRoot);
    fs.rmSync(temp, { recursive: true, force: true, maxRetries: 6, retryDelay: 250 });
  }
}

main().catch(error => { console.error(error.message); process.exitCode = 1; });
