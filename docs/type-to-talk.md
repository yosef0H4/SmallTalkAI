# Type to talk

For people who can't speak, or don't want to: type in a small window, press Enter, and a voice says
it. The keyboard then goes back to the app you were in, and the window closes when the voice ends.

Open it from the tray, from **Settings → Text to voice → Type to talk**, or with a shortcut you
choose on that same page. On a phone it is a small window of its own: see [On a phone](#on-a-phone).

| Key | What it does |
| --- | --- |
| Enter | Speaks, or takes the word you chose with the arrows. Shift+Enter starts a new line |
| Esc | Hides the words. Then stops the voice. Pressed again, closes the window |
| Up, Down | Choose a word from the list at the caret |
| Tab | Takes it |
| Ctrl+Space | Shows or hides the list, also when it does not come by itself |
| Ctrl+1 to Ctrl+9 | Says a quick sentence |
| Up, Down in an empty window | Brings back what you said before |

The window shows whether the voice is being made or heard, with sound bars and the part that is
being said marked in the text. While you are in another app, the tooltip shows the same.

**Stop** is always in the same place, next to **Speak**, and red while there is something to stop. New
words take the place of the ones being said: press **Yes.** during "One moment, I'm typing." and you
hear "Yes." at once. If you press things by accident, or like to queue up sentences, tick **Finish the
current sentence before saying the next one** under **Speech options**.

The voice stays ready while the window is open, however long you take. After you close
it, the voice leaves memory after the time set in **Unload models from memory after**.

## On a phone

For talking to somebody in front of you. The phone says what you type out loud, through its own
speaker. There is a sentence for asking them to wait while you type.

Pick one or more ways to open it, in **Settings → Text to voice → Type to talk → Open it quickly**:

- **The quick panel you pull down from the top.** This also works while the phone is locked: it opens
  over the lock screen and does not unlock the phone.
- **A widget** on the home screen with your sentences on it. One tap says one, without opening
  anything.
- **An icon of its own** among your apps. You can then choose it for a button or gesture of your
  phone that opens an app, such as pressing the side button twice.
- **Hold the SmallTalkAI icon** and choose it there.

The sentences on a phone are other ones than on a computer, as people see you typing. What you say also
shows in large letters, for a loud place or for somebody who can't hear well. There is no spell check
or word list: the keyboard on your phone has its own.

Hold a sentence to change or delete it. A slow press does no harm: the menu that opens has **Speak** as
its first button, and **Undo** brings a deleted sentence back. If holding is difficult, press **Edit
sentences** below the last one. Over the lock screen nothing can be changed, so a long press just speaks.

## Spell check

Under **Spell check** you choose what happens to them:

- **Underline mistakes in red** (the usual choice): nothing changes by itself. Click the word, and
  the list offers the right one.
- **Autocorrect**: Space or Enter fixes the word. Backspace right after it brings back what you
  typed, and that word is then left alone.
- **Do nothing**.

Sounds and chat words such as "hmm", "nooo", "haha" and "lol" are left as they are. This uses the
word lists on your computer; nothing is sent anywhere.

## Use it as your microphone

Other people hear the voice when your game or call uses it as its microphone.

### Windows

1. Download [VB-CABLE](https://vb-audio.com/Cable/). It is free; its makers accept donations. Unzip
   it, run the setup as administrator, and restart the computer.
2. In **Settings → Text to voice → Type to talk**, choose **CABLE Input** as one of the
   two audio devices.
3. In Discord, for example, choose **CABLE Output** as the microphone. Or make it the default
   microphone in the sound settings of Windows, for every app.

If all your sound is gone after installing it, Windows may have chosen the cable as your speakers.
Choose your real speakers again in the sound settings of Windows.

### Linux

1. In **Settings → Text to voice → Type to talk**, choose **SmallTalkAI microphone
   (virtual)** as one of the two audio devices. There is nothing to install. It needs PipeWire (with `pipewire-pulse`) or PulseAudio.
2. In Discord, for example, choose **SmallTalkAI microphone** as the microphone.

The microphone is there while it is chosen and the app runs.

### The two audio devices

The voice plays on **Audio device 1** and **Audio device 2** at the same time, for example a virtual
microphone for others and headphones for you. Which is which does not matter, and either can be **None**.

The voice never moves to a device you did not choose. If one of the two is not connected, it plays only on
the other one and the window says so. If neither is, nothing is heard. **Same as my system** follows the
device your system uses, so choose your headphones by name if nobody else should ever hear them.

### If something is wrong

- **You want your own voice back:** choose your real microphone in the game or call.
- **You don't hear it yourself:** choose your headphones as the other audio device.
- **People miss the first word:** raise **Delay before speaking**. Some calls need a moment to notice
  that somebody talks.
- **The window is not over your game:** a game in exclusive fullscreen covers every other window.
  Set the game to borderless.

## Quick sentences

**Settings → Text to voice → Type to talk → Quick sentences** has the sentences for one press, such as "One moment,
I'm typing." Add, change, delete and reorder them as you like. **Save this sentence** in the window
adds what you typed.

Give a sentence its own keys with **Shortcut…** and it is said from any app, without the window: in
a call, one press can say that you are typing. The keys in the table above are different. They only
work in the window. On Linux the desktop may ask you to allow a new shortcut, and has the last word
on its keys.

The first press makes the sound and keeps it, so later the sentence plays without the voice even
being loaded. **Generate all audio now** makes the missing ones. Sounds are kept only for the sentences
in the list and the voice you use now: another voice or model deletes them.

## Speech options

Letting a sentence finish before the next one, speed, skipping links, code and symbols, saying "dollars" for "$" and words to skip are set here
apart from reading aloud, under **Text to voice → Type to talk → Speech options**.

## Its own voice

It uses the voice that reads aloud until you choose another one in **Settings → Models → Text to
voice → Type to talk**.
