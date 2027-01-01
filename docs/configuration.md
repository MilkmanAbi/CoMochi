# Configuration

Everything is in `%LOCALAPPDATA%\CoMochi` (the tray menu opens it). Only you edit
these files; no agent call can change `config.json`. `COMOCHI_HOME` points
CoMochi at another folder, which also means a separate daemon.

## config.json

Optional. All keys are optional.

```json
{
  "approval": "allow",
  "shells": true,
  "launchers": true,
  "only": ["notepad", "mspaint"],
  "mode": "takeover",
  "lock_mode": false,
  "power_settings": "ask",
  "audit": true,
  "separate": { "approval": "allow", "launchers": true },
  "updates": true,
  "marks_seconds": 90
}
```

| Key | Values | Meaning |
|---|---|---|
| `agents` | `true` (default), `false` | The main switch. Off refuses every agent call except status, keep-awake and changing the mode (but not to the separate desktop), and ends one under way after its current step |
| `approval` | `allow` (default), `ask` | Ask before an agent first uses an app |
| `confirm` | `ask` (default), `allow` | Ask before an agent presses something that sends, deletes, pays or cannot be taken back, whichever tool it uses |
| `shells` | `true` (default), `false` | Terminals, shells and script hosts (cmd, PowerShell, Windows Terminal, WSL, regedit and the like) may be used |
| `launchers` | `true` (default), `false` | File Explorer, Start, search and Task Manager may be driven; otherwise view only |
| `only` | list of programs | Nothing else is visible or reachable |
| `mode` | a mode | The mode when the daemon starts |
| `lock_mode` | `true`, `false` | Agents may not change the mode |
| `power_settings` | `ask` (default), `allow` | Ask before changing power-plan settings |
| `audit` | `true`, `false` | Keep the action log |
| `notify` | `{"sound": true, "speak": false}` | Notification sound; also read each aloud |
| `separate` | `{"approval": "allow", "launchers": true}` (defaults) | On the separate desktop: `approval` replaces the one above there; `launchers` lets agents drive File Explorer, Start, search and Task Manager there |
| `updates` | `true` (default), `false` | The tray asks GitHub once a day whether a newer CoMochi is out. Nothing is downloaded until you choose to update (`mochictl update`) |
| `marks_seconds` | seconds, default `90` | How long marks stay after the agent that drew them has gone. `0` keeps them until you press Ctrl+Alt+Space or Stop |

CoMochi is open by default: agents use any app without asking, including File
Explorer and terminals. A short list stays off limits whatever is set here:
- security prompts (UAC, credential boxes, the lock screen);
- password managers;
- CoMochi itself;
- the agent's own host program and the processes that launched it.

`policy.json` rules (`view`, `deny`) still apply to single apps. For a stricter
setup, use `"approval": "ask"`, `"shells": false` and `"launchers": false`.
The separate desktop has its own `approval` and `launchers` under `separate`.
Shells follow the top-level setting there too.

It is read on every call, so a change, such as a new lock, applies at once. A file
that cannot be understood, including a misspelled key, stops all calls except
status and releasing keep-awake, rather than silently dropping a restriction.

### What asking first cannot catch

It goes by the names and roles a window reports, so these get through:

- a button shown only as an icon, or named in another language, or with a word
  not on the list, such as "Renew" or "Book";
- the "OK" or "Yes" of a confirmation box that was already open;
- keys a program gives its own meaning, such as Ctrl+D or `#` to delete,
  Alt and a letter for a button, or Delete while a whole page has the focus;
- Enter in a chat box that shows no Send button, swipe-to-delete on a row, and
  text with new lines that is pasted rather than typed;
- an agent that can run commands or edit files can change `config.json` itself.
  Use `"shells": false` if that matters.

The question also does not say which of two controls with the same name is
meant.

**Not tried yet:** the gesture, key and changed-screen checks on real windows.
They are tested only on a pretend computer.

## policy.json

Written when you choose "Always allow"; you can edit it.

```json
{
  "apps": { "notepad.exe": "full", "mspaint.exe": "view", "outlook.exe": "deny" },
  "power": "allow"
}
```

`view` means read and take pictures; `full` adds clicking and typing. Programs
that can start other programs (Explorer, Task Manager, search) are view only
unless set to `full` here, when `launchers` is off. The always-off-limits list cannot be overridden. A
file that cannot be parsed denies every app.

## Other files

| File | What |
|---|---|
| `audit.jsonl` | One line per action: time, session, mode, app, step, result. No text or screen content |
| `access.json` | The person's [access tools](access.md): keys, filters, voice, dictation, assistant |
| `buddy.json` | The [mochi on the desktop](mochi.md): whether, where and how large |
| `app-view\` | What the [app](app.md)'s web view keeps; can be deleted |
| `assistant\` | Where a chosen assistant runs; holds only how to reach CoMochi |
| `power-journal.json` | Power settings changed and not yet put back |
| `pictures\` | Screenshots saved by `mochictl look` (latest 20) |
| `logs\` | Daemon, viewer and tray logs |
| `update.json` | When the tray last checked for a newer version, and what it found |
| `updates\` | The installer `mochictl update` downloads, while it runs |

## Keeping the PC awake

A plain hold is a Windows power request, which disappears with the daemon. Two
things need your permission because they change your power plan:

- staying awake with the lid closed (lid action set to "do nothing"), and
- on Modern Standby laptops on battery, switching off the sleep timeout, since
  Windows otherwise ends the request after a few minutes.

Each change is written down first and undone when the hold ends. If the daemon is
killed, a small companion process puts the settings back; if that is gone too, the
next daemon does. A value you changed in the meantime is left as you set it.

Holds pause at 10% battery unless `floor` says otherwise. Do not carry a laptop in
a closed bag while the lid option is on.
