# Access tools

Tools for the person at the computer: hearing a window, pressing things without
a mouse, saying what to do, easier colours. Except
for the [assistant](#talking-to-an-assistant) and Windows voice typing, they need
no model and no network. They are off until you turn them on.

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
| `M` | Writes what you say, in any app |
| `E` | Asks an AI assistant, which answers aloud |
| `L` | Reads the selected text |
| `F` `N` `I` | Speak, play a note for, or ring the control in use, all the time |
| `C` `D` | Crosshair through the pointer; click by holding still |
| `T` `-` `=` `B` | Next colour filter, weaker, stronger; deeper blacks |
| `Q` `V` `,` `.` | Be quiet; say that again; slower; faster |
| `U` | What changed: what was just done, and how to put it back |
| `Y` | Where was I: what you were doing before a break |
| `J` | [Live Captions](#if-you-cannot-hear-the-pc): captions for any sound |
| `Z` | [Attention cards](#if-you-cannot-hear-the-pc) for programs that flash, on or off |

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

## If you cannot hear the PC

**Captions.** `J` opens Live Captions, which captions any sound the PC plays. It
is Windows 11's own feature (version 22H2 or newer), one key away, not
CoMochi's: the recognising is done by Windows, on the PC. The first time,
Windows asks to set it up and may download language files; that is your choice to
make. If it is open already, it is left open. Windows' own shortcut for it,
Win+Ctrl+L, also closes it. If the PC does not have it, a notice says so.

**Attention cards.** `Z` turns these on or off; they are off until you do, and
need the access tools on. When another program flashes on the taskbar, a card in
the top right corner says "Teams wants your attention", with that window's title.
It stays until you go to that window or dismiss it, never takes the keyboard from
what you are doing, and does not flash.

- To answer, go to the window, for instance with Alt+Tab.
- To dismiss, press its **Dismiss** button, or the leader and then `Q`, which
  dismisses every card.
- There is one card for each program, and at most three; the card says if more
  are waiting, and how often a program has asked.
- While unanswered, a card is brought back above other windows, and told to your
  screen reader again, every 60 seconds:
  `mochictl access set alert_every_s 120` changes that (15 to 600).

A program that only plays a sound, or shows a Windows notification without
flashing, gets no card. No message is read or kept: only which program asked and
its window's title, which some programs fill with a name or the subject. The
title is kept in memory only, and can be seen by anyone who can see your screen.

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
"type see you at five into Message", "where am I".

Wishes act on the window you were in, and no other. They run through the same
engine as an agent's calls, with the same apps off limits, but as yours: an
agent's mode, or your having stopped it, does not hold you back. Pressing something that sends, deletes or pays asks
first.

## Dictation

`M` writes what you say where the cursor is. There are two ways:

- **`windows`** (the default) opens Windows' own voice typing, the same as Win+H.
  It is far more accurate. It may send your voice to Microsoft; Windows' own
  privacy settings for speech decide.
- **`offline`** uses the older recogniser, and no sound leaves the computer.
  In a small test with two computer voices it got 1 word in 20 wrong with one
  and 1 in 5 with the other, so expect to correct it.

```
mochictl access set dictation offline
```

Offline, say "full stop", "comma", "question mark", "new line" or "scratch that"
on their own, after a short pause ("scratch that" is Ctrl+Z). It ends when you say "stop dictation", press
the shortcut, go to another window, or say nothing for 20 seconds. CoMochi keeps
neither the sound nor the text. Password fields are refused.

## Talking to an assistant

`E` listens to a question (`Q` or the shortcut closes the microphone), passes it to an AI, and reads the answer aloud. It can
look at your windows and use them: "what is this window for", "fill in my name and
tell me what is missing", then "yes, go on". Typing or saying "ask" first does the
same from `A` and `K`. It ticks quietly while it works, and `Q` stops it at once,
with anything it was doing. A quarter of an hour without a question starts a new
conversation.

None is used until you choose one:

```
mochictl access set assistant claude    # Claude Code, with your own account
mochictl access set assistant codex     # Codex, with your own ChatGPT account
mochictl access set assistant local     # a model server on this PC
mochictl access set assistant none
```

- **`claude`** needs Claude Code installed and signed in, and counts towards your
  usage there. Your words, the window's title and whatever it reads on screen go
  to Anthropic. It gets CoMochi's tools only: no files, no command line, and none
  of your own Claude Code settings. Claude Code keeps a record of the conversation
  on this PC, as it does of any other, in `.claude\projects` in your user folder.
- **`codex`** needs Codex installed and signed in. The same goes to OpenAI. It is
  started without your own Codex settings, commands or a writable disk.
- **`online`** is any service that answers the way OpenAI's does: OpenAI, Google
  Gemini, Anthropic, OpenRouter, Mistral, Groq, or another address. Set it up in the
  app, under *Chat*, with a key from that company, which charges you for what you
  use. It is tried before it is kept. The address and model are in `ai.json`; the
  key is not, it is in Windows' Credential Manager, for that address only.
- **`other`** is any program of yours that reads a question from its input and prints
  an answer. Set its command in the same place. CoMochi cannot limit what such a
  program does by itself. To let it use your windows, add CoMochi to it as an MCP
  server.
- **`local`** finds Ollama, LM Studio or llama.cpp as `mochictl run` does, and
  nothing leaves the computer. It does not remember the question before.

`claude` and `codex` get all of CoMochi's tools, and `local` and `online` the two plain
ones, `screen` and `do`. With any of them, CoMochi itself asks you before anything is pressed that sends,
deletes or pays, and before Enter when it may press such a button. Your
limits on apps and the agents' mode hold too. The question itself is recognised offline,
so it may be misheard. It is read back to you as it is sent; `Q` cancels.

## What changed, and where was I?

`U` tells you what was done since your last question: what was pressed or filled
in, what changed on screen after it, and how to put it back where that is known.
If nothing was seen to change it says so and asks you to check, rather than
saying it worked. `Y` is for coming back after a break: what you last asked, the
last thing done, and whether something was left unfinished. Both are also buttons
under the chat in [the app](app.md).

They are kept in memory only, are gone when CoMochi stops, and never hold what a
password field contains. What an agent does on its separate desktop is not in them.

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
| `voice` | Part of a voice's name, such as `susan`, or `default`; a wrong name lists them |
| `speed` | The voice, -10 to 10 |
| `dictation` | `windows` or `offline` |
| `assistant` | `claude`, `codex`, `local`, `online`, `other` or `none` |
| `alerts` | Cards for programs that flash, `on` or `off` |
| `alert_every_s` | Seconds before a card is brought up again, 15 to 600 |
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
hold is never said. Two things can leave the computer, and only if you use them:
Windows voice typing, and an assistant that is not local.

## What has been tried

Tested by program: sounds land in the right ear at the right pitch, one switch
reaches every control, keys are given back, offline recognition of recorded
sentences spoken by a computer voice, reading and letters on the test app and
Calculator, every installed voice can be chosen, dictation commands by five
computer voices (53 of 55 right, and none of 30 ordinary phrases taken for one), a typed two-question conversation
with Claude about the test app (5 and 7 seconds an answer). The rules for
attention cards have unit tests, and Live Captions was started and closed on
one Windows 11 PC by its program.

An attention card was shown for a small
test window that flashed: it appeared, and the focus did not move. NVDA 2026.3
read out a guide's step and spoken hints on the test window.

**Not tried yet**: attention cards at high contrast or large text, or with real
programs such as Teams; the `J` key itself; and a person using it with a microphone, headphones, a real
switch, dictation or a spoken conversation from start to end, the local assistant, Codex, a real online AI, Narrator or NVDA; the colour filters and crosshair by eye; and anyone who
is blind, has low vision or limited movement. Their opinion matters more than
any of the above.
