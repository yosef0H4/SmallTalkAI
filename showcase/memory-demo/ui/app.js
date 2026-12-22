const $ = (id) => document.getElementById(id);
const invoke = (command, payload = {}) => window.__TAURI__.core.invoke(command, payload);
const controls = ["backend", "mode", "runtime", "model", "audio"];
const actions = ["start", "load", "transcribe", "cleanup", "end", "clear"];
const titles = {ready: "Before load", loaded: "Loaded", transcribed: "Transcribed", cleaned: "After unload"};
const activeMessages = {
  start: "Starting…", load: "Loading…", transcribe: "Transcribing…",
  cleanup: "Cleaning up…", end: "Closing…", clear: "Clearing…",
};
let phase = null;
let busy = null;
let pendingSample = null;
let refreshVersion = 0;
const results = Object.fromEntries(Array.from($("backend").options, ({value}) => [
  value, {
    single: {steps: new Map(), inputs: null},
    isolated: {steps: new Map(), inputs: null},
  },
]));
const currentResults = () => results[$("backend").value];
let defaults = {};

function format(bytes) {
  return bytes == null ? "N/A" : (bytes / 1048576).toFixed(1);
}
function total(readings, key) {
  return readings.length && readings.every((reading) => reading[key] != null)
    ? readings.reduce((sum, reading) => sum + reading[key], 0) : null;
}
function memoryValues(readings) {
  const ram = total(readings, "ram");
  const vram = total(readings, "vram");
  const combined = ram == null || vram == null ? null : ram + vram;
  return [ram, vram, combined];
}
const emptyValues = ["—", "—", "—"];
function showReadings(readings) {
  $("live-memory").hidden = readings.length === 0;
  const values = readings.length ? memoryValues(readings).map(format) : emptyValues;
  ["ram-total", "vram-total", "combined-total"].forEach((id, index) => {
    $(id).textContent = values[index];
  });
}
function renderHistory() {
  for (const [mode, run] of Object.entries(currentResults())) {
    $(`history-${mode}`).replaceChildren(...Object.entries(titles).map(([step, title]) => {
      const row = document.createElement("tr");
      if (mode === $("mode").value && step === phase) row.setAttribute("aria-current", "step");
      const heading = document.createElement("th");
      heading.scope = "row";
      heading.textContent = title;
      row.append(heading);
      for (const value of run.steps.get(step)?.map(format) ?? emptyValues) {
        const cell = document.createElement("td");
        cell.textContent = value;
        row.append(cell);
      }
      return row;
    }));
  }
  renderComparison();
}
function renderComparison() {
  const {single, isolated} = currentResults();
  const result = $("comparison-result");
  result.hidden = true;
  if (
    single.inputs !== isolated.inputs ||
    !Object.keys(titles).every((step) => single.steps.has(step) && isolated.steps.has(step))
  ) {
    return;
  }
  const baseline = format(single.steps.get("cleaned")[2]);
  const smallTalk = format(isolated.steps.get("cleaned")[2]);
  if (!(Number(baseline) > 0) || !Number.isFinite(Number(smallTalk))) return;

  // Use the same precision shown in the table so the equation is reproducible.
  const reduction = (baseline - smallTalk) / baseline * 100;
  const rounded = Math.abs(reduction).toFixed(1);
  const moreThan = reduction < 100 && rounded === "100.0" && reduction > 0;
  const difference = reduction < 0 ? `${smallTalk} − ${baseline}` : `${baseline} − ${smallTalk}`;
  const operand = `(${difference}) ÷ ${baseline} × 100`;
  $("comparison-equation").textContent = moreThan ? operand : `${operand} ${reduction === 0 ? "=" : "≈"}`;
  $("comparison-percent").textContent = reduction === 0
    ? "0% difference"
    : `${moreThan ? ">99.9" : rounded}% ${reduction > 0 ? "smaller" : "larger"}`;
  result.hidden = false;
}
function updateButtons() {
  controls.forEach((id) => { $(id).disabled = Boolean(busy || phase); });
  $("start").disabled = Boolean(busy || phase);
  $("load").disabled = Boolean(busy || !["ready", "cleaned"].includes(phase));
  $("transcribe").disabled = Boolean(busy || !["loaded", "transcribed"].includes(phase));
  $("cleanup").disabled = $("transcribe").disabled;
  $("end").disabled = Boolean(busy || !phase);
  const hasResults = Object.values(results).some((pair) => Object.values(pair).some((run) => run.steps.size));
  $("clear").disabled = Boolean(busy || (!phase && !hasResults));
  const next = ({ready: "load", loaded: "transcribe", transcribed: "cleanup", cleaned: "end"})[phase] || "start";
  actions.forEach((id) => $(id).classList.toggle("primary", id === next));
}
function setStatus(message, state) {
  $("status").textContent = message;
  $("status").dataset.state = state;
}
function setDefaultRuntime() {
  const key = $("backend").value === "cuda" ? "cuda" : "vulkan";
  $("runtime").value = defaults[key] || "";
  if (!$("runtime").value || !$("model").value || !$("audio").value) $("asset-paths").open = true;
}
function inputOptions() {
  return Object.fromEntries(controls.map((id) => [id, $(id).value.trim()]));
}

async function refresh() {
  if (pendingSample) return pendingSample;
  const version = refreshVersion;
  pendingSample = invoke("readings").then((readings) => {
    if (version === refreshVersion) showReadings(readings);
    return readings;
  }).finally(() => { pendingSample = null; });
  return pendingSample;
}

async function perform(action) {
  if (busy) return;
  const run = currentResults()[$("mode").value];
  const options = action === "start" ? inputOptions() : null;
  busy = action;
  $("error").hidden = true;
  setStatus(activeMessages[action], "busy");
  updateButtons();
  try {
    const state = await invoke("step", {
      action: action === "clear" ? "end" : action,
      options,
    });
    refreshVersion++;
    phase = state.phase;
    if (action === "start") {
      run.inputs = JSON.stringify([options.runtime, options.model, options.audio]);
      run.steps.clear();
    } else if (action === "clear") {
      for (const pair of Object.values(results)) {
        for (const run of Object.values(pair)) {
          run.inputs = null;
          run.steps.clear();
        }
      }
    }
    if (action === "start" || action === "clear") {
      $("transcript").hidden = true;
      $("transcript").open = false;
      $("transcript-text").textContent = "";
    }
    if (state.transcript) {
      $("transcript-text").textContent = state.transcript;
      $("transcript").hidden = false;
    }
    // Drain any older poll before saving the completed step's measurement.
    await pendingSample?.catch(() => {});
    if (phase) {
      const readings = await refresh();
      if (action === "load") {
        run.steps.delete("transcribed");
        run.steps.delete("cleaned");
      }
      run.steps.set(phase, memoryValues(readings));
    } else {
      showReadings([]);
    }
    renderHistory();
    setStatus(({
      ready: "Ready",
      loaded: "Model loaded",
      transcribed: "Transcribed",
      cleaned: "Model unloaded",
    })[phase] || "Idle", phase ? "ready" : "idle");
  } catch (error) {
    $("error").textContent = String(error);
    $("error").hidden = false;
    setStatus("Error", "error");
  } finally {
    busy = null;
    updateButtons();
  }
}

async function windowAction(action) {
  try {
    const maximized = await invoke("window_action", {action});
    const button = $("window-maximize");
    const label = maximized ? "Restore" : "Maximize";
    button.firstElementChild.className = maximized ? "window-restore" : "window-maximize";
    button.setAttribute("aria-label", label);
    button.title = label;
  } catch (error) {
    $("error").textContent = String(error);
    $("error").hidden = false;
  }
}

for (const action of ["minimize", "maximize", "close"]) {
  $(`window-${action}`).addEventListener("click", () => windowAction(action));
}
$("title-drag").addEventListener("mousedown", (event) => {
  if (event.button === 0) windowAction(event.detail === 2 ? "maximize" : "drag");
});
window.addEventListener("resize", () => windowAction("state"));
actions.forEach((id) => $(id).addEventListener("click", () => perform(id)));
renderHistory();
$("backend").addEventListener("change", () => {
  setDefaultRuntime();
  renderHistory();
});
invoke("default_paths").then((paths) => {
  defaults = paths;
  $("model").value = paths.model || "";
  $("audio").value = paths.audio || "";
  setDefaultRuntime();
}).catch((error) => {
  $("error").textContent = String(error);
  $("error").hidden = false;
  $("asset-paths").open = true;
});
setInterval(() => { if (phase || busy) refresh().catch(() => {}); }, 1300);
