# SmallTalkAI

<!-- impeccable:product-schema 1 -->

## Platform
adaptive

## Stack
Rust. The windows are drawn with Rune (MIT): `settings/` for Settings on every platform and `showcase/memory-demo/`. Windows has an AutoHotkey v2 shell, Linux a Rust shell, and Android a small Kotlin app for the keyboard, services and tiles. No JavaScript and no web page.

## Product Purpose
Dictation, reading aloud, typing to talk, text from pictures, and live subtitles, all on the user's own device. It should be the fastest and lightest way to do these things.

## Operating Context
Windows, Linux and Android. Settings is opened now and then; dictation, reading and subtitles run without it. Models run in separate processes that end when idle.

## Capabilities and Constraints
One `config.json` that people can edit by hand. Each change applies at once; every area, page, and the whole app can be reset. API keys stay in the system's vault or the Android Keystore. Settings and features are shared, and a platform only lists what it leaves out. The server is started from the command line. Preserve model routing, worker isolation, clipboard safety and platform shortcuts.

## Product Principles
- Fast and light: little memory, nothing running while idle.
- The words most people already know, in English and Arabic: CPU, clipboard, log. Not a description in place of a known name.
- Settings is grouped by what turns into what: voice to text, text to voice, screen to text. Nothing is called an accessibility feature.
- The user chooses devices, engines and models. Only the language may be detected.
- Say which device and engine something runs on, by its real name.
- On a phone, everything important is within reach of the thumb.

## Evidence on Hand
Rust tests, Settings operation tests, AutoHotkey tests, and Linux English/Arabic and GPU tests. No invented performance claims.
