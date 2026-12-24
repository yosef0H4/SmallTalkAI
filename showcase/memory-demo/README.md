# Memory demo

Shows what SmallTalkAI does with memory: it loads the recommended Cohere model, dictates one sentence, and
unloads the model again. "Its own process" runs the app's real supervisor and worker
(`WorkerSupervisor` and `smalltalkai-infer`). "The app itself" loads the same engine into the measured
process, as an app without a worker would. A change to the app's memory use shows up here after a rebuild.

![The demo after both runs](screenshot.png)

## Start it

```sh
cargo build --release
```

Then open `target/release/memory-demo`. The demo uses the app's model folder. If the model is missing,
**Download** gets it with the app's own code, and **Delete** removes it for both.

1. Press **Start**, **Load model**, **Dictate** and **Unload**, then **End**.
2. Choose the other kind under **Kept in** and do the same steps.

Without a window, `memory-demo --print` does all steps and prints one line of JSON for each. Add `--gpu` for the
graphics card and `--baseline` for the second kind.

## What is measured

Only the measured process and its worker count. The window does not. RAM is the private working set on
Windows and private resident memory on Linux. Graphics memory is what the driver reports for these
processes, and shows `?` when a Linux driver reports nothing.
