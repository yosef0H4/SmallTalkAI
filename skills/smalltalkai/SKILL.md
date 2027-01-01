---
name: smalltalkai
description: Control the SmallTalkAI desktop app. Use to turn live subtitles on or off, change any of its settings (subtitle look, voice typing, VR keyboard, shortcuts, reading aloud), download or switch its models, read text aloud, give a spoken task update, transcribe audio or video, or read text in an image.
---

# SmallTalkAI

<!-- executable -->
Use `smalltalkai` on Linux or `smalltalkai-ctl.exe` on Windows. If the command is unavailable, locate the installed app before continuing.
<!-- /executable -->

In PowerShell, use `&` before a quoted executable path. A command that fails has a nonzero exit code and says why. `--help` lists the rest.

## Subtitles

- **On or off.** `subtitles on` or `subtitles off`. `ping` tells whether they are on. They only work while the app runs.
- **Keep in place or let the user drag them.** `subtitles-lock on` or `subtitles-lock off`.
- **No model yet.** Install one as below, then turn them on.

## Live talking and typing to talk

- **Live talking.** `live-talk on` or `live-talk off`: another voice says what the user says. It plays only on `reading.live_talk.output_device` and `second_output_device`, and nowhere until the user has chosen one.
- **Say something as the user.** `settings say '{"text":"Hello"}'`, only when the user asks for exactly that: other people may hear it. `settings say-stop` stops it.

## Settings

Every setting is in one JSON file. The running app reloads it when it is saved.

1. `config path` prints where it is. `config defaults` shows every setting with its default value.
2. Edit only the values that were asked for, and keep the rest of the file. A setting that is left out has its default value. To change a model or where it runs, use `assets use` instead, as below.
3. Run `config check`. It names mistakes and settings that do not exist. Fix them before you report success.

Never edit this file for one job. The `media` commands take other settings for one run, as below.

Subtitles are under `subtitles`, voice typing under `speech`, `output` and `cleanup`, shortcuts under `general`, reading aloud and image text under `reading`, the keyboard and subtitles in a VR headset under `vr` (`vr.enabled` turns them on; they need SteamVR). Keys for online services are never in this file: ask the user to enter them in Settings.

## Models

The user chooses models in the app. Reading, transcribing and the rest use them by themselves. For another model in one job, use `--model` and `--on` below. This section is for changing what the app uses from now on, and for downloads: list, install, use.

- **See.** `assets list --for tts` (reading aloud), or `stt` (voice typing), `subtitles`, `ocr` (text in images). `--installed` leaves out what is not downloaded, and words search: `assets list cohere q8 --for stt`. Each model is one line of JSON. Commands take the `id`; `name` is what the model is really called and `from` is where it was published. Several can be alike, so tell the user the `name`, and ask when more than one fits. Prefer an installed one, then a recommended one in the user's language. Say how large a download is.
- **Download.** `assets install <id>`. It returns when the model is ready, which can take minutes.
- **Use.** `assets use <id> --for tts`, with the same names after `--for` as in the list, also `say` and `live-talk`. It chooses the engine. The answer says where the model runs, and its warnings belong in your reply.
- **Processor or graphics card.** `can_run_on` in the list says where each model can run, such as `cuda`, `vulkan`, `dawn` or `cpu`. Add `--on <place>` only when the user has a wish. Where that is impossible, the model runs elsewhere and a warning says so. `after_download` names the command that adds a place, such as `assets install nvidia-runtime` for `cuda`. Phonon runs only on the processor.
- **One language.** When each language has its own model (`used_for` in the list), add `--language ar`. Without it, the model is used for every language.
- **A file the user has.** `assets add <path> --for stt` (also `tts` or `ocr`) checks it, copies it and prints its ID. Speech takes a `.gguf` or a Whisper `.bin`; voices take a sherpa-onnx folder or archive; images take a folder with PaddleOCR `det`, `rec` and letter list. The app finds the right engine from the file. Only if it is wrong, write `"parakeet"` or `"crispasr"` under `speech.model_engines.<file name>`.
- **Remove.** `assets remove <id>`, only when asked.

## Sound and pictures

Speak only when requested. The saved model, voice and device are used without any option.

**Another model, device or setting for one run.** `media transcribe`, `media speak` and `media ocr` all take these. They change no saved settings, so there is nothing to back up or restore:

- `--model "cohere q8"`: a downloaded model, by ID or by words that fit only one. If none fits, the error names similar ones. Install one only if the user agrees to the download.
- `--on gpu`: also `cuda`, `vulkan`, `dawn` or `cpu`. Pass on a warning that it runs elsewhere.
- `--language en`: a code or an English name.
- `--set speech.processing_mode=one_shot`: any other setting, by its name in the settings file. Repeat it for more.

```text
media transcribe talk.mp4 --model "cohere q8" --on gpu
```

- **Spoken result.** Lead with the outcome. Use a few short sentences and say the next action only if there is one. Turn tables into their main takeaway. Skip Markdown, raw URLs, file paths, commands, and log dumps unless the user asks to hear them.
- **Read aloud.** Use the supplied text. Preserve it for verbatim reading and audio export.
- **Play.** Pass short text as one argument to `media speak <text> --background`, or use `media speak --file <path> --background` with a UTF-8 file. Pass paths as separate arguments. If piping text to `--stdin` from PowerShell, first set `$OutputEncoding = [System.Text.UTF8Encoding]::new($false)` in that shell so Windows PowerShell 5.1 preserves non-ASCII characters.
- **Another language or model, only if the user asks.** `--language ar` uses the model the user chose for Arabic. If the model does not have the language, the error names those that do: tell the user instead of switching.
- **After submission.** Continue without waiting for playback. Describe success as a handoff. If submission fails, include the error in your written reply. Launch or retry playback only if the user asks for it.
- **Export.** Run `media speak --file <path> --output <wav-path>` and wait for the file.
- **Transcribe.** `media transcribe <path>` takes a recording or a video in nearly any format, so do not convert it first. It prints the text and saves two files next to it: the text, and JSON with the time of every sentence and word. `--save text,json,srt,vtt` chooses the files (`srt` and `vtt` are captions), `--output-dir <folder>` the place, `--no-files` saves none, and `--json` prints it all. The answer ends with the model and where it ran. Some models, such as Moonshine and Qwen3-ASR, give no times: for captions, use Cohere Transcribe 2, Parakeet or Whisper. If it says that the sound could not be read, FFmpeg may help.
- **Many recordings.** Give all paths to one command, not one command each: the model is loaded once. Then it prints only the names of the saved files. One that fails does not stop the others. PowerShell does not expand `*.mp4`; pass `(Get-ChildItem *.mp4).FullName`. `--overwrite` replaces the files of an earlier run instead of saving `name (2)`.
- **Text in a picture.** `media ocr <image-path> --json`.
- If no model is chosen, say so and offer to install and choose one as above.
