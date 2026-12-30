# Subtitles

Subtitles show what people say in a video, a call or a game as text on the screen. They have
their own model and their own choice of CPU or GPU, and never change the ones for voice typing.

## Using them

Turn them on in Settings, from the tray menu, with a shortcut, with
`smalltalkai-ctl subtitles on`, by asking an AI agent that has the [skill](cli.md#agent-skills), or on a phone from the quick settings.

They stay on top of other windows. On a computer clicks go through the words. Point at them and
three small marks show: a line to move them, a corner to resize them, and a lock. The marks leave
when the pointer rests. On a phone one finger moves the subtitles and two fingers resize them.

The color of the words can be chosen, and what is around them: an outline, a shadow or nothing,
with its own color and thickness. There can also be a box behind them, in any color and strength.
Transparency fades all of it together, up to 90%, so that what is behind stays visible.

In a headset they can also be shown [inside SteamVR](vr.md). What you say yourself can have its own
subtitles, with [live talking](live-talking.md).

The lock is optional. It keeps them in place and lets everything through. Lock them on the
subtitles, in Settings or with a shortcut; unlock them in Settings or with a shortcut.

| Listen to | Windows | Linux | Android |
| --- | --- | --- | --- |
| All sound | yes | yes | yes, Android asks each time |
| One app | yes | yes | no |
| Microphone | yes | yes | yes |

On Android an app can refuse to be heard. Chrome does, and most video and music apps with protected content,
and so do calls. Choose the microphone for those.

## Model

Any voice typing model works. The CPU is the starting choice for every model; the GPU is there
for those who want it. Three are marked with a star, and all write each word as it is spoken:

- Parakeet Realtime EOU (129 MB), the first choice: English, no punctuation.
- Earlybird 29M (18 MB): English, with punctuation. The soonest. It writes a word while it is still being
  said, often guesses the next one, and corrects itself on the way. Weaker when other people talk in the
  background. It always runs on the processor.
- Nemotron 3.5 Streaming (718 MB): many languages, with punctuation. Best on a GPU.

Measured on an i5-12600KF and an RTX 5080 with 28 seconds of clear speech (`tests/subtitles_live.rs`
with `SUBTITLES_REAL_TIME`). "Shows after" counts from the start of a word:

| Model | Shows after | Processor | Memory |
| --- | --- | --- | --- |
| Parakeet Realtime, CPU | 0.37 s | 0.6 of a core | 154 MB |
| Parakeet Realtime, GPU | 0.33 s | 0.1 of a core | 109 MB |

Both small models with 22 seconds of audiobook speech, on the same processor. The start and end of each word
are those that Cohere Transcribe 2 gives:

| Model | Shows after the start | After the end | Processor time | Memory |
| --- | --- | --- | --- | --- |
| Earlybird | 0.19 s | 0.07 s before it | 5.6 s | 44 MB |
| Parakeet Realtime | 0.46 s | 0.21 s | 10.9 s | 140 MB |

Earlybird's engine is part of the speech worker (`src/infer/earlybird.rs`) and uses one core. On the RTX 5080
a step of 80 ms took 22 ms, about what one core needed (17 to 29 ms), so there is no version for graphics cards.
Since the table was made it became twice as fast: 16 seconds of a video take 3.9 seconds of one core, not 8.2.
It answers with the whole line each time (`src/infer/rewritten.rs`). A line that goes on is cut at a short silence,
since the work grows with its length.

A word is settled once it has been the same for 0.4 seconds, or once four newer ones follow it. From then on it never
changes, even when the model changes its mind, and live talking says it. A word that is still open changes
only when the model writes the same twice in a row. With 4.5 minutes of a video and two audiobooks
that left 8.8% wrong words, and 9.1% when everything could change, compared with Cohere Transcribe 2.

## Lines

`src/subtitles/rows.rs` decides for every platform which words are in which line. A line keeps beginning
where it began, also when its words are taken back, so the text only ever scrolls up. The first line has its place at the top of
the room for all lines, so a second one does not move it. The text goes up smoothly in 0.2 seconds, except
in a headset or when animations are turned off in Windows or on the phone.

This follows [Google's research on live captions](https://research.google/blog/modeling-and-improving-text-stability-in-live-captions):
its readers preferred words that stay to words that are corrected, and 123 people found captions with steady lines
and smooth scrolling easier to read and less tiring.

## Speed

Parakeet's library starts a thread for every core, and they stay busy between two pieces of sound:
5.5 cores for the same speed. So its worker sets `OMP_WAIT_POLICY=PASSIVE` and keeps to two cores. On
Linux it is also twice as fast this way: 0.44 instead of 0.92 seconds for each second of sound.

On a phone the library would start eight threads, wait for the slowest core and fall behind. The
app gives it up to four (`PARAKEET_THREADS`) and keeps them on the fast cores.

Earlybird took more work than that. On a phone it once fell so far behind that most words were wrong, for
these reasons:

- The Android library was built to be small, and then has no vector instructions. That alone made Earlybird
  five times as slow. `android/build-apk.py` builds this part for speed, and stops if the instructions are missing.
- Every step went through the whole line again. A word that has stayed the same for 1.2 seconds now stays until
  the line ends, which leaves less than half of the work.
- The weights were unpacked for exact sums. Now they stay in the 4 bits of the file, and `src/infer/sums.rs` adds
  up whole numbers. Only the three layers that hear the sound itself are exact, as in
  [the LiteRT version](https://huggingface.co/mlboydaisuke/Earlybird-29M-LiteRT): without that, words go missing.
- A phone works on 160 ms of sound at a time, instead of 80.

With 8 minutes of audiobooks (73 parts of LibriSpeech) 9.1% of the words were wrong while they were being
written, and 9.8% before all this.

The Android emulator on a PC translates every instruction for phones, so it says little about their speed. But a
build that falls behind there is worth a look, and it must be the real APK: a library built for the PC's own
processor hides mistakes of this kind. `llvm-mca -mcpu=neoverse-n2` estimates how long a loop takes on a phone.

`models::streams` lists the models that hear each piece of sound once, 40 ms or longer, and answer
with the new words or the line.

Models that were not made for live text work too. For them `src/subtitles/live.rs` lets the model hear the
current line again and again. A word is settled once two passes in a row agree on it, and a pause
ends the line. The model rests at least three times as long as it works, so a slow model updates
less often. If any model still falls behind, old sound is skipped so that the text stays with
what is being said now, and the app says so once.

Parakeet Realtime also tells when a speaker finished. The app then starts it fresh, as it would write the
last words again when somebody goes on, and gives it no more sound until then.

Windows keeps only 30 ms of the computer's sound for us, so `computer_sound.rs` collects it at
every signal, each 10 ms. Reading it less often loses sound without any error.

Nothing runs while nobody talks. After the usual idle time the model is put away, and the next
words load it again without being lost.

## Code

| Part | Where |
| --- | --- |
| Which words to show and when to run the model | `src/subtitles/live.rs`, all platforms |
| Model, device and threads | `src/subtitles/mod.rs`, all platforms |
| Sound of the computer or one app | `src/capture/computer_sound.rs` |
| How the text looks on a computer | `src/subtitles/panel.rs` |
| Windows and Linux windows | `src/subtitles/window_win32.rs`, `window_linux.rs` |
| Android sound and window | `Subtitles.kt`, `SubtitlesWindow.kt` |
| Settings page | `settings/src/subtitles.rs`, all platforms |

On a computer they have their own worker process, on Android a process that also holds the
window. Turning them off ends it.
