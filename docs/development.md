# Development

Windows 11, stable Rust with the MSVC toolchain. No other tools.

```
cargo build
cargo test
cargo clippy --all-targets
cargo fmt
```

Stop a running daemon before rebuilding, or Windows will not replace the files:
`mochictl daemon stop`.

## Tests

| Where | What it covers | Touches the machine |
|---|---|---|
| `comochi-core/tests/core.rs` | Text model, refs, budgets, deltas | no |
| `comochi-core/tests/engine.rs` | Modes, approvals, stop key, keep-awake and restore, forwarding, against a pretend computer | no |
| unit tests | Steps, policy, settings, protocol, key parsing, pipe | temporary files, a test pipe |
| `mochictl/tests/e2e.rs` | The real programs against the test app | opens the test window; background mode |

Each end-to-end test uses its own data folder, so its own daemon, and allows only
`comochi-testapp`. One extra test uses the real mouse and keyboard on it, and runs
only when you set `COMOCHI_REAL_INPUT=1`; the screen must be unlocked.

`cargo test -p comochi-win -- --ignored` also checks the scheduled-task launcher
used by the separate desktop (build `comochi-testapp` first).

Not covered by automatic tests: real speech into a microphone, the Esc key and pausing on
your input (they need your own keyboard), power-plan changes on a real machine,
and a full separate desktop. Check those by hand after changing them.

## Where to change things

| To | Edit |
|---|---|
| Add or change a call | `comochi-proto` (method, tool definition, guide), then `comochi-core/src/engine`, then `mochictl/src/commands.rs` |
| Add a step | `comochi-core/src/steps.rs`, then `engine/act.rs` |
| Add an assist step | `comochi-core/src/assist.rs`, then `engine/assist.rs` |
| Change how marks look | `comochi-win/src/overlay/draw.rs` |
| Change notifications | `comochi-win/src/toast.rs` |
| Change plain words (`do`) | `comochi-core/src/phrase.rs`, then `engine/plain.rs` |
| Add an access tool | `comochi-core/src/access/mod.rs`, then `comochi-win/src/access/mod.rs` |
| Change what windows sound like | `comochi-core/src/access/sound.rs` |
| Change zoom | `comochi-win/src/magnify.rs` |
| Change the pen | `comochi-win/src/act/pen.rs` |
| Change what a mode does | `comochi-core/src/behaviour.rs` |
| Change which apps are off limits | `comochi-core/src/policy.rs` |
| Support another toolkit | `comochi-win/src/act` and `uia.rs` |
| Port to another system | implement the traits in `platform.rs`, `awake.rs`, `separate.rs` |

Tool definitions and the guide cost every agent tokens; a test limits the size.

## Probes

```
cargo run -p comochi-win --example focus_probe -- target\debug\comochi-testapp.exe
cargo run -p comochi-win --example uia_timing -- target\debug\comochi-testapp.exe
comochi-desktop viewer --check
```

The first shows which actions take focus (it moves your focus while running), the
second where read time goes, and the third whether the Remote Desktop control can
be set up, without connecting.

## Logs

`%LOCALAPPDATA%\CoMochi\logs`: `mochid.log`, `worker.log`, `viewer.log`,
`tray.log`, `restore.log`.
