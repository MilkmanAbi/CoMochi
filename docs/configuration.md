# Configuration

Everything is in `%LOCALAPPDATA%\CoMochi` (the tray menu opens it). Only you edit
these files; no agent call can change `config.json`. `COMOCHI_HOME` points
CoMochi at another folder, which also means a separate daemon.

## config.json

Optional. All keys are optional.

```json
{
  "approval": "ask",
  "only": ["notepad", "mspaint"],
  "mode": "takeover",
  "lock_mode": false,
  "power_settings": "ask",
  "audit": true,
  "separate": { "approval": "allow", "launchers": true }
}
```

| Key | Values | Meaning |
|---|---|---|
| `approval` | `ask` (default), `allow` | Ask before an agent first uses an app |
| `only` | list of programs | Nothing else is visible or reachable |
| `mode` | a mode | The mode when the daemon starts |
| `lock_mode` | `true`, `false` | Agents may not change the mode |
| `power_settings` | `ask` (default), `allow` | Ask before changing power-plan settings |
| `audit` | `true`, `false` | Keep the action log |
| `notify` | `{"sound": true, "speak": false}` | Notification sound; also read each aloud |
| `separate` | `{"approval": "allow", "launchers": true}` (defaults) | On the separate desktop: `approval` replaces the one above there; `launchers` lets agents drive File Explorer, Start, search and Task Manager there |

The separate desktop is the agent's own, apart from your screen, mouse and
keyboard, so by default agents open and use apps there without asking,
including File Explorer. It is still your account, with your files. Shells,
password managers and the rest of the off-limits list stay off limits there,
and `policy.json` rules (`view`, `deny`) still apply. Set `"approval": "ask"`
or `"launchers": false` under `separate` to tighten it.

It is read on every call, so a change, such as a new lock, applies at once. A file
that cannot be understood, including a misspelled key, stops all calls except
status and releasing keep-awake, rather than silently dropping a restriction.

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
unless set to `full` here, except on the separate desktop (see `separate`
above). The always-off-limits list cannot be overridden. A
file that cannot be parsed denies every app.

## Other files

| File | What |
|---|---|
| `audit.jsonl` | One line per action: time, session, mode, app, step, result. No text or screen content |
| `power-journal.json` | Power settings changed and not yet put back |
| `pictures\` | Screenshots saved by `mochictl look` (latest 20) |
| `logs\` | Daemon, viewer and tray logs |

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
