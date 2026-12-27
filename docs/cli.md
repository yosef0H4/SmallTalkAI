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
16-bit PCM. `processing_mode: "streaming"` selects the chunked engine and the
respective streaming response. OpenRouter-style base64 `input_audio` JSON is
also accepted for transcription.

On Linux, `smalltalkai-linux` exposes non-interactive media operations under
`smalltalkai-linux media`. They use the same saved model, voice, device, and provider
configuration as the desktop services. Each command owns its inference workers
and releases them on completion, error, or Ctrl+C. The desktop and HTTP API can
continue using their own workers. These commands do not modify settings.

```text
smalltalkai-linux media transcribe recording.mp4 [--language english|arabic] [--json]
smalltalkai-ctl media transcribe recording.mp4 [--language english|arabic] [--json]
smalltalkai-linux media speak "Text to read" [--output speech.wav]
smalltalkai-linux media speak --file text.txt [--output speech.wav | --background]
cat text.txt | smalltalkai-linux media speak [--output speech.wav]
smalltalkai-linux media ocr scan.png [--json]
```

Transcription accepts audio or video understood by `ffmpeg`. The CLI converts
the audio stream to a temporary 16 kHz mono PCM WAV, then transcribes sequential
chunks with the saved provider. A local worker is reused for all chunks of the
command. Chunks target 25 seconds, choosing
the quietest 100 ms window in a nearby search range as their boundary; no
samples are overlapped or discarded. Each chunk is capped at 35 seconds. If a
recording has no quiet pause near a boundary, a word can still be split across
chunks. The CLI joins chunk transcripts with spaces and does not guess at
duplicate words, since there is no overlapping audio to compare. `ffmpeg` must
be installed and available on `PATH`. Conversion is limited to 30 minutes and
512 MiB of decoded WAV data; only one bounded chunk is copied into memory at a
time. The temporary directory is removed after the command finishes.
`--language` overrides saved language routing for this file and accepts only
the app's English and Arabic speech languages.

Transcription and OCR write plain text to stdout by default. With `--json`,
stdout contains `{"text":"..."}`. Errors are reported on stderr with a failing
exit status. Speak accepts positional text, `--file`, or stdin. With no
explicit source, piped stdin is read automatically; an interactive terminal
with no text source exits with an error instead of waiting. `--stdin` forces
stdin input. Input is UTF-8 and limited to 1 MiB, with file and stdin reads
bounded before allocating more. Without `--output`, the command plays through
your saved output device and waits for playback to finish. With `--output`, it
publishes a complete WAV file and preserves any existing file at the
destination.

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
path to your copy of SmallTalkAI.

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
as 24 kHz mono PCM, with a five-minute audio limit. The running reader service uses the selected runtime and device for each route; the HTTP speech endpoints use supervised workers and the same saved assignments. Automatic detection uses the bundled compressed fastText language-identification model.

OCR accepts an image path and uses the currently configured OCR provider and
language. All paths are ordinary arguments, so spaces and shell metacharacters
in file names or text remain data.

## Headless administration

Both `smalltalkai-ctl` and `smalltalkai-linux` have these commands. They start no audio or model.

```text
smalltalkai-ctl assets list --for subtitles     also stt, tts, say or ocr
smalltalkai-ctl assets install realtime_eou_120m-v1-q4_k.gguf
smalltalkai-ctl assets install kokoro
smalltalkai-ctl assets remove kokoro
```

`assets list` without `--for` prints everything there is to install, with engines, dependencies and
folders. Installing changes no settings. To use a model, write its ID in the settings file:

| For | Setting |
| --- | --- |
| Subtitles | `subtitles.model`; left out is the recommended one |
| Live talking | `live_talk.subtitles.model` hears you; `reading.live_talk.selection` is the voice |
| Voice typing | `speech.language_models`, or `speech.single_model_filename` with `speech.selection_mode` `single_model` |
| Reading aloud | `reading.speech.selection` |
| Type to talk | `reading.say.selection`; left out is the same as reading aloud |
| Text in images | `reading.ocr.selection` |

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

`smalltalkai-ctl media transcribe` returns only the transcript (or the requested
JSON object) on stdout. It shares the configured capture/remote STT path and
does not type or deliver the result into the active application.
