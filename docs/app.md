# The app

![The app's controls and chat](../assets/app.png)

Open it from the Start menu, the tray menu, or with `comochi-desktop app`. Closing
the window leaves CoMochi running; it is only a place to change things.

## First-time setup

The first time the window opens it asks **What do you find hard?** and turns on
the tools that help. No AI and no account are needed.

1. Tick any of: see the screen, hear sounds, use a mouse or keyboard, read long
   text, remember steps, or none of these.
2. It lists in plain words what will be turned on. Clear the box for anything
   you do not want. Clicking by holding still is offered but never ticked for
   you, because it clicks by itself.
3. An AI helper is optional. *Not now* is chosen already.

Nothing changes until **Finish**. Leaving before that changes nothing, and it is
offered again next time. Anything that could not be turned on is listed. *Set up
again*, under Controls, repeats it; it only turns things on, never off.

| You find it hard to | It sets, as `mochictl access set` would |
|---|---|
| any of them | `on` |
| see the screen | `ring_focus`, `crosshair`, and `speak_focus` unless a screen reader is running |
| hear sounds | `alerts`, and it explains Live Captions |
| use a mouse or keyboard | `scan_ms 1800`, `dwell_ms 1500`, and it explains letters, grid and one switch |
| read long text | `filter yellow` at `strength 30` (a cream tint), `speed -2` |
| remember steps | nothing more; it explains *Where was I?* and *What changed?* |

Being finished is kept in `setup.json`, beside the other files.

## The three parts

- **Controls:** whether agents may use this PC at all, what they may touch, how
  they share the screen with you, the mochi, the access tools, and starting with
  Windows. *Agents can use this PC* is the main switch: off keeps
  every agent from seeing or using anything, and ends one that is working after
  the step it is on. Your own access tools go
  on working.
- **Connect:** one click adds CoMochi's MCP server to Claude Code, Codex or
  VS Code, using that app's own command. For any other app, copy the settings.
- **Chat:** type to the assistant instead of speaking. It is the same one, with the
  same conversation, as in [the access tools](access.md), and it is none until you
  choose one: Claude Code, Codex, a model on this PC, an online AI with your key, or
  a program of your own. Here answers are shown in full and not read aloud. "This window"
  means the last one you used.

CoMochi never lists this window for agents. An agent with a shell of its own could
still edit the settings files, as any program can. The app has no settings of its
own; it
changes the files described in [configuration.md](configuration.md).

For a clean screen, such as when recording, turn off *Mochi on the desktop* and
close the window. Agents work the same without either.

It needs Microsoft Edge WebView2, which comes with Windows 11.
`comochi-desktop app --picture <file> [--tab chat] [--dark] [--zoom 1.5]` saves how
it looks without showing it. A folder where setup was never finished shows setup.
For a step of it, add `--say <file>` with
`{"setup": {"step": 2, "needs": ["see", "move"]}}` (steps 1 to 3).

**Not tried yet:** Narrator or NVDA, high contrast themes, Codex, and starting with
Windows after a real sign-in. Of first-time setup: pressing
Finish in the app itself (its steps were looked at in the app, and what Finish
does has a test), *Read this to me* aloud, Windows' text size setting, and the
keyboard by hand.

## Help with what is open

*Help me with what's open* works on any page or app. The mochi reads the window
the way a screen reader does and offers what it found: read it aloud a part at a
time, answer its questions one at a time, search it, or press something by name.
No AI is used and no site is known beforehand, so it is as good as the labels the
page gives its controls.

- An answer counts only when the page shows it afterwards.
- Before the end there is one list of every answer, each with a way to change it.
- Passwords, PINs and card details are never asked for, typed or kept. The mochi
  points at the box and the person fills it in.
- It does not pass checks that a visitor is a person. It says so.
- Choices the page did not name are pointed at, not guessed.
- Presses that cannot be undone are asked about, as everywhere else.

One question at a time and the list of answers follow the GOV.UK Design System's
[question pages](https://design-system.service.gov.uk/patterns/question-pages/) and
[check answers](https://design-system.service.gov.uk/patterns/check-answers/).

## How the mochi sounds

*More*, then *Change how I sound*, offers every voice Windows has installed, and
slower or faster speech. The choice is heard at once and is used by guides too.
It is not offered while a screen reader runs, because that speaks instead.
