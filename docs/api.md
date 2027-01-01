# API

Every way into CoMochi makes the same calls to the daemon, and shows the same
reply text.

| Call | MCP tool | Command |
|---|---|---|
| `apps` | `apps` | `mochictl apps`, `mochictl open` |
| `state` | `state` | `mochictl state` |
| `look` | `look` | `mochictl look` |
| `act` | `act` | `mochictl act`, `click`, `type`, `set`, `key`, `scroll` |
| `assist` | `assist` | `mochictl assist` |
| `guide` | `guide` | `mochictl walk` |
| `notify` | `notify` | `mochictl notify` |
| `mode` | `mode` | `mochictl mode` |
| `awake` | `awake` | `mochictl awake` |
| `screen` | `screen` (`--simple`) | `mochictl screen` |
| `do` | `do` (`--simple`) | `mochictl do` |

A reply is `ok` or not, with text and sometimes a picture.

## apps

| Parameter | Meaning |
|---|---|
| `q` | Only windows whose title or program contains this |
| `open` | Start a program: a name (`notepad`) or a local `.exe` path |
| `args` | Arguments for `open`, a list of strings; see below |
| `follow` | Also read the window it opens |

Window numbers (`w1`, `w2`, ...) stay the same while the daemon runs.

Arguments are an allowlist, checked when the call arrives and again just
before the program starts. Some browser flags run other programs
(`--utility-cmd-prefix`, `--gpu-launcher`), so anything not listed is refused:

| Program | Flags | Other arguments |
|---|---|---|
| Edge, Chrome, Brave, Vivaldi | `--inprivate`, `--incognito`, `--new-window`, `--guest` | http and https addresses |
| Firefox | `-private-window`, `-new-window`, `-new-tab` (or with `--`) | http and https addresses |
| VS Code | `-n`, `--new-window`, `-r`, `--reuse-window` | an existing local file (not a folder) |
| Notepad | none | an existing local file |
| Paint | none | an existing local picture |
| File Explorer | none | an existing local folder (never a file, which it would run) |
| anything else | none | none |

Files are full paths on a drive (`C:\...`). Network paths, `file:`, `data:`
and `javascript:` addresses, `..`, quotes, `%` and files that run something
(`.exe`, `.bat`, `.ps1`, `.lnk`, `.url` and the like) are refused.

On the separate desktop, browsers and VS Code start with a profile folder of
their own (`separate\profiles` in CoMochi's folder). Without it they would join
the copy on the person's desktop and open there. Apps that run once per user
and have no such option (Notepad, Teams, Spotify and others) are refused there
while they run on the person's desktop. After any `act` or `open` there, the
reply warns if a window opened or changed on the person's desktop meanwhile.

## state

| Parameter | Meaning |
|---|---|
| `w` | Window number (`3` or `"w3"`) |
| `since` | A version from an earlier reply: send only what changed |
| `q` | Only elements whose name, value or role contains this, including off-screen ones |
| `at` | Only this element and what is inside it |
| `tabs` | List what Tab reaches, in order, with presses from the focus (`+3`, `-1`); estimates |
| `budget` | Rough token limit, 100 to 8000 (default 1200) |

Lines are `ref role "name" ="value" flags`, indented by nesting. The address of
a named link is left out; `at` on the link shows it after `->`. In a delta, `+`
is new, `~` changed, `-` removed, `hidden` is behind a dialog and `back` is
visible again. If `since` names a version that is no longer held, the full state
is sent and says so.

`wait` (seconds) with `since` answers as soon as the window differs from that
version, or when the time is up. Other callers are served meanwhile.

## look

| Parameter | Meaning |
|---|---|
| `w` | Window |
| `at` | Crop to an element |
| `size` | `s` (768 px, default), `m` (1280), `l` (1568) |
| `marks` | Draw element numbers |
| `text` | The words in the window, read by OCR on the computer, with `@x,y` points, instead of the picture |

MCP gets a JPEG. The command line saves it and prints the path (`--out` to
choose it); only the latest 20 are kept.

## act

| Parameter | Meaning |
|---|---|
| `w` | Window |
| `steps` | Up to 40 steps, each a string or an array |
| `obs` | What to return afterwards: `delta` (default), `state`, `none` |
| `limit` | Seconds the batch may run, 5 to 600 (default 25) |
| `follow` | If the steps open another window, read it too |

A target is a ref from `state`, `@x,y` (a point of the last picture or of
`look --text`), or a name: `"Save"`, `button:Save`, `edit:"First name"`,
`#automationId`. Names need no `state` first and are looked up when their step
runs. Acting needs the whole name; when only part of a name matches, or several
controls match, the reply lists them with refs instead of guessing.

| String | Array |
|---|---|
| `click 3` | `["click", 3]` |
| `click 3 right` | `["click", 3, "right"]`, then an optional count |
| `click 3 2`, `click @x,y 3` | `["click", 3, 2]` (double click; 3 clicks select a paragraph) |
| `click 3 shift` | `["click", 3, "shift"]` (`shift` and `ctrl` held during the click; real input only) |
| `click @120,80` | `["click", [120, 80]]` (pixels of the last picture, its dialogs included) |
| `select 4 9` | `["select", 4, 9]` (text from the start of 4 to the end of 9; `select 4` for one) |
| `type 4 'text'` | `["type", 4, "text"]` |
| `type 'text'` | `["type", null, "text"]` |
| `set 4 'value'` | `["set", 4, "value"]` |
| `key ctrl+s` | `["key", "ctrl+s"]` |
| `scroll 7 down 2` | `["scroll", 7, "down", 2]` |
| `scroll 7 0` | `["scroll", 7, 0]` (bring 7 into view: the app's own scrolling, then the wheel, checked) |
| `scroll @300,200 up 3` | `["scroll", [300, 200], "up", 3]` (the wheel, 5 notches a page) |
| `drag 3 @400,90 [right]` | `["drag", 3, [400, 90]]` (both ends in the window) |
| `hover 3 [secs]` | `["hover", 3, 1]` |
| `tap 3 [count]`, `hold 3 [secs]` | `["tap", 3, 2]`, `["hold", 3, 1.5]` (a finger) |
| `swipe 3 left [percent] [fingers]` | `["swipe", 3, "left", 40, 1]` (percent of the window) |
| `pinch 3 out\|in [factor]` | `["pinch", 3, "out", 2]` (out spreads two fingers: zoom in) |
| `rotate 3 90` | `["rotate", 3, 90]` |
| `draw 5 10,50 90,50 \| 50,10 50,90` | `["draw", 5, "10,50", "90,50", "\|", "50,10", "50,90"]` (pen; percent of 5's box) |
| `key tab*5` | `["key", "tab*5"]` (up to 50 presses) |
| `tab 9` | `["tab", 9]` (focus by Tab or Shift+Tab; the reply says how many) |
| `invoke 5 expand` | `["invoke", 5, "expand"]` (or `invoke`, `toggle`, `select`, `collapse`, `show`, `focus`) |
| `wait idle 5` | `["wait", "idle", 5]` |
| `wait text 'Saved' 10` | `["wait", "text", "Saved", 10]` |
| `wait gone 12` | `["wait", "gone", 12]` |
| `wait for 'Save' 10` | `["wait", "for", "Save", 10]` (until a control of that name can be used) |
| `try click 'Accept'` | `["try", "click", "Accept"]` (skipped if it is not there) |

In a string step, text is taken as written, backslashes included; one pair of
outer quotes is removed and there are no escapes. For line breaks or tabs use the
array form (`mochictl act 1 --steps '[["type",4,"a\nb"]]'`, or `--steps @file`).

All steps are checked before any runs. The batch stops at the first failure and
says which step and why.

`type`, and pastes (`ctrl+v`, `shift+insert`), return only once the app has
caught up. Apps such as editors built on web pages can take many seconds to show
a long text, and steps that do not go through the keyboard (`set`, `invoke`,
reading, pictures) would otherwise overtake it. Caught up means two things
together:

- The area around the focused control stopped changing. A blinking caret, and
  animations elsewhere in the window, do not count.
- The app's processes (all with its program name) stopped using more of the
  processor than they did just before the input. This counts because some apps
  do not redraw until they are done; what an app does anyway, such as playing a
  video, is left out.

The wait is up to 1 second plus 40 ms a character (90 s at most), within the
batch's time. If the app is still busy at the end, the step reports
`typed-busy`.

A batch runs for 25 seconds unless `limit` says otherwise; no step starts after
that, and the reply names the steps that did not run. A client that gives up
waiting does not stop a batch, so raise `limit` only as far as the client waits.
The command line uses 300. A `draw` that would not finish in the time left is
not started.

### Gestures

Offered, inside the agent's window: wheel at a point, drag, hover, tap, double
tap, press and hold, one- to four-finger swipes, pinch, rotate. Touch is
injected, so no touch screen is needed.

Not offered on purpose: swipes from a screen edge, three- and four-finger
swipes and taps (switching apps, desktops, showing the desktop), and the
Windows key. These drive the Windows shell rather than an app, and could hide
the person's work or switch desktops under them. Microsoft's list:
[Touch gestures for Windows](https://support.microsoft.com/help/17209).

The pen: `draw 5 10,80 50,20 90,80 | 20,50 80,50` puts ink inside element 5,
points in percent of its box, `|` lifting the pen between strokes; with `@x,y`
points it draws on the last picture. Up to 120 points. Apps see a pen with
pressure, so ink and signature boxes take it as handwriting. The pen moves about
1000 pixels a second.

Selecting text: `select` uses the text that pages and documents give screen
readers (it works in browsers and most editors), so no drag timing is needed.
Without it, `click @x,y 3` selects a paragraph and `click @x,y shift` extends
a selection. A drag presses, waits a moment, nudges past the system's drag
threshold, then glides, so text selection by dragging works too.

Pictures (`look`) include the window's open dialogs and menus, drawn where they
are on screen. The picture grows when a dialog reaches past the window, and the
reply names what is open over it. Points on such a dialog are accepted.

## assist

`w` (the window) and `steps`, up to 20. See [assist.md](assist.md).

## guide

| Parameter | Meaning |
|---|---|
| `w`, `steps` | Start a guide: up to 30 steps like `"button:Save 'Press Save'"` |
| `title`, `speak`, `focus` | A short title on the panel; read steps aloud; dim the rest |
| `auto` | CoMochi does this many steps from the start itself, showing each first; the person does the rest. Risky presses are still asked about |
| `end` | What to say at the end |
| `alone` | No agent is watching: leaves out I'm lost |
| `id`, `wait` | Wait up to 20 s for news about a running guide |
| `stop` | End it |

Replies: `g1 started: step 1 of 3`, `g1 step 2/3 waiting: "..."` (with `the
user pressed I'm lost`, or clicks elsewhere), `g1 done: ...`, `g1 stopped at
step 2: ...`. See [assist.md](assist.md).

## notify

| Parameter | Meaning |
|---|---|
| `text` | Up to 300 characters. Without it: recent notifications and replies |
| `kind` | `info` (default), `progress`, `done`, `stuck`, `attention`, `ask` |
| `percent` | For progress |
| `options` | Buttons for `ask`, 1 to 4 |
| `id` | Collect the answer to an earlier question |

Replies: `n4 shown`, `n4 answer: Yes`, `n4 the user pressed Stop`,
`n4 closed by the user`, or `waiting: n4 ...`.

## mode

| Parameter | Meaning |
|---|---|
| `set` | `takeover`, `handsoff`, `background` or `separate` |
| `close` | End the separate desktop |

## awake

| Parameter | Meaning |
|---|---|
| `on` | `false` releases your hold. With no parameters at all, shows status |
| `minutes` | End after this long |
| `display` | Keep the screen on too |
| `lid` | Keep running with the lid closed (asks the user) |
| `floor` | Pause below this battery percentage (default 10, `0` never) |
| `pid` | End when this process exits |
| `all` | With `on: false`: release every session's hold |

Each session has one hold; a new request replaces it. A hold from an MCP client
that has neither `minutes` nor `pid` ends when that client disconnects.

## screen and do

The same engine in plain words, for small models and for people. `screen`
(`window`, `find`) returns a short numbered list of what can be used. `do` takes
`text` ("type hello into Name then click Apply") or `action`, `target` and
`text`, and an optional `window`. It answers with what happened and the list as
it is now; an error ends with the call to try next. Pressing something that
sends, deletes, pays or the like asks the person each time. Pressing Enter is
not checked this way, so a chat message sent with Enter goes without asking.

## Refusals

The text starts with, or contains, one of these words.

| Word | Meaning |
|---|---|
| `denied` | Policy or the user does not allow it |
| `waiting` | A dialog or sign-in is waiting for the user; try again |
| `stale`, `ref` | That element is gone or now shows something else |
| `behind_modal` | A dialog or menu is in the way |
| `needs_foreground` | Background mode cannot do this |
| `in_use` | Background mode: the user is in that window |
| `paused` | Hands-off: the user is using the machine |
| `stopped` | The user pressed Esc, Ctrl+Alt+Space, or Stop on a notification |
| `covered`, `foreground_denied` | Real input could not safely reach the window |
| `locked` | The screen is locked, so real input cannot reach anything |
| `password` | Password fields are the user's |
| `disabled`, `readonly`, `unsupported` | The element cannot do that |
| `timeout`, `gone` | Ran out of time, or the window disappeared |
| `no_picture`, `outside`, `no_area` | A pixel click without a picture or outside the window; nothing to click |
| `off_screen` | `look` was asked to crop to something out of view |
| `bad_key`, `bad_value`, `bad_action` | The step names something that does not exist |
| `not_focusable`, `not_reached` | Tab cannot reach it, or did not within 60 presses |
| `uac` | Windows is asking the person for permission; wait for their answer |
| `muted` | The person turned CoMochi's notifications off |
| `conflict` | Windows Magnifier or the Backdrop colour filter already does that |
| `blocked`, `failed`, `interrupted` | Windows or the app did not accept it |
| `closed` | The separate desktop is not open |

## Command line

Global options: `--session NAME` (or `COMOCHI_SESSION`; default `cli`) keeps refs
and versions between commands; `--only a,b` narrows the session to those apps;
`--json` prints the raw reply.

Exit codes: `0` done, `1` the call failed, `2` wrong usage, `3` the daemon could
not be reached.

`access` runs the person's own tools ([access.md](access.md)). `run "task"` lets
a model on this PC do a task through `screen` and `do`: it looks for Ollama, LM
Studio and llama.cpp, or takes `--url` and `--model` (key in
`COMOCHI_MODEL_KEY`). An address outside this PC needs `--remote`, because what
is on screen is sent there.

Other commands: `status`, `desktop status|enable|disable|open|show|hide|close`,
`daemon start|stop|status`, `guide`, `connect`.

## MCP

`mochictl mcp` speaks MCP over standard input and output, both the stateless
2026-07-28 revision and the older `initialize` handshake. The nine calls
above are tools; with `--simple` only `screen` and `do`. Each client process is its own session; `--only` narrows it.

## Wire protocol

Between programs and the daemon: one JSON object per line on the named pipe, a
request followed by its response.

```json
{"id": 1, "session": "cli", "method": "state", "params": {"w": 1}}
{"id": 1, "ok": true, "content": [{"type": "text", "text": "w1 ..."}]}
```

Besides these calls there are `access` (`run`, `set` and `to`, `save`), `hello` (`only`, `ephemeral`), `status`
(`json`), `desktop` (`command`), `ping` and `shutdown`. The types are in
`crates/comochi-proto`.
