# Command line

`smalltalkai-ctl` does what a file cannot: turn things on, download models, read aloud. On Windows
it is in the `runtime` folder of the app. Everything that is a setting is in one JSON file instead.
There is no command line on a phone.

```text
smalltalkai-ctl ping                      is the app running, and are subtitles on
smalltalkai-ctl subtitles on|off|toggle
smalltalkai-ctl subtitles-lock on|off|toggle
smalltalkai-ctl live-talk on|off|toggle   another voice says what you say
smalltalkai-ctl cancel                    stop voice typing
smalltalkai-ctl reader-action read_selection
smalltalkai-ctl settings say '{"text":"Hello"}'   say it like the typing window does
smalltalkai-ctl settings say-stop
smalltalkai-ctl settings say-phrases      the quick sentences, and which have their sound
smalltalkai-ctl settings say-make         make the missing sounds
```

These need the running app. A command that fails says why and has a nonzero exit code.

## Settings

```text
smalltalkai-ctl config path               where the settings file is
smalltalkai-ctl config defaults           every setting with its default value
smalltalkai-ctl config check              name mistakes, also settings that do not exist
```

Edit the file with anything. The running app reloads it when it is saved. With a mistake in it, the
app keeps the settings it had and shows what is wrong. A setting that is left out has its default.
See [configuration](configuration.md).

On Linux, `smalltalkai settings` opens the Settings window. On Windows it is in the tray menu.

## Media

Dictation and Read aloud each remember a processing mode. With no CLI
override, `media transcribe` and `media speak` use the corresponding saved
setting. **Chunked (recommended)** is the default. Pass
`--processing-mode one-shot` for one request to the model, or
`--processing-mode chunked` to override a saved One shot setting. Very large
one-shot inputs can exceed model or device limits.

The OpenAI-compatible HTTP server accepts `processing_mode` on
`/v1/audio/transcriptions` and `/v1/audio/speech` and uses the host's saved mode
when the field is omitted. It splits the uploaded audio
or input text itself in chunked mode. Clients can request OpenAI-style
transcript events with the multipart field `stream=true`. The transcript
stream starts after the complete upload. Speech uses
`stream_format: "audio"` with `response_format: "pcm"` for raw 24 kHz mono
16-bit PCM, the rate OpenAI clients expect. `response_format: "wav"` keeps the
voice's own rate, such as 44.1 kHz for Supertonic, and sounds better. `processing_mode: "streaming"` selects the chunked engine and the
respective streaming response. OpenRouter-style base64 `input_audio` JSON is
also accepted for transcription.

On Linux, `smalltalkai-linux` exposes non-interactive media operations under
`smalltalkai-linux media`. They use the same saved model, voice, device, and provider
configuration as the desktop services. Each command owns its inference workers
and releases them on completion, error, or Ctrl+C. The desktop and HTTP API can
continue using their own workers. These commands do not modify settings.

```text
smalltalkai-ctl media transcribe recording.mp4 [more files] [--save text,json,srt,vtt]
                                 [--output-dir FOLDER] [--overwrite] [--no-files] [--json]
smalltalkai-ctl media transcribe talk.mp4 --model "cohere q8" --on gpu
smalltalkai-linux media speak "Text to read" [--output speech.wav]
smalltalkai-linux media speak --file text.txt [--output speech.wav | --background]
smalltalkai-linux media speak "مرحبا" --language ar
smalltalkai-linux media speak "Hello" --model phonon [--on cpu]
cat text.txt | smalltalkai-linux media speak [--output speech.wav]
smalltalkai-linux media ocr scan.png [--json]
```

### Other settings for one run

Without options, the `media` commands use what is chosen in the app. These options are for one run.
The saved settings are read, changed in a copy, and the command runs with that copy, so the same
limits hold and the settings file is not touched:

| Option | What it does |
| --- | --- |
| `--model NAME` | This downloaded model works. Some words of its name are enough when only one has them: `"cohere q8"`. |
| `--on PLACE` | It runs there: `cpu`, `gpu`, `cuda`, `vulkan` or `dawn`, as with `assets use` below. |
| `--language ar` | The language, as a code or its English name. With a model for each language, the one for Arabic works. |
| `--set NAME=VALUE` | Any other setting, by its name in the settings file. It can be used several times. |

```text
smalltalkai-ctl media transcribe talk.mp4 --set speech.processing_mode=one_shot
smalltalkai-ctl media speak "Hello" --set reading.speech.selection.single.speed_percent=130
```

`--set` does not go with `speak --background`, which the running app plays with its own settings.

`media transcribe` takes a recording or a video: MP4, MOV, MKV, WebM, MP3, M4A, AAC, WAV, FLAC,
OGG, Opus, AIFF, CAF and more. On Windows also WMA, WMV, AVI, MPG and TS. FFmpeg is only needed for
what is left, such as AC3 sound in a film, and those Windows formats on Linux.

It prints the text and saves two files next to the recording: `recording.txt` with the text, and
`recording.json` with the text and the time of every sentence and word, in the shape of OpenAI's
`verbose_json`. `--save` chooses other files: `srt` and `vtt` are captions for a video player.
`--output-dir` chooses the folder and `--no-files` saves nothing. A file that is there already is
kept, and the new one gets a number. With `--overwrite` it is replaced.

Several recordings in one command load the model once. Then only the names of the saved files are
printed, and with `--json` there is one line for each recording. When one fails, the others go on,
and the exit code is not zero. The model and where it ran are on stderr, and in the JSON as `model`
and `runs_on`.

Not every model knows when a word was said. Moonshine and Qwen3-ASR, among others, give only
the text: then the JSON file has no times, and captions cannot be saved. Cohere Transcribe 2, Parakeet,
Earlybird, Whisper, Canary, Phonon-2, GigaAM and Nemotron give times. An online service is asked for them, and asked
again without when it refuses.

A long recording is cut at quiet places into pieces of up to 35 seconds.

Transcription and OCR print plain text by default. With `--json`, OCR prints `{"text":"..."}` and
transcription also `segments`, `words` and the `files` it saved. Errors are on stderr with a failing
exit status. Speak accepts positional text, `--file`, or stdin. With no
explicit source, piped stdin is read automatically; an interactive terminal
with no text source exits with an error instead of waiting. `--stdin` forces
stdin input. Input is UTF-8 and limited to 1 MiB, with file and stdin reads
bounded before allocating more. Without `--output`, the command plays through
your saved output device and waits for playback to finish. With `--output`, it
publishes a complete WAV file and preserves any existing file at the
destination.

### Which voice reads

`media speak` uses what is chosen in the app: the model, its voice and where it runs. Nothing about
models needs to be said. `--model`, `--on` and `--language` work with `--output` and `--background`
too. A model keeps the voice and speed that were chosen for it. When the model does not have the language, nothing is
read, and the error names the downloaded models that do. Phonon, for example, has only English.

Windows PowerShell 5.1 uses ASCII by default when piping text to an executable.
Use a UTF-8 file with `--file`, or set
`$OutputEncoding = [System.Text.UTF8Encoding]::new($false)` in the shell before
piping text to `--stdin`.

`--background` hands the text to SmallTalkAI's desktop Reader as a new read and
returns after it is accepted. The Reader plays chunks as they are ready through
your saved output device. Use Read aloud in SmallTalkAI to start the Reader if
it is closed. A remote or hosted agent needs local shell access to play audio
on your computer.

## Agent skills

Open **Settings → System → Agent skills** to install or update the skill for
Codex, Claude Code, Cursor, or OpenCode. The installed skill includes the full
path to your copy of SmallTalkAI. After an update of the app, the skills it installed are updated
when it starts. To keep changes of your own, remove the line `<!-- Installed by SmallTalkAI -->`.

The same section previews the personalized Markdown for manual setup.
**Copy Markdown** copies the text to the clipboard. **Save SKILL.md** writes
it to Downloads. Place the file in the agent’s `skills/smalltalkai/` folder
as `SKILL.md`.

You can also ask an agent to run the install command. Replace `codex` with
`claude-code`, `cursor`, or `opencode` if needed.

```sh
smalltalkai skills install codex
```

On Windows, the default installer location works from PowerShell:

```powershell
& "$env:LOCALAPPDATA\Programs\SmallTalkAI\runtime\smalltalkai-ctl.exe" skills install codex
```

Use `--project` to install only in the current project. Run `skills list` to
check detection and installation. If the agent does not see a newly installed
skill, start a new session. Try “Tell me the result out loud when you’re done.”

On Linux, `python3 scripts/test-media-oneshot.py --bin-dir target/debug` checks
these lifetimes with the built CLI, Reader, speech and OCR workers, and the
test-only `smalltalkai_mock_infer` binary.

When automatic language selection is enabled, file speech rendering routes
each detected text unit through its saved language assignment. Ambiguous units
inherit the current route. Output from different voices is combined in order
as a mono WAV file at the best sample rate of these voices, with a five-minute audio limit. The running reader service uses the selected runtime and device for each route; the HTTP speech endpoints use supervised workers and the same saved assignments. Automatic detection uses the bundled compressed fastText language-identification model.

OCR accepts an image path and uses the currently configured OCR provider and
language. All paths are ordinary arguments, so spaces and shell metacharacters
in file names or text remain data.

## Headless administration

Both `smalltalkai-ctl` and `smalltalkai-linux` have these commands. They start no audio or model.

```text
smalltalkai-ctl assets list --for subtitles     also stt, tts, say, live-talk or ocr
smalltalkai-ctl assets list --for tts --installed   only the downloaded ones
smalltalkai-ctl assets list cohere q8 --for stt     only those with these words in the name
smalltalkai-ctl assets install realtime_eou_120m-v1-q4_k.gguf
smalltalkai-ctl assets install kokoro
smalltalkai-ctl assets use kokoro --for tts     like choosing it in the app
smalltalkai-ctl assets use kokoro --for tts --on cpu
smalltalkai-ctl assets remove kokoro
```

`assets list` without `--for` prints everything there is to install, with engines, dependencies and
folders. Installing changes no settings.

The list is JSON with one model on each line. In it, `id` is what commands and the settings file use. `name` is what the model is called where
it was published, and `from` is that place: `phonon` is `phonon-31m-en` from
`huggingface.co/gradium/phonon-31m-en`. Commands take the name too. When a name fits no model exactly,
or several, nothing is chosen and the error lists the similar ones. `in_use` marks the chosen model,
and `used_for` the languages it is chosen for.

`assets use` works like choosing a model in the app: it also picks the engine that the model needs.
`--for` takes the same names as `assets list`. With `--on` you choose where the model runs. The list
shows the places under `can_run_on`:

| Place | Meaning |
| --- | --- |
| `cpu` | The processor |
| `gpu` | The graphics card, in the way that comes first |
| `cuda` | An NVIDIA card with NVIDIA's engine, which `assets install nvidia-runtime` downloads |
| `vulkan` | Any graphics card, for voice typing and subtitles |
| `dawn` | Any graphics card, for reading aloud and text in images |

`after_download` in the list names places that need a download first, and the command for it.

With several graphics cards, the list shows an ID for each, which `--on` takes too. Without `--on`, a
model stays where the last one ran. When a model cannot run in a place, there is a warning and it
runs elsewhere: Phonon, for example, runs only on the processor. `--language ar` chooses the model of
one language, when each language has its own.

The same in the settings file, by model ID:

| For | Setting |
| --- | --- |
| Subtitles | `subtitles.model`; left out is the recommended one |
| Live talking | `live_talk.subtitles.model` hears you; `reading.live_talk.selection` is the voice |
| Voice typing | `speech.language_models`, or `speech.single_model_filename` with `speech.selection_mode` `single_model` |
| Reading aloud | `reading.speech.selection` |
| Type to talk | `reading.say.selection`; left out is the same as reading aloud |
| Text in images | `reading.ocr.selection` |

A model that is written beside an engine that cannot run it runs on the processor. `config check` and
the `media` commands warn about that.

An asset cannot be removed while it or one of its dependencies is assigned.

### Your own models

Settings → Models has **Add model…** and **Open folder**. The same from a command line:

```text
smalltalkai-ctl assets add my-model.gguf --for stt
smalltalkai-ctl assets add vits-piper-ar_JO-kareem-low.tar.bz2 --for tts
smalltalkai-ctl assets add my-ocr-folder --for ocr
```

Files can also be put in the folder by hand. They are listed when Settings is opened or comes back
to the front.

| For | In the `models` folder | What works |
| --- | --- | --- |
| Voice typing, subtitles | the file itself | `.gguf` for parakeet.cpp or CrispASR, Whisper `.bin` |
| Reading aloud | `voices/<name>/` | Voices for sherpa-onnx: Piper and other VITS, Kokoro. Phonon folders as downloaded from Hugging Face; some of these are for personal use only |
| Text in images | `images/<name>/` | PaddleOCR as ONNX: one `det`, one `rec`, and the list of letters as `.txt` |

The ID in the settings file is the file name, `voices/<name>` or `images/<name>`. The speakers of an
added voice are `sid:0`, `sid:1` and so on. A model on the same drive takes no extra space.

Each speech file runs on one engine, and the app reads from the file which one that is. If it is
wrong about a new kind of model, choose the engine beside the model in Settings, or write it down:

```json
{"speech": {"model_engines": {"my-model.gguf": "crispasr"}}}
```

The other value is `parakeet`. The file is then listed even if the app does not recognize it.
On which device the engine runs is a separate choice, as for every other model.

Credentials are kept in the OS credential vault, not in JSON config or command
arguments. Set a credential from a pipe or a named environment variable; the CLI
never prints its value:

```text
printf '%s' "$SMALLTALKAI_AI_API_KEY" | smalltalkai-ctl credentials set ai --stdin
smalltalkai-ctl credentials set ocr --env OCR_API_KEY
smalltalkai-ctl credentials set stt --env SMALLTALKAI_STT_API_KEY
smalltalkai-ctl credentials list
smalltalkai-ctl credentials remove ai
smalltalkai-ctl credentials generate server --activate
```

On a packaged Linux server, `credentials generate server --activate` writes the
new key to the private service environment file and restarts the background
service before printing it. On Windows, it saves the key in Credential Manager
and starts or restarts the background API process before printing it. Enable
server mode in Settings first. Use `serve --background` to start the API with the
saved key and `serve --stop` to stop it. The Windows background process lasts
until you stop it or sign out.

`--stdout` prints a key without saving or activating it, and emits a reminder on
stderr. Remote STT connections may be saved before
choosing a model, but transcription still requires a model. This server
advertises `configured-stt`, `kokoro-v1`, and `smalltalkai-ocr`, with feature hints
so STT discovery does not offer OCR or TTS aliases.

The `stt` credential is independent from the `ai` cleanup credential.

Settings also keeps STT, TTS, and OCR client connections independent. Each has
its own **Save connection** and **Clear key** controls. Saving one connection
preserves other unsaved settings; clearing its key leaves the URL and the other
features' keys intact. A blank key field retains an existing saved key until
Clear key is pressed.

Model and voice suggestions refresh after a 600 ms pause in URL/key edits.
Refresh icons beside their fields retry discovery. Discovery uses GET requests,
never inference; a missing model catalog does not prevent entering a model ID.
The usual base URL is `http://100.85.156.101:8765/v1`; a matching full endpoint
such as `/v1/audio/speech` is also accepted without duplicating its path. Custom
prefixes and query parameters are preserved. STT permits HTTP for private IP
networks, including Tailscale, and requires HTTPS for public hosts.
See [provider client settings research](research/provider-client-settings.md)
for the source-backed URL and discovery contract.

`smalltalkai-ctl serve` starts the installed headless reader API controller in the
foreground. It does not require the capture service or a desktop session.

`smalltalkai-ctl media transcribe` prints only the transcript (or the requested
JSON object) on stdout; the names of saved files are on stderr. It shares the configured capture/remote STT path and
does not type or deliver the result into the active application.
