# CoMochi

Let an AI agent use the apps on your Windows PC, in a way that fits how you want
to share the machine, and without burning tokens on screenshots. It is built
especially to help people who find computers hard: the agent can show and tell,
not only click.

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
- **Talks to the person** (`notify`): progress, questions with buttons, "I need
  your help", "only you can do this", as ordinary Windows notifications.
  Stop on one, or Ctrl+Alt+Space at any time, stops the agent.
- **Full input**: clicks, typing, keys, Tab navigation, the wheel anywhere,
  drags, hovering, and finger gestures (tap, hold, swipe, pinch, rotate) without
  a touch screen, and pen strokes for signatures and drawing apps.
- Can **keep the PC awake** while the agent works, and puts power settings back
  afterwards.
- A tray icon to see and change what is going on.

Early version, Windows 11 only. Read [Limits](#limits) before relying on it.

## Get started

Needs a stable Rust toolchain (MSVC).

```
cargo build --release
```

The programs are in `target\release`; keep them together in one folder.

| Program | What it is |
|---|---|
| `mochictl.exe` | The command line, and the MCP server (`mochictl mcp`) |
| `mochid.exe` | The background daemon. Started automatically when needed |
| `comochi-desktop.exe` | The tray icon, and the viewer for the separate desktop |

Connect an agent by asking for the lines to run:

```
mochictl connect claude
mochictl connect codex
mochictl connect gemini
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

- The first time an agent uses an app, a dialog on your screen asks you. The
  answer never passes through the agent, and rules are checked before every step.
- Shells, script hosts, password managers, security prompts, the registry editor,
  CoMochi itself and the programs that launched the agent are off limits.
- Explorer, the Start menu, search and Task Manager can start any program, so
  they are view only unless you write `full` for them in `policy.json`.
- The separate desktop is the exception, because it is the agent's own. There,
  agents open and use apps without asking, File Explorer included. Your
  `policy.json` rules and the off-limits list still apply, and
  `"separate": {"approval": "ask", "launchers": false}` in `config.json` makes
  it as strict as your own desktop. It is still your account and your files.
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
  Microsoft Edge. WPF, WinUI and Electron apps are **not yet tested**.
- Drags stay inside one window. Gestures that drive the Windows shell
  (screen-edge swipes, three- and four-finger touchpad gestures, the Windows
  key) are deliberately not offered.
- Tab counts are estimates from the accessibility tree; `tab` checks where
  focus lands and steps on until it arrives.
- A very large page is read up to 4000 elements and marked `(tree truncated)`.
- Stopping with Esc, pausing when you touch the machine in hands-off mode, and
  the tray menu have **not been tried by hand** yet. Speech and chimes have not
  been listened to, and nothing has yet been tried with Narrator or NVDA running.
- Background mode is the most restricted: many apps ignore input sent to
  background windows, and CoMochi refuses rather than guess.
- The separate desktop uses a Windows child session. Windows may ask you to sign
  in, some of your startup programs start again there, and the first setup needs
  administrator approval. See [its page](docs/separate-desktop.md) for what has
  and has not been tried.
- Long lists often expose only their visible rows until scrolled.
- Capture uses `PrintWindow`; some GPU-drawn windows come back blank. Minimized
  windows have no pixels, though they can still be read.
- No agent cursor overlay and no OCR.
- All agents share one daemon and one mode.
- macOS and Linux are not implemented. The engine has no Windows code, so another
  backend is possible.

## Develop

```
cargo test
```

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
