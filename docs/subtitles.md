# Subtitles

Subtitles show what people say in a video, a call or a game as text on the screen. They have
their own model and their own choice of CPU or GPU, and never change the ones for voice typing.

## Using them

Turn them on in Settings, from the tray menu, with a shortcut, with
`smalltalkai-ctl subtitles on`, or on a phone from the quick settings.

They stay on top of other windows and clicks go through them. **Unlock to move** lets you drag
them; on a computer you can also pull their sides. Then press the lock on the subtitles.

| Listen to | Windows | Linux | Android |
| --- | --- | --- | --- |
| All sound | yes | yes | yes, Android asks each time |
| One app | yes | yes | no |
| Microphone | yes | yes | yes |

On Android an app can refuse to be heard. Most video and music apps with protected content do,
and so do calls. Choose the microphone for those.

## Model

Any voice typing model works. The one marked "Try first" is X-ASR, a small English and Chinese
model that runs well on the CPU. The CPU is also the starting choice for every model; the GPU is
there for those who want it.

Models that were not made for live text work too. `src/subtitles/live.rs` lets the model hear the
current line again and again. A word is settled once two passes in a row agree on it, and a pause
ends the line. The model rests at least three times as long as it works, so a slow model updates
less often instead of falling behind. If it still cannot keep up, the app says so.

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
