---
name: SmallTalkAI
description: A calm Windows 95 for dictation, reading and subtitles.
---

# Design

The look of Windows 95, refined: grey raised controls, sunken fields, etched groups and small pixel icons. It should feel familiar and be quick to read, never like a costume.

The colours live in `src/common/colors.rs` and the controls in `settings/src/kit.rs`; use them instead of drawing new ones. The tooltip is `src/capture/overlay_panel.rs`, and the Android keyboard uses `Theme.kt` with the same colours, which a test compares.

## Rules

- One blue, for the title bar, selection and sliders. No orange. Greys are soft and slightly warm.
- Raised means it can be pressed; sunken means it holds a value.
- Nothing fades, blurs or slides. A change is there at once. Build elements with `crate::still`.
- There is one tooltip for everything. A new feature shows its text there and never opens a second one; what the user does now comes before what goes on in the background.
- The tooltip is white in the light theme and dark in the dark theme. It shows the status, or the sound bars `▁▂▃▅▃▂▁` when there is no status. While a voice speaks it shows the bars, the status and the part that is heard, also for the typing window when that is not in front.
- Nothing fails in silence. When something the user asked for does not happen, the tooltip says what and roughly why, in one short line and without codes or paths; those go to the log. What the user canceled is not a failure and gets no message. A reason stays long enough to read: `reading_time` decides, not the caller.
- The app's own service draws the tooltip. Only when that cannot be reached may a shell use the system's tooltip or notification to say so. The phone uses its keyboard's text line, or a toast outside the keyboard.
- A small green dot on the app's icon means that a model is in memory, and no dot means that none is: on the tooltip, the tray icon and the phone's talk key. Use green for nothing else there.
- Each area has a title in its frame and its own "Reset", grey while nothing in it was changed.
- One main window. Dialogs are only for a choice that must be finished; on a computer each is a real window that can be moved, on a phone it covers the page. A maximized window makes everything larger.
- The app's icon is small and only in the title bar.
- Light and dark, English and Arabic (right to left), and a phone layout with pages at the bottom and taller controls. Check all of them.
