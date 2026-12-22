# SmallTalkAI showcase video

Production tools and upload requirements checked against first-party documentation on 2026-11-25.

## Recording script · about 90 seconds

### 0:00–0:18 · Why I built it

> I used to close my dictation app before I opened a game. On my laptop, I kept checking how much RAM it was using. So I made SmallTalkAI, a local dictation app I could just leave open.

**On screen** Show SmallTalkAI in the Windows tray and a brief glimpse of dictation in the editor.

### 0:18–0:34 · How it stays light

> That’s the process running the speech model. SmallTalkAI starts one for each model and closes it when it’s been idle for a bit. There it goes. I get that RAM back, and the app’s still down here in the tray.

**On screen** In Task Manager, show the speech worker and its memory after dictation. On “There it goes,” cut to the same view after the timeout, with the worker gone and the tray icon still visible. Label the cut “After idle timeout.”

### 0:34–1:02 · Dictation and shortcuts

> I’ll hold Caps Lock and S.

**On screen** Put the cursor in a message draft, hold **Caps Lock + S**, and say “Can you send me the pickup code when you get a minute?” Release and let the transcript land.

> On Windows, AutoHotkey catches the shortcut before the other app gets it, then puts the words right where my cursor is. I keep the normal Caps Lock tap off so I don’t turn it on by accident. For a message like this, I take the punctuation out. That’s just how I text.

**On screen** Let the typed message sit for a beat, then show **Caps Lock tap** and **Remove punctuation** as you mention them.

### 1:02–1:18 · Read aloud

> Once I had dictation working, I added reading out loud. I can highlight a long reply from an agent and listen while I do something else.

**On screen** Highlight a sample reply and trigger **Read selection**. Let the app say “The pickup code is in the screenshot below.” Leave that line to the app's voice.

### 1:18–1:30 · Screenshot OCR

> I liked copying text out of screenshots in PowerToys, so I added that too. Here, I just want the pickup code.

**On screen** Draw a box around `4827 1903` with **Copy screen text**, then paste it into the draft. Let the paste finish the video. Leave the result visible with the app name and put the download link in the description. [SmallTalkAI releases](https://github.com/yosef0H4/SmallTalkAI/releases/latest)

These timings are approximate. Time a spoken take against the real dictation and read-aloud audio. [Research on writing narration for speech](spoken-showcase-scripts.md)

## Capture the memory proof

Use the installed app and finish one dictation. With Settings closed, capture the warm `smalltalkai-infer` process in Task Manager's Details view, then wait for the configured timeout and capture its disappearance. Keep both raw clips and note the elapsed time. If you cut out the wait, label the second shot “After idle timeout.” If you trigger **Unload speech model** instead, label the shot “After manual unload.” The tray and capture service stay resident when the speech worker exits. [Memory validation](../memory-cleanup-validation.md) · [Architecture](../architecture.md)

The worker's exit is enough for the opening shot. For a numeric overlay, record the OS, model, backend, metric, and which processes were counted. Use the same metric and process scope for both readings. Label a worker-only number “Speech worker RAM.” Use “App RAM” only with measurements of all resident SmallTalkAI processes under the same scope. Keep VRAM separate from RAM. Put the setup in the post or description if the overlay needs to stay short.

The standalone **Inference Demo** is a second option for a developer audience. It compares model unload inside a resident host with worker exit using the same runtime, model, and WAV. Label it “Inference Demo” and use the Windows RAM column if the claim is about RAM. The demo measures its session processes, so use the installed-app take for a whole-app idle memory claim. The README's existing real-time voice-typing clip provides a framing reference. [Inference Demo](../../showcase/memory-demo/README.md) · [Existing showcase](../../README.md#showcase)

## Recommended production workflow

Use OBS Studio to record the live desktop and Clipchamp to assemble the cut. Clipchamp has a 9:16 canvas, basic trim and crop tools, editable automatic captions, and watermark-free 1080p export on its personal free plan. Its automatic captions process speech audio through Azure. [Clipchamp aspect ratios](https://support.microsoft.com/en-us/clipchamp/how-to-change-the-aspect-ratio-of-a-video) · [Clipchamp plans](https://clipchamp.com/en/pricing/) · [Clipchamp autocaptions](https://support.microsoft.com/en-us/clipchamp/how-to-use-autocaptions-in-clipchamp)

1. Record a short test with OBS Display Capture to include the tray, overlays, and foreground app. Turn on Do Not Disturb and use an empty note and sample screenshot. Keep the demonstration in a narrow crop and enlarge text until it reads at phone size. For shots contained in a single window, Window Capture can isolate it. [OBS quick start](https://obsproject.com/kb/quick-start-guide/) · [OBS Window Capture](https://obsproject.com/kb/window-capture-sources)
2. Play back the test and check both audio sources. Use the microphone for dictation and desktop audio for read-aloud. If you select Windows per-application audio, verify the app's voice is captured and disable global desktop audio to avoid duplication. [OBS application audio capture](https://obsproject.com/kb/application-audio-capture-guide)
3. Record a take per action. OBS can record to MKV and remux it to MP4 for editing via **File → Remux Recordings**. Trim setup, hold each finished result, and generate captions once the cut is stable. Check “SmallTalkAI” and “AutoHotkey,” and check which voice the viewer hears during the read-aloud shot. [OBS recording output](https://obsproject.com/kb/standard-recording-output-guide) · [Clipchamp autocaptions](https://support.microsoft.com/en-us/clipchamp/how-to-use-autocaptions-in-clipchamp)
4. Export one 1080 × 1920 MP4 at the recording frame rate, starting with 30 fps. Watch it on a phone once muted and once with sound. Pass if you can read the memory labels, see the dictation and OCR results, and hear one complete sentence in the app's voice. YouTube accepts vertical or square Shorts up to three minutes. [YouTube Shorts format](https://support.google.com/youtube/answer/15424877?hl=en) · [YouTube encoding guidance](https://support.google.com/youtube/answer/1722171?hl=en)

## When another editor makes sense

- **CapCut Desktop** fits a version that needs styled captions or more animated text. Its editor can generate captions from a selected audio source and lets you edit the words, timing, and appearance. CapCut documents that some subtitle features vary by region and version, so check for any feature you need before cutting. [CapCut caption help](https://www.capcut.com/help/how-to-recognise-subtitles), [CapCut Desktop timeline](https://www.capcut.com/resource/ai-generation-and-full-timeline-editing-in-capcut-desktop)
- **Descript** fits a narration-heavy cut with many retakes. Editing the transcript edits the underlying media, and captions come from the transcript. Its free plan currently exports at 720p with a watermark, so a clean 1080p export requires a paid tier. [Descript editor](https://www.descript.com/tools/video-editor), [Descript pricing](https://www.descript.com/pricing)
- **HyperFrames with Codex** fits an editable, repeatable cut from provided footage. Use `$direct-product-videos` for pacing and how the footage proves the claim, `$hyperframes` for the HTML composition, and `$hyperframes-cli` for previews and export. **Remotion** is the equivalent option if the video project already uses React. [HyperFrames workflow](https://github.com/heygen-com/hyperframes/blob/main/docs/introduction.mdx) · [Remotion rendering](https://www.remotion.dev/docs/render)

## Copy-paste prompts

Give the assistant the audience, time budget, actual footage, exact evidence, and output format. Work in two passes so the edit can respond to the recordings. [OpenAI prompting guidance](https://help.openai.com/en/articles/10032626-prompt-engineering-best-practices-for-chatgpt)

**Plan the video in any chat assistant**

```text
Edit my spoken explanation into a roughly 90-second screen demo.
Use the attached transcript as the sample of how I actually talk.
Keep my laptop RAM and gaming story in my own words where they fit.
When the screen can show an action, put that in a recording cue.
Keep the Windows shortcut, Caps Lock tap, punctuation, read-aloud,
and screenshot examples. Give me spoken lines and cues for each cut.
Use measured numbers only if I supply their scope.
```

**Turn the actual takes into an edit**

```text
Use the attached SmallTalkAI clips and the approved shot plan. For each beat
return source filename, source in/out, output time, caption, and audio cue.
Keep the creator's reason for building it first, with memory proof in
the next beat. If an idle wait was removed, label the cut
“After idle timeout.” If I used manual unload, label it “After manual unload.”
Keep the OCR paste and the final word of the app's spoken sentence intact.
Flag any missing shot or unsupported claim. If you can edit the footage,
use $direct-product-videos and $hyperframes to make an editable 9:16 project
and render one 1080×1920 MP4. Check the memory shot and OCR paste in preview
and watch the export with sound.
```

**Reuse the finished cut for a post**

```text
Use the final clip transcript to write a YouTube Shorts title, a two-line
description, and one social post under 70 words. Lead with what happens to
memory when SmallTalkAI goes idle. Describe only actions visible in the
clip. Use a plain builder's voice and end with the GitHub download link.
```

## Ready-to-post copy

**I built a voice-typing app that gives memory back**

> I built SmallTalkAI to stay in the tray and free up model memory when it goes idle. Here’s how I use it to dictate a note, read it back, and copy text from a screenshot. [Download SmallTalkAI](https://github.com/yosef0H4/SmallTalkAI/releases/latest)
