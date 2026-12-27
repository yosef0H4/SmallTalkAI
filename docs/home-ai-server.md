# This PC as a speech and OCR server

This setup uses the installed Debian package, a systemd user service with boot
lingering, and token-authenticated LAN/Tailscale access. The API base URL is:

```text
http://100.85.156.101:8765/v1
```

## Generate your server token

Run these commands **on the server as your ordinary user**. They replace the
bootstrap token used during setup. Generating a token in the desktop keyring
alone does not replace the headless service's environment file.

```bash
smalltalkai credentials generate server --activate
```

To retrieve it for your client, open `~/.config/smalltalkai/server.env` locally and
copy only the value after `=`. Keep it private. Repeating the commands rotates
the token and requires updating every client.

`--activate` saves the generated key for the background service, restarts it,
and prints the activated key. `--stdout` only prints a fresh key: it does not
change the running server. Copying a printed-only key into a client gives HTTP
401 until that key is installed on the server.

## Connect another device

1. Install [Tailscale](https://tailscale.com/docs/how-to/quickstart) on your laptop
   or phone, and sign in to the same tailnet as this PC. Approve the device if
   your tailnet requires approval. See [adding a device](https://tailscale.com/docs/features/access-control/device-management/how-to/set-up).
2. Keep Tailscale connected on both devices. On a laptop, check the route with
   `tailscale ping 100.85.156.101`.
3. In your application's OpenAI-compatible provider settings, enter the base URL
   above and your server token as its API key.
4. Choose the feature-specific model below. These are API aliases for the
   server's selected models; downloading another model does not make it a
   separate per-request API model.

| Feature | Model | Endpoint |
| --- | --- | --- |
| Text to speech | `kokoro-v1` | `POST /v1/audio/speech` |
| Speech to text | `configured-stt` | `POST /v1/audio/transcriptions` |
| Image OCR | `smalltalkai-ocr` | `POST /v1/chat/completions` or `/v1/responses` |

The OCR endpoint reads text from images. It does not provide general chat or
visual reasoning. This setup does not host a general-purpose chat LLM.

## Verify from the laptop

In Bash, read the token without saving it in shell history:

```bash
read -rsp 'Server token: ' SMALLTALKAI_TOKEN; echo
export SMALLTALKAI_TOKEN
curl --fail http://100.85.156.101:8765/v1/models \
  -H "Authorization: Bearer $SMALLTALKAI_TOKEN"
```

Generate a WAV:

```bash
curl --fail http://100.85.156.101:8765/v1/audio/speech \
  -H "Authorization: Bearer $SMALLTALKAI_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"model":"kokoro-v1","voice":"af_heart","input":"The server is ready.","response_format":"wav"}' \
  --output speech.wav
```

Transcribe a recording:

```bash
curl --fail http://100.85.156.101:8765/v1/audio/transcriptions \
  -H "Authorization: Bearer $SMALLTALKAI_TOKEN" \
  -F model=configured-stt -F language=en -F file=@recording.wav
```

Add `-F response_format=srt` for captions, or `vtt`, `text`, or `verbose_json` for the time of every
word. A video can be sent as well.

## Use SmallTalkAI on the laptop

Put this in the laptop's settings file, next to what is there already. `smalltalkai-ctl config path`
prints where the file is.

```json
{
  "speech": {
    "provider": "remote_openai_compatible",
    "remote_openai_compatible": {
      "base_url": "http://100.85.156.101:8765/v1",
      "model": "configured-stt",
      "fallback_to_local": false,
      "timeout_ms": 180000
    }
  },
  "reading": {
    "speech": {
      "provider": {
        "kind": "open_ai_compatible",
        "base_url": "http://100.85.156.101:8765/v1",
        "model": "kokoro-v1",
        "voice": "af_heart",
        "format": "wav"
      }
    },
    "ocr": {
      "provider": {
        "kind": "open_ai_compatible",
        "base_url": "http://100.85.156.101:8765/v1",
        "model": "smalltalkai-ocr",
        "api": "chat_completions"
      }
    }
  }
}
```

Then check it and save the token:

```bash
smalltalkai-ctl config check
smalltalkai-ctl credentials set stt --env SMALLTALKAI_TOKEN
smalltalkai-ctl credentials set speech --env SMALLTALKAI_TOKEN
smalltalkai-ctl credentials set ocr --env SMALLTALKAI_TOKEN
unset SMALLTALKAI_TOKEN
```

The laptop app reloads the file by itself. On Windows, use `smalltalkai-ctl.exe`.
Credentials stored this way require the client's OS credential vault.

## Manage the server

```bash
systemctl --user status smalltalkai-server
journalctl --user -u smalltalkai-server -n 50 --no-pager
systemctl --user restart smalltalkai-server
systemctl --user stop smalltalkai-server
systemctl --user disable smalltalkai-server
smalltalkai-ctl assets list
```

The service starts without a desktop login because lingering is enabled. Model
workers can unload when idle; the API stays running and reloads them on demand.
Keep the PC powered on and disable automatic suspend in its power settings.
No router port forwarding is needed for Tailscale. This host listens on
its own Tailscale address and requires a bearer token.

On this PC, sleep, suspend, hibernate, and hybrid-sleep systemd targets are
masked so a sleep request cannot interrupt serving. To allow sleep again:

```bash
sudo systemctl unmask sleep.target suspend.target hibernate.target hybrid-sleep.target
```

## Installed setup

The Debian 13 host has one Q8 STT model for each of the ten pinned Parakeet
families, both Kokoro and Supertonic 3, and all 34 OCR
bundles. All 77 catalog assets, including runtime dependencies, are verified
installed. Models and assets occupy about 14 GB in the user data directory.

The active configuration uses Vulkan on the GTX 1070 for English and Arabic
STT, Kokoro on CPU for TTS, and the Arabic/English Paddle bundle on CPU for OCR.
CUDA libraries are installed, but the pinned CUDA 13 Parakeet runtime reports
`CUDA driver version is insufficient for CUDA runtime version` with this
machine's NVIDIA 550 driver. Vulkan inference was tested successfully. No GPU
driver upgrade was performed.

The API has been tested locally through the PC's Tailscale address and through
isolated loopback clients. Connecting a second physical device remains your
final network check. Tailscale access rules and device approval still apply.

Privacy settings verified on the live host: `diagnostics.log_transcripts=false`,
`privacy.log_content=false`, `privacy.hide_text_in_notifications=true`, and AI
cleanup disabled. Temporary audio/image files used for processing are removed
after requests; the reader's capture, requests, and CLI folders were empty after
the installed-client checks. Requests without a valid bearer token are rejected.

Validation on this host passed: inference with all 11 STT and 34 OCR bundles;
non-silent speech from both TTS models; the OpenAI SDK/client interoperability
suite against the installed binaries; installed-package smoke checks; formatting,
Clippy with warnings denied, static/Linux/IPC checks; and 354 Rust tests across
the workspace's release targets. Release tests were staged with the same
`lid.176.ftz` language asset shipped in the package. These checks do not establish
recognition accuracy for every supported language or native Windows behavior.

Two CLI issues were corrected during setup: STT GGUF IDs can now be installed
headlessly through `assets install`, and installations track the parent job
while dependencies download. Regression tests cover both paths.

Persistent setup files:

- Installed package: `/usr/lib/smalltalkai/`; rebuild with
  `scripts/package-debian-release.sh`, which needs Podman. The `.deb` remains under
  `artifacts/linux-release/`.
- Boot service source: `packaging/linux/smalltalkai-server.service`; installed
  under `/usr/lib/systemd/user/` and enabled for this user.
- Token: `~/.config/smalltalkai/server.env` (mode 0600).
- App configuration: `~/.config/smalltalkai/config.json`.
- Reader configuration and assets:
  `~/.local/share/smalltalkai/`.
- STT models: `~/.local/share/smalltalkai/models/`.

Repository changes also include the CLI fix in `src/admin.rs`, its integration
test in `tests/admin_assets.rs`, the command example in `docs/cli.md`, and
installed-binary/runtime overrides in `scripts/test-openai-server-e2e.py`.

To use a different installed model, name it in the server's settings file
(`smalltalkai-ctl config path`), run `smalltalkai-ctl config check`, then
`systemctl --user restart smalltalkai-server`. For example:

```json
{
  "speech": { "selection_mode": "single_model", "single_model_filename": "tdt_ctc-110m-q8_0.gguf" },
  "reading": {
    "speech": { "selection": { "mode": "single_model", "single": { "model": "supertonic3", "runtime": "sherpa-cpu" } } },
    "ocr": { "selection": { "mode": "single_model", "single": { "model": "paddle-en-pp-ocrv5-mobile-rec", "runtime": "paddle-cpu" } } }
  }
}
```

A 401 response means the token is missing or wrong. A connection failure means
the service, Tailscale route, tailnet access policy, or host firewall needs
checking. An inference error needs the service journal; model installation and
successful inference are separate checks.

New server configurations start disabled and use `127.0.0.1:8765` when enabled.
For access from a tailnet, enable **Allow connections from other devices** in
the Settings server panel and set **Bind IP and port** to the server's own
Tailscale address, such as `100.85.156.101:8765`. Use brackets around an IPv6
address, for example `[fd7a:115c:a1e0::1]:8765`.

An existing `0.0.0.0` or `[::]` configuration must be changed to a specific
address before the API can start. The client still uses the same bearer token.
Tailscale encrypts traffic between tailnet devices. For connections outside an
encrypted private network, keep the API on loopback behind an HTTPS reverse
proxy that forwards `Authorization`.
