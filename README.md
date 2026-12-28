# SmallTalkAI

I built SmallTalkAI because I kept closing my dictation app to free up RAM, then reopening it the next time I wanted to type something. I wanted to leave it running, even while playing a game. SmallTalkAI loads each model when you need it. After a while with nothing to do, the worker exits and frees its memory.

SmallTalkAI is open source and runs on Windows and Linux. Speech and screenshots stay on your computer.

![SmallTalk voice typing showcase](gifs/showcase%2C%20with%20actual%20real%20time%20speed.webp)

## Get started

[Download for Windows](https://github.com/yosef0H4/SmallTalkAI/releases/latest) or [install on Ubuntu, Fedora or Arch/Omarchy](docs/linux-installation.md). Open Settings from the tray and pick the models you want during setup. Setup uses the runtimes below when it detects a compatible dedicated GPU. Otherwise, it uses CPU for all three features. You can change each runtime during setup or later.

## What I use it for

- **Dictation.** Hold the record shortcut, talk, and let go. SmallTalkAI starts loading the model while you’re talking, then types or pastes into the app you’re already using. On Windows, the default is **Caps Lock + S**. I usually turn off punctuation and enable lowercase for casual messages.
- **Read aloud.** Select part of an article or an agent’s reply and listen while you do something else. For English we recommend Phonon, which is small and quick, and for other languages Supertonic 3. Kokoro and mesm-tts are there too.
- **Type to talk.** Type in a small window, press Enter, and a voice says it, in the room or through the microphone of a call or game. [How to set it up](docs/type-to-talk.md).
- **Live talking.** Talk, and another voice says it a moment later through the microphone of a call or game. [How to set it up](docs/live-talking.md).
- **Screenshot to text.** Draw a box around text you can’t select, like a line in an image, then paste the extracted text wherever you need it.

Windows uses AutoHotkey for shortcuts and text delivery. You can even stop Caps Lock from toggling caps so it’s free for shortcuts. On Wayland, SmallTalkAI uses the desktop’s Global Shortcuts and Remote Desktop portals.

## Recordings and videos

Open any recording or video in **General → Text and files**, on a computer or a phone, and get what is said in it. With most speech models you also get the time of every word, and can save captions (SRT or VTT) or JSON. From the [command line](docs/cli.md#media): `smalltalkai-ctl media transcribe video.mp4`.

## Android keyboard

SmallTalkAI for Android is a full keyboard with a talk key that is always there. It types English and Arabic, suggests and corrects words, writes words you swipe, finds emoji by what you call them, and has undo, redo, copy, cut and paste one tap away. A smaller voice-only keyboard comes with it, for people who type with another one. [More about the Android app](android/README.md).

> ### Built on Shebang DevBoard
>
> The typing is **[Shebang DevBoard](https://github.com/aquilaelabs/Shebang-DevBoard)** by **Stencil923 (aquilaelabs)**, an open source keyboard under the MIT license. Its touch handling, corrections, swiping and word prediction are the reason this keyboard is good. If you like it, give [their project](https://github.com/aquilaelabs/Shebang-DevBoard) a star.

## Performance with the defaults

On my Windows PC with a Core i5-12600KF and RTX 5080, the whole app used **119 MiB of RAM idle**, including AutoHotkey. With Vulkan dictation loaded, it settled at **200 MiB**. The app briefly reached about **481 MiB** during a first request.

| Feature | Default runtime | First use | Model already loaded | Peak worker RAM | Worker VRAM |
| --- | --- | ---: | ---: | ---: | ---: |
| Dictation · 7.4-second recording | Vulkan | 2.38 s | 64 ms | 395 MiB | 227 MiB |
| Read-aloud · Kokoro | Dawn | 4.09 s | 605 ms | 469 MiB | 822 MiB |
| Read-aloud · Supertonic 3 | Dawn | 2.37 s | 225 ms | 308 MiB | 318 MiB |
| OCR · 1080p screenshot | CPU | 415 ms | 203 ms | 153 MiB | 0 MiB |

First use includes loading the model. Dictation starts loading while you talk. Read-aloud starts loading when you ask it to speak. Its timings cover generating the full sample sentence. [See the full benchmark results](docs/performance.md).

If you use read-aloud often and have a compatible NVIDIA GPU, CUDA is an optional way to speed up repeat requests. It uses more memory, and the first request can still take longer. It is one download that all models share: **Models → Get CUDA…**.

[CLI and agent setup](docs/cli.md#agent-skills) · [Architecture](docs/architecture.md) · [Testing](docs/testing.md) · [MIT license](LICENSE) · [Third-party notices](THIRD_PARTY_NOTICES.md)
