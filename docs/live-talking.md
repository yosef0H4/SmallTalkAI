# Live talking

You talk, and another voice says it for you, a moment later. For games and calls where you don't
want your own voice to be heard, or where people understand another voice better.

It runs in the background until you turn it off, on Windows and Linux. A phone has no virtual
microphone for other apps, so it is not there.

## Setting it up

Everything is in **Settings → Text to voice → Live talking**.

1. Get a virtual microphone, as described in
   [Type to talk](type-to-talk.md#use-it-as-your-microphone). On Linux there is nothing to install.
2. Choose it as one of the two **audio devices**. The other one can be your headphones, to hear what others
   hear, or **None**. Which is which does not matter.
3. Download a model that hears you and a voice. Those with ★ are the quickest.
4. In the game or call, choose the virtual microphone.
5. Turn it on there, in the tray menu, with a shortcut, or with `smalltalkai-ctl live-talk on`.

Live talking listens to the microphone chosen under **Voice typing**. This must be your real one. If it
is **Same as my system** and the virtual microphone is the system's default, it would hear itself.

## What goes where

- The voice plays only on the devices you chose. If one is not connected or is unplugged while you
  talk, the voice goes on on the other one and you are told. It never moves to a third device.
- It listens only to the microphone you chose. If that is not connected, it waits.
- Your real voice is never sent anywhere. What you say is turned into words and spoken on your computer, unless
  you chose an online voice.

## How quick it is

It speaks as soon as you pause, and in parts of a few words while you go on. Measured with recorded
speech on an i5-12600KF, on the processor alone, with Parakeet Realtime and the voices Phonon and mesm-tts:

| | |
| --- | --- |
| You pause until the voice starts | 0.4 to 0.65 s |
| The voice is done after you talked for 12 to 16 seconds | 2 to 3.5 s after you |

If it falls behind, it speaks up to a fifth faster. Further than about 5 seconds behind, it leaves out the
oldest words and stays with what you are saying now.

It repeats what the model understood. A name or a rare word can come out as another one, and Parakeet
Realtime knows only English. Nemotron 3.5 Streaming knows many languages; it is best on a GPU.

## Your words on the screen

**Your own words** shows what was understood, apart from the [subtitles](subtitles.md) of others, with
their own place, size and colors. Both can run at the same time.

On Windows the subtitles of others leave out the voice of this app. On Linux they hear everything that your
speakers play. If you listen to your live voice there, let the subtitles listen to one app, such as the
call.

In a headset both are shown [inside SteamVR](vr.md).

## If something is wrong

- **Nobody hears it:** the game or call must use the virtual microphone, and one of the two audio
  devices must be that one.
- **Hearing yourself late is confusing:** set the second audio device to **None**.
- **It speaks without you:** the microphone hears your speakers. Use headphones.

## Code

| Part | Where |
| --- | --- |
| Hearing, shared with the subtitles | `src/subtitles/service.rs`, `live.rs` |
| Which words can be said already | `src/subtitles/pieces.rs` |
| Handing them to the reader | `src/subtitles/speaker.rs` |
| Speaking, hurrying and skipping | `reader/crates/smalltalkai-reader/src/live_talk.rs` |
| The two devices | `reader/crates/smalltalkai-reader/src/playback.rs`, `pinned.rs` on Linux |
| Settings page | `settings/src/pages/live.rs` |

Parakeet Realtime tells when a speaker finished. The app then speaks at once, and starts the model fresh: it would write
the last words a second time otherwise, or make up words from the silence.

On Linux the sound server moves a sound to another device when its own one leaves. `pinned.rs`
asks for it to be ended instead.
