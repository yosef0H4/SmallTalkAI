# VR

A keyboard with voice typing, and the live subtitles, inside SteamVR. Turn it on in Settings,
General, VR. It then starts and ends together with SteamVR, and costs nothing otherwise.

## Using it

**The panel on your wrist.** Hold your left hand flat in the air, back up, slanting across your view, and
look at it. The panel floats above it, turned to you. Point at it with the other hand. It goes away with
the hand. A hand that points ahead, rests or hangs down does not bring it up.

To choose another position, press `···` and **Lock**. Now it stays on your hand however you hold it. Hold
your hand how you want it and press **Unlock**: from now on it appears when your hand looks like that. This also
works from SteamVR's menu. The Rotation slider shows how far your hand is turned over, live while it is locked, and
can be moved afterwards. "Appears easily" is how exact the position must be.

To move it, point at it with the other hand, hold the grip button, and let go where you want it. It
turns with that hand too, and always comes back there.

SteamVR's own menu has the very same panel, for when you do not wear it.

It shows only what is of use now:

| Row | When |
| --- | --- |
| Talk, Repeat (Cancel while you talk), Subtitles, Keyboard, `···` | always |
| What was written, Delete (hold it to go on), Enter, undo, paste, copy, select all | while you talk, and when there is text to correct |
| Size and transparency of the subtitles | while the subtitles are on |
| Left wrist, right wrist, float or off, Reset for all sizes and places, Lock and its sliders | after `···`, together with the row for correcting |

**It types into the program in front**, also into any game, like a real keyboard: open a text box
there and talk. While nothing is written, the panel shows that program's name. In VRChat there is one
more button, with a speech bubble. It turns to the chat over your head, takes along what you just
said, and waits for Send.

**Float** lets go of the wrist: the panel stays in the air where it is. The grip button moves it, the
trigger presses its buttons, and it comes along when you go elsewhere.

Off takes it from your wrist. To bring it back, open SmallTalkAI in SteamVR's menu, press `···` and
choose a wrist, or do so in Settings.

**The keyboard** is for longer texts and for using the computer. Its button opens it where it was
last. Or point at that button on your wrist and hold the grip button: you pull the keyboard out of it and
let go of it where you want it.

**The game goes on.** You can walk and turn while the keyboard is open. The trigger and the grip
button do what they do in the game as well, as SteamVR gives them to both. Where that is in the way,
turn on the experimental overlay input overrides in SteamVR's own settings: the trigger then
belongs to the keyboard while you point at a key.

**Typing.** Point and pull the trigger, touch the keys with the tip of the controller, or swipe
over the letters of a word with either. Hold a key for its other letters.

**A desktop keyboard.** Esc, Tab, Ctrl, Win, Alt, Shift, Delete, Home, End and the arrows are always
there where a real keyboard has them. Shift, Ctrl and Alt stay for one key, or until pressed again
when pressed twice. Win twice opens the Start menu. The letters show what Ctrl does with them: all,
undo, cut, copy, paste and redo, in English and Arabic.

**Suggestions** are always in view above the numbers, five at a time, and change with each letter.

**The bar with the special keys** is above them. Talk, Repeat, the language and Emoji come first and
stay. Then come the volume, F1 to F12 and so on: `›` shows the next ones, and nothing moves under a press.

- Repeat types what was said last once more, also when that was at the desk. While you talk it is
  Cancel, in the same place.
- Emoji take the whole keyboard, in groups, with the most used first. Search brings the letters back:
  type or swipe what the emoji is called, in English or Arabic, or press Talk and say "I want the
  pizza emoji", and the found ones are right
  above, with words to go on with. Slips are forgiven. Only the emoji is written, and the search
  stays for the next one until `×`, Esc, or Enter without a word.
- The language key is there only for those who type in two. By itself that follows the keyboards
  and the language of Windows; `vr.typing_language` sets it.
- Settings, General, VR changes what is in the bar (`vr.keyboard_bar`), with the same editor as
  the Android keyboard, for example to add a Paste key. Most people never need to.

**Where it types.** The button at the top left says it: the program in front, also a game. In
VRChat, press it to write in the chat instead. In the chat, Ctrl pastes, undoes and deletes whole
words; keys for the computer itself, such as Win, Alt with Tab, and the volume, still reach the computer.
VRChat needs OSC turned on in its menu.

**Place and look.** Point at the keyboard or touch it, and hold the grip button: it moves and turns
with your hand, in every direction, until you let go. The bar under the space key does the same with
the trigger. Push that hand's thumbstick meanwhile for nearer or farther. The lowest row changes size, width,
bend and transparency: the game shows through the keys, but never through their letters. It opens again
as you left it. Reset, after `···` on the small panel, brings everything back to how it was at first.
Its sides come towards you, so all keys are about as far away and turned to you. The bend goes from
flat to a quarter of a circle.
Only the keys are there: between them the game shows, and lasers go through beside them. Settings
has a background for those who want one.

**Subtitles** follow the head a little late, so they rest while you look around. They grow upwards
from their last line. Their colors come from the Subtitles page.

| | Windows | Linux |
| --- | --- | --- |
| Keyboard, voice typing, subtitles | yes | built, not yet tried with a headset |
| Types into VRChat's chat | yes | yes |
| Types into other programs | yes | no |
| A soft click with each key | yes | no |

Settings are under `vr` in the [settings file](configuration.md). The running program reads changes
at once.

## How it stays light

- One small program without a game engine. SteamVR draws the panels; the program only sends the
  rows of the picture that changed. Moving the head costs it nothing.
- It looks ten times a second while nothing is shown, and with every picture only while a hand or
  a laser is on a panel.
- The lasers are its own, so SteamVR does not take the controllers away from the game. Its own
  laser is only used while its menu is open, or for controllers whose buttons it does not tell.
- The word lists are loaded with the keyboard and leave two minutes after it is closed.

`scripts/vr-test.py` measures an i5-12600KF: 0 % of one core and 73 MB while nothing is shown, up
to 2.5 % of one core and 147 MB while a laser moves over the keys, and 15 to 25 ms from letting go
of the trigger to the letter.

## Code

| Part | Where |
| --- | --- |
| Starting it, and finding SteamVR | `src/vr.rs`, `vr/src/setup.rs` |
| The loop that joins everything | `vr/src/app.rs` |
| SteamVR's functions | `vr/src/openvr.rs` |
| Panels, lasers and hands on them | `vr/src/panel.rs`, `touch.rs`, `pose.rs` |
| The trigger, the grip button and the lasers | `vr/src/controls.rs`, `lasers.rs` |
| The small panel on the wrist and in SteamVR's menu | `vr/src/buttons.rs`, `wrist.rs` |
| What the keys do, without any VR | `vr/src/board.rs` |
| The emoji, and finding them | `vr/src/emoji.rs` |
| Suggestions and swiping | `vr/src/words.rs`, `glide.rs` |
| How it looks | `vr/src/draw.rs`, `text.rs`, `icons.rs` |
| The pictures on the keys, shared with Android and Settings | `android/tools/icons.py` |
| Where the text goes | `vr/src/writer.rs` |
| Dictation and captions from the service | `vr/src/speech.rs`, `src/subtitles/board.rs` |
| Settings tab | `settings/src/vr.rs` |

## Testing without a headset

```sh
cargo test --release -p smalltalkai-vr
cargo build --release -p smalltalkai-vr -p smalltalkai-fake-hands
uv run scripts/vr-test.py --shots FOLDER
uv run scripts/vr-test.py --menu
```

The last one starts a SteamVR of its own with two pretend controllers, uses everything like a
person and saves what the headset would show. It needs SteamVR to be closed, and changes neither
its settings nor yours. Set `VR_PICTURES` to a folder for the first one to save the keyboard in
every theme. How comfortable it is can only be judged in a headset.
