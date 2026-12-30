# Access tools

Tools for the person at the computer: hearing a window, pressing things without
a mouse, saying what to do, easier colours. They need no agent, no model and no
network, and they are off until you turn them on.

```
mochictl access on
```

or *Access tools, On* in the tray menu. Then press **Ctrl+Alt+Enter** and one of
these keys. Wait a moment and the list comes up on screen; press `?` to hear it.

| Key | Does |
|---|---|
| `S` | Plays the window's layout as notes, then says what is in it |
| `W` | Where am I: the window, the control in use, and where it is |
| `R` | Reads the window aloud |
| `P` | Says what is under the pointer |
| `O` | Reads text in pictures, with Windows' own OCR |
| `H` | Puts letters on every control; type them to press it |
| `G` | Moves the pointer with a grid |
| `X` | Steps through controls for one switch |
| `K` | Listens to one sentence and does it |
| `A` | The same, typed |
| `F` `N` `I` | Speak, play a note for, or ring the control in use, all the time |
| `C` `D` | Crosshair through the pointer; click by holding still |
| `T` `-` `=` `B` | Next colour filter, weaker, stronger; deeper blacks |
| `Q` `V` `,` `.` | Be quiet; say that again; slower; faster |

Esc leaves at any time, and any key stops the voice. The keyboard goes back to
the app by itself after 12 seconds, or 90 in the grid or letters.

## Hearing a window

Every control becomes a short note:

- **Left and right** on screen are left and right in the ears. Headphones help,
  but the window is also played from left to right, so one speaker is enough.
- **High** on screen is a high note.
- **The kind** is the sound: a button is a bell, a field a held reed, a link
  slides up, a checkbox is two taps, tabs and menus waver, text is a soft pluck.

A whole window takes about two seconds. `mochictl access save out.wav "Settings"`
keeps it as a file.

## Without a mouse

**Letters** press the control, or put the cursor in it if it is a field.

**Grid:** `Q W E / A S D / Z X C` (or a number pad) picks one of nine parts,
again and again. Enter clicks, `R` right-clicks, `F` double-clicks, arrows nudge,
Backspace goes back.

**One switch:** groups light up in turn. Any key picks the lit group, then a
smaller one in it, then the control. A wrong group is left by waiting. Afterwards
it starts again, until nobody presses for a while. A switch that sends a key can
start it alone:

```
mochictl access set switch f9
mochictl access set scan_ms 1800
```

On-screen keyboards, eye trackers and switch boxes count as the person
everywhere in CoMochi, including Esc to stop an agent.

## Saying what to do

`K` listens for one sentence, at most 8 seconds, with the recogniser built into
Windows. It works offline and no sound leaves the computer. The microphone is
open only then.

It expects the names of the controls on screen, so it is quick and mostly
right: "save", "click Save", "press square root", "scroll down", "open notepad",
"type see you at five into Message", "where am I". For long dictation use
Windows' own voice typing (Win+H).

Wishes act on the window you were in, and no other. They run through the same
engine as an agent's calls, with the same apps off limits, but as yours: an
agent's mode, or your having stopped it, does not hold you back. Pressing something that sends, deletes or pays asks
first.

## Colours

Amber, less blue, sepia, dim, night red, greyscale, inverted, three filters for
colour blindness (red-green with green or red weak, and blue-yellow), and five
reading tints. Each has a strength from 10 to 100. An agent's own colours go on
top and coming off leaves yours alone. Only one program can colour the whole
screen, so turn off others, such as Backdrop or Windows' own colour filters.

## Settings

`mochictl access` shows them all. `mochictl access set NAME VALUE` changes one:

| Name | Value |
|---|---|
| `leader` | The first shortcut, such as `ctrl+alt+enter` |
| `switch` | A key that starts scanning, or `none` |
| any tool, such as `hints` | Another key for it |
| `filter`, `strength`, `deep_blacks` | `amber`, `less_blue` ...; 10 to 100; `on` |
| `dwell_ms`, `scan_ms` | How long to rest, in milliseconds |
| `speed` | The voice, -10 to 10 |
| `speak_focus`, `sound_focus`, `ring_focus`, `crosshair`, `dwell` | `on` or `off` |

They are in `access.json`, apart from the agents' `config.json`. No MCP tool
reaches them. An agent that can run any command on your account could, like
anything else of yours.

`mochictl access read "Paint"` runs one tool, on a window you name if you like,
even while the keys are off.

## With a screen reader

These tools add to Narrator, NVDA or JAWS; they do not replace one. While a
screen reader runs, `F` stays silent so things are not said twice.

## Privacy

What is read out goes to you, not into an agent's reply. What password fields
hold is never said.

## What has been tried

Tested by program: sounds land in the right ear at the right pitch, one switch
reaches every control, keys are given back, offline recognition of recorded
sentences spoken by a computer voice, reading and letters on the test app and
Calculator.

**Not tried yet**: a person using it with a microphone, headphones, a real
switch, Narrator or NVDA; the colour filters and crosshair by eye; and anyone who
is blind, has low vision or limited movement. Their opinion matters more than
any of the above.
