# Modes

A mode says how the computer is shared between you and the agent. There is one
mode at a time for the whole daemon. The agent sets it to match what you asked
for; the tray menu sets it too.

| | takeover | handsoff | background | separate |
|---|---|---|---|---|
| Real mouse and keyboard | yes | yes | no | yes, its own |
| Brings the window forward | yes | yes | no | in its desktop |
| Protects your focus | no | no | yes | not needed |
| Refuses the window you are in | no | no | yes | not needed |
| Your input pauses it | no | yes | no | no |
| Esc stops it | while acting | while acting and just after | no | no |
| Notice on screen | when switched to | while it works | no | the viewer |

## takeover

The default, and how most computer-use tools behave. The agent brings the window
it works on to the front and uses the pointer and keyboard. You can interfere; the
agent will see the result.

Accessibility actions are used where the app offers them, because they are more
reliable than clicking at coordinates. Keys, right and double clicks and pixel
clicks are real input, sent only when the target is in front and under the
pointer.

## handsoff

For "I will not touch it". A notice stays at the top of the screen and the display
stays on, until a minute after the last action. Using the mouse or keyboard pauses
the agent; it can go on once you have been idle for two seconds.

## background

For working alongside the agent. It uses accessibility actions and messages sent
straight to the window, never your pointer or focus. While it acts on a window,
that window is marked so it cannot jump to the front; if the app raises another of
its windows anyway, yours is put back. Clicking into the app yourself is
respected: nothing is pulled away from you.

What cannot be done this way is refused with `needs_foreground`: shortcuts with
modifiers, and input to toolkits that ignore messages (Chromium and Electron
content, WinUI, WPF pointer input and others). `separate` is the mode for those.

If the app is ended while the mark is set, the mark goes with it. If the daemon is
killed in that moment, the window keeps the mark until the app restarts.

## separate

The agent works in a desktop of its own. See
[separate-desktop.md](separate-desktop.md).

## Stopping

Pressing Esc while the agent acts in takeover or handsoff stops it. The key press
is not passed to the app. After that, actions are refused until you confirm, in a
dialog, that the agent may continue. Reading still works.

Esc sent by software does not count; only your keyboard does.

Ctrl+Alt+Space stops the agent at any time, in every mode, and so does Stop on
one of its notifications.

## Locking a mode

In `config.json`:

```json
{ "mode": "background", "lock_mode": true }
```
