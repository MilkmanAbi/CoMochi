<p align="center"><img src="assets/comochi-256.png" width="160" alt="CoMochi, a mochi eating dango"></p>
<p align="center"><sub>open the dropdown to see the original logo (yeah, hand drawn OwO)</sub></p>

<details>
<summary>Original logo</summary>
<p align="center"><img src="assets/comochi-original.jpeg" width="360" alt="The original CoMochi logo, drawn in pen on yellow paper"></p>
</details>

# CoMochi

Let an AI agent use the apps on your Windows PC, in a way that fits how you want
to share the machine, and without burning tokens on screenshots. It is built
especially to help people who find computers hard: the agent can show and tell,
not only click.

**[Watch the demo video on YouTube](https://youtu.be/lFV5gOXVwLY)** (3:41): assistance mode, agentic mode and a tour of the features.

[![CoMochi demo video](https://img.youtube.com/vi/lFV5gOXVwLY/hqdefault.jpg)](https://youtu.be/lFV5gOXVwLY)

- Works with any agent: as an **MCP server**, or as a **command line** for agents
  that can only run commands. Both are the same calls with the same replies.
- **Four ways of sharing the PC**: take over the screen, hands-off, background,
  or a separate desktop of the agent's own.
- Windows are read as **short text**, re-reads send only **what changed**, and
  actions run in batches. Pictures only when asked for.
- **Helps a person** (`assist`): arrows, highlights and spotlights with large
  captions, screen zoom, colour filters, speech, and "wait until they click it"
  for guided steps.
- **Walks the person through it** (`guide`): each step beside its control in
  large text, waiting for them to do it, with Show me again, Do it for me and
  I'm lost, and a gentle word when they click the wrong thing.
- **Acts by name** (`click "Save"`, `button:Save`) without reading the window
  first, and reads text from pictures and remote screens with Windows' own OCR.
- **Makes it easier to see and understand**: one control shown larger beside
  itself, everything else dimmed, plain words laid over a confusing message,
  and a "what's this?" key (Ctrl+Alt+H) that asks the agent.
- **Asks "What do you find hard?"** the first time, and turns on the tools that
  help. No AI and no account needed ([setup](docs/app.md#first-time-setup)).
- **Shows what it did**: *What changed?* lists what was pressed, what changed on
  screen and how to put it back, and says so when it saw no change. *Where was I?*
  helps after a break.
- **For people who cannot hear the PC**: one key opens Windows' Live Captions, and
  a still card shows when a program flashes for attention, until it is answered.
- **Talks to the person** (`notify`): progress, questions with buttons, "I need
  your help", "only you can do this", as ordinary Windows notifications.
  Stop on one, or Ctrl+Alt+Space at any time, stops the agent.
- **Full input**: clicks, typing, keys, Tab navigation, the wheel anywhere,
  drags, hovering, and finger gestures (tap, hold, swipe, pinch, rotate) without
  a touch screen, and pen strokes for signatures and drawing apps.
- **Works without any agent** too ([access tools](docs/access.md)): hear a
  window's layout as notes, press things by letters, a grid, one switch or your
  voice, read the selection, dictate into any app, and colour filters for the
  whole screen. Offline by default apart from dictation, and off until you turn
  it on.
- **Talk to an AI by voice**, which sees and uses your windows and answers aloud:
  Claude Code, Codex, a model on this PC, any online AI you have a key for, or your
  own program, once you choose one.
- **Small local models can drive it**: two tools in plain words instead of nine,
  or `mochictl run "open notepad and type hello"` with a model on your own PC.
- Can **keep the PC awake** while the agent works, and puts power settings back
  afterwards.
- A tray icon to see and change what is going on.
- **[A small app](docs/app.md)** to choose what is on, connect an AI in one click,
  and chat.
- **[A mochi on your desktop](docs/mochi.md)**, if you want one: it shows whether an
  agent is working, listening or waiting for you, and a click brings up the voice
  and reading tools.

Early version, Windows 11 only. Read [Limits](#limits) before relying on it.

## Get started

**Install:** download `CoMochi-Setup-<version>-x64.exe`, or `-arm64.exe` for
ARM PCs such as Snapdragon laptops, from
[Releases](https://github.com/MilkmanAbi/CoMochi/releases). It installs for
your account only, with no administrator rights. It can add CoMochi to your
PATH so agents can run `mochictl` from any terminal, and can start the tray icon
when you sign in. Uninstalling leaves your settings in `%LOCALAPPDATA%\CoMochi`.

**Update:** run `mochictl update`, or choose *Update to CoMochi ...* in the tray
menu. The tray checks GitHub once a day and tells you when a new version is out
(`"updates": false` in `config.json` turns that off). The update downloads the
installer for your PC from the latest release, checks it against the SHA-256
GitHub lists, and installs it over the old one without questions, then starts
the tray icon again. `mochictl update --check` only says whether one is out.
CoMochi 0.3.0 has no updater: install 0.3.1 or later from Releases once.

**Or build it yourself.** Building needs a stable Rust toolchain (MSVC).

```
cargo build --release
```

The programs are in `target\release`; keep them together in one folder.

| Program | What it is |
|---|---|
| `mochictl.exe` | The command line, and the MCP server (`mochictl mcp`) |
| `mochid.exe` | The background daemon. Started automatically when needed |
| `comochi-desktop.exe` | The app window, the tray icon, and the viewer for the separate desktop |
| `comochi-practice.exe` | A pretend email to practise in; nothing in it is sent |

Connect an agent by asking for the lines to run:

```
mochictl connect claude
mochictl connect codex
mochictl connect gemini
mochictl connect copilot  # GitHub Copilot CLI and VS Code
mochictl connect local    # a model on this PC (Ollama, LM Studio, llama.cpp)
mochictl connect          # JSON for other MCP clients, and the command-line way
```

There are two ways in, and `connect` prints both:

- **Command line (recommended).** The agent runs `mochictl` itself. This
  costs less: no tool definitions in every request, several commands per
  turn, step lists in files, and screenshots as files read only when needed.
  `mochictl skill` prints a skill file that teaches the agent when and how to
  use CoMochi. `connect` shows where to save it for Claude Code and Codex
  ([skills/comochi/SKILL.md](skills/comochi/SKILL.md)).
- **MCP.** This works in any MCP client, including agents without a shell,
  and avoids trouble with shell quoting. Use it when the command line gives
  trouble.

Any other agent only needs to be told: *run `mochictl skill`, then use
`mochictl`*.

## What the agent sees

```
> mochictl apps
w1 comochi-testapp "comochi-testapp demo"

> mochictl state 1
w1 comochi-testapp "comochi-testapp demo" v=rzy
1 text "Name"
2 edit "Name" =""
3 button "Apply"
4 text "ready"
5 check "Enable thing" unchk

> mochictl act 1 "set 2 'hello'" "click 3"
ok 2/2 value,invoke
w1 comochi-testapp "comochi-testapp demo" v=rzy>rzz foc=3
~ 2 edit "Name" ="hello"
~ 3 button "Apply" foc
~ 4 text "applied: hello"
```

| Call | Does |
|---|---|
| `apps` | Lists windows, or starts a program |
| `state` | Reads a window; only changes, a search, or one element on request |
| `look` | Picture of one window, optionally with element numbers drawn on it |
| `act` | Runs steps in order, stops at the first failure, returns what changed |
| `assist` | Shows and tells the person things without touching apps |
| `guide` | Walks the person through steps they do themselves |
| `notify` | Windows notifications, questions and progress for the person |
| `mode` | Shows or sets how the PC is shared |
| `awake` | Keeps the PC awake |

Small models get two calls instead (`mochictl mcp --simple`): `screen`, a short
numbered list, and `do`, in plain words such as "type hello into Name then click
Apply". Their definitions are under 1.4 kB.

The nine tool definitions are about 5 kB. Full reference: [docs/api.md](docs/api.md);
helping people: [docs/assist.md](docs/assist.md).

## Modes

The agent picks one from what you ask for; you can also lock one.

| Mode | You say something like | What happens |
|---|---|---|
| `takeover` (default) | nothing in particular | The agent uses your screen, mouse and keyboard. You can step in. Esc stops it |
| `handsoff` | "I won't touch it" | Same, with a notice on screen. If you touch the machine it pauses. Esc stops it |
| `background` | "do it while I work" | It never takes your focus or pointer, and leaves the window you are in alone |
| `separate` | "do it on your own screen" | It gets its own desktop with its own mouse and keyboard. A window lets you watch |

Details: [docs/modes.md](docs/modes.md) and
[docs/separate-desktop.md](docs/separate-desktop.md).

## Safety

**This is a guard rail, not a sandbox.** An app the agent may drive can often
start other programs, through a file dialog, a built-in terminal or a script
runner. An agent that can run any command on your account does not need CoMochi
to misbehave.

- **Open by default.** Agents use any app without asking, including File
  Explorer, terminals and shells. That is what most people expect of an agent
  on their own PC. Rules are checked before every step.
- **Asks before what cannot be taken back.** A press on a control named Send,
  Delete, Pay, Submit and the like waits for your yes, in a dialog the agent
  cannot answer, whichever tool it uses. So does Enter when such a button is on
  screen. It goes by the control's English name, so an unnamed or oddly named
  button, or one in another language, is not caught. `"confirm": "allow"` turns
  it off.
- **Always off limits**, whatever the settings: security prompts (UAC,
  credential boxes, the lock screen), password managers, CoMochi itself, and
  the agent's own host program and the processes that launched it.
- **Tightening it** takes three settings in `config.json`:
  - `"approval": "ask"` shows a dialog on your screen the first time an agent
    uses an app. The answer never passes through the agent.
  - `"shells": false` puts terminals and script hosts off limits.
  - `"launchers": false` makes Explorer, Start, search and Task Manager view
    only.

  The separate desktop has its own `"separate"` settings. `policy.json` can
  deny or limit single apps.
- Real input is sent only when the target window is in front and under the
  pointer. Shortcuts that reach the Windows shell (Win key, Alt+Tab, Ctrl+Esc)
  are refused.
- Password fields are masked and cannot be typed into.
- Window titles of apps that are not blocked appear in `apps` before any
  approval. Titles can be sensitive.
- Text read from the screen is untrusted. It is escaped so it cannot pose as
  CoMochi output, but the agent can still read it.
- Your settings are in `%LOCALAPPDATA%\CoMochi`; no call can change them. See
  [docs/configuration.md](docs/configuration.md).
- Every action is logged there, without typed text or screen content.

## Limits

- Tried on classic Win32 controls (the included test app) and on web pages in
  Microsoft Edge. Calculator (WinUI) has been read but not driven. WPF and
  Electron apps are **not yet tested**.
- Drags stay inside one window. Gestures that drive the Windows shell
  (screen-edge swipes, three- and four-finger touchpad gestures, the Windows
  key) are deliberately not offered.
- Tab counts are estimates from the accessibility tree; `tab` checks where
  focus lands and steps on until it arrives.
- A very large page is read up to 4000 elements and marked `(tree truncated)`.
- Stopping with Esc, pausing when you touch the machine in hands-off mode, and
  the tray menu have **not been tried by hand** yet. Speech and chimes have not
  been listened to, and only guides and spoken hints have been tried with NVDA, nothing with Narrator.
- Background mode is the most restricted: many apps ignore input sent to
  background windows, and CoMochi refuses rather than guess.
- The separate desktop uses a Windows child session. Windows may ask you to sign
  in, some of your startup programs start again there, and the first setup needs
  administrator approval. See [its page](docs/separate-desktop.md) for what has
  and has not been tried.
- Long lists often expose only their visible rows until scrolled.
- Capture uses `PrintWindow`; some GPU-drawn windows come back blank. Minimized
  windows have no pixels, though they can still be read.
- `mochictl run` has been tested with a scripted stand-in, not yet with a real
  local model. The Copilot commands come from its documentation and have not been
  run. What the access tools still need is in [their page](docs/access.md).
- All agents share one daemon and one mode.
- macOS and Linux are not implemented. The engine has no Windows code, so another
  backend is possible.

## Develop

```
cargo test
```

Installers: `powershell -File installer\build.ps1` builds the x64 and arm64
programs and both Inno Setup installers into `dist\`. This needs the
`aarch64-pc-windows-msvc` Rust target, the Visual Studio ARM64 C++ tools and
Inno Setup 6. The icons in `assets\` come from `comochi.png`, made by
`python assets\make-assets.py`.

The end-to-end tests open a small test window and drive only that, in background
mode. See [docs/development.md](docs/development.md) and
[docs/architecture.md](docs/architecture.md).

## Licence

MIT. See [LICENSE](LICENSE).

## Credits

Keep-awake behaviour follows
[Caffeinate-Everything](https://github.com/MilkmanAbi/Caffeinate-Everything).
Notices for code adapted from others are in
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
