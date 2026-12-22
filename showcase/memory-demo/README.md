# Inference Demo

A standalone Tauri showcase for comparing memory after model unload and after worker exit. It runs real Parakeet speech inference against the same WAV and model in both modes.

## Run locally

From the SmallTalkAI checkout, run one command:

- Windows: `py -3 showcase/memory-demo/run.py`
- Linux: `python3 showcase/memory-demo/run.py`

Cargo fetches the locked dependencies as needed, builds the three native executables, and the script opens the window directly from Cargo's build directory. Inside SmallTalkAI it reuses the checkout's `target` directory. It also honors `CARGO_TARGET_DIR`.

The machine needs Python 3, a recent stable Rust toolchain, and the usual Tauri system prerequisites. Windows uses MSVC build tools and WebView2. Linux uses the distribution's WebKitGTK 4.1 development libraries. [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/)

## Reuse the app's runtimes

Inside the SmallTalkAI checkout, the demo looks for bundled runtimes, installed asset directories, and `external/parakeet-runtime`. It uses the existing files in place. The checkout's `fixtures/parakeet-smoke.wav` is a convenient default audio sample.

Open **Paths** to select these files.

- The existing Parakeet ABI 6 runtime folder. CPU and Vulkan can share the Vulkan bundle. Select NVIDIA CUDA with the CUDA runtime folder.
- An installed Parakeet GGUF, such as `tdt_ctc-110m-q8_0.gguf`.
- A speech WAV. Mono 16 kHz PCM works for the comparison.

When using the shared CUDA download, keep its dependency folders next to the runtime wherever SmallTalkAI installed them. The demo searches those folders in place. To point at a different checkout or asset root, set `MEMDEMO_CHECKOUT` or `MEMDEMO_ASSETS` before launch. Without SmallTalkAI, the fields also accept manually installed runtime files.

## Walk through the comparison

1. Pick a runtime and the **SmallTalk** architecture, then click **Start**.
2. Click **Load**, then **Run** to transcribe the WAV. Expand **Transcript** to see the result.
3. Click **Unload** and check the **After unload** row.
4. End the session with **×**, select **Baseline**, and repeat with the same inputs.

CPU, Vulkan, and CUDA each retain their latest Baseline and SmallTalk runs.
Once both tables are filled, the equation below them uses the displayed
RAM-plus-VRAM totals after unloading. Use the same runtime files, model, and
WAV for both runs. **Clear** ends any active
session and clears the results for every runtime, the live readings, and the transcript.

In Task Manager or your system monitor, `memdemo-ui` runs the window and `memdemo-host` controls the session. In **SmallTalk**, **Load** starts `memdemo-worker` and **Unload** closes it. In **Baseline**, the host loads and frees the model in its own process. The runtime stays loaded until the session ends.

The readings cover the session processes. **Total** adds private RAM and dedicated VRAM. The top readout refreshes live, and the table captures each action as it completes. Wait for a few live samples to see delayed driver cleanup. Windows uses private working set and per-PID WDDM dedicated memory. Linux reads private resident memory from `smaps_rollup` and tries DRM per-process counters and NVIDIA telemetry for dedicated memory. A missing measurement appears as **N/A**. Linux VRAM availability varies by driver. [Linux DRM memory counters](https://docs.kernel.org/gpu/drm-usage-stats.html) · [NVIDIA system management interface](https://docs.nvidia.com/deploy/nvidia-smi/)
