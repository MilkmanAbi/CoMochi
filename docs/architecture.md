# Architecture

```
agent ── MCP ──> mochictl mcp ─┐
agent ── shell ─> mochictl ────┼── named pipe ──> mochid ── Windows
you ──── tray ──> comochi-desktop ┘                 │
                                                    └── pipe ──> mochid --worker
                                                                 (separate desktop)
```

## Crates

| Crate | Responsibility | May depend on |
|---|---|---|
| `comochi-proto` | The API: messages, method names, modes, tool definitions, agent guide | nothing of ours |
| `comochi-core` | The engine: UI text model, refs and deltas, steps, modes, policy, approvals, keep-awake rules, pictures, assist steps, notices, plain words, and the logic of the access tools. No OS code | proto |
| `comochi-win` | Windows: windows, accessibility, input and touch, focus, overlays, notifications, zoom, speech, dialogs, power, child sessions | core, proto |
| `comochi-ipc` | The pipe and starting the daemon | proto |
| `comochi-mcp` | MCP protocol translation | proto |
| `mochid` | The daemon and the separate desktop's management | core, win, ipc, proto |
| `mochictl` | Command line and MCP entry point | mcp, ipc, proto |
| `comochi-desktop` | Tray icon, app window, viewer and the mochi on the desktop | win, ipc, proto |
| `comochi-practice` | The pretend email the mochi teaches with | nothing of ours |
| `comochi-testapp` | The window the tests drive | nothing of ours |

The engine reaches the operating system only through the traits in
`comochi-core/src/platform.rs` (windows and input), `present.rs` (showing and
telling the person), `awake.rs` (power) and `separate.rs` (the separate
desktop). Another platform implements those.

## A call

1. A client sends a request line on the pipe.
2. The daemon's connection thread works out which processes the caller is, and
   hands the request to the engine thread, which owns all COM objects.
3. The engine reads settings, checks policy, applies the mode's behaviour
   (`behaviour.rs`), and uses the platform.
4. The reply goes back; the same text reaches MCP and command-line users.

Calls are carried out one at a time. In separate mode, `apps`, `state`, `look` and
`act` are passed on to the worker.

## Decisions

### One daemon owns all state

- **Decision:** a per-user background process holds refs, versions, mode, holds
  and the separate desktop. Clients are thin.
- **Why:** command-line agents make one process per call and need refs to survive;
  a mode, a keep-awake hold or a second desktop cannot belong to a short-lived
  process; several agents must agree on what is happening.
- **Rejected:** each client driving Windows itself (no shared state, command line
  unusable); a Windows service (runs in the wrong session, needs administrator).
- **Security:** the daemon is where policy is enforced, so clients cannot pass
  settings that loosen it. It runs unelevated.

### Named pipe, current user only

- **Decision:** a pipe whose access list holds only the user's identifier, remote
  clients rejected, first instance claimed; clients verify the server runs as the
  same user and allow it to identify but not impersonate them.
- **Why:** no network port, and the operating system does the authentication.
- **Rejected:** a localhost HTTP port (any local user or web page could try it).
- **Limit:** any program of the same user can call the daemon. That program could
  drive Windows by itself; policy is a guard rail for agents, not a sandbox.

### Platform-neutral engine behind a narrow interface

- **Decision:** all rules live in `comochi-core` and are tested against a pretend
  computer.
- **Why:** mode rules, approvals and power clean-up are testable without touching
  a real machine, and stay in one place.
- **Rejected:** rules inside the Windows code (untestable without a desktop).

### Modes are one table

- **Decision:** `behaviour.rs` turns a mode into a few flags; the engine and the
  backend follow the flags and never test for mode names.
- **Why:** adding or changing a mode is one place.

### Viewer on the built-in Remote Desktop control

- **Decision:** host the control through `atl.dll`, driven late-bound from Rust.
- **Why:** nothing to install, and it is the supported way into a child session.
- **Rejected:** a script-based viewer (a second language, harder to ship); a
  third-party RDP library (more code to trust, no child-session support).
- **Security:** sharing of clipboard, drives and devices is off; credentials are
  typed only into Windows' own boxes.

### Power changes are journalled

- **Decision:** write what will change to disk before changing it; undo on release,
  from a watcher process if the daemon dies, and at the next start. Never overwrite
  a value the person changed.
- **Why:** a lid left on "do nothing" can overheat a laptop in a bag.
- **Rejected:** restoring only on clean exit.

### Helping is separate from doing

- **Decision:** `assist` and `notify` are their own tools, with a `Presenter`
  backend apart from the `Platform` that drives apps.
- **Why:** showing and telling never touches an app, so it is allowed in every
  mode and needs no approval for the app; the rules stay simple.
- **Rejected:** overlay steps inside `act` (they would be refused in background
  mode and mixed into the audit of actions).
- **Safety:** notifications and captions name CoMochi and carry no links; see
  [assist.md](assist.md).

### The person's tools do not wait for agents

A batch from an agent can hold the engine for minutes. The access tools
(`comochi-win/src/access`) therefore run on a thread of their own, with their own
connection to the accessibility tree, and calls to them are answered on the
connection's thread. Only a wish ("click Save") goes through the engine, because
it is an action like any other. Marks are drawn in separate windows for agents,
the person and the pointer, so nobody clears anybody else's.

An assistant asked by voice (`access/assistant.rs`) is a separate program that
connects back over MCP like any other agent, so no rule has to be written twice.
It runs in a Windows job object: stopping it ends whatever it started.

The keyboard is hooked only between the leader key and the end of the command.
Escape gives it back from inside the hook, whatever the rest is doing.

### Messages are Windows notifications

- **Decision:** `notify` uses ordinary Windows notifications, registered for the
  current user with a COM class for their buttons.
- **Why:** they look like the rest of Windows, follow its text size and
  contrast, are read by screen readers, can be muted, and are kept in the
  notification centre. Questions use the reminder style, which stays on screen.
- **Rejected:** CoMochi's own windows (tried first: they looked out of place,
  could not be muted or found later, and the keyboard could not reach them);
  a Start-menu shortcut to register the app (more to install and remove).
- **Limit:** muting and do not disturb are the person's choice; CoMochi tells
  the agent rather than getting round them. Ctrl+Alt+Space stops the agent
  whatever they are set to.
### Text first, pictures on request

- **Decision:** windows are described as short lines with stable numbers, and
  later reads send differences.
- **Why:** far fewer tokens than screenshots, and the numbers make actions exact.
