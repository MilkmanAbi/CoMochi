# The separate desktop

In `separate` mode the agent works in a Windows **child session**: a second
desktop for your own account, with its own mouse, keyboard, clipboard and screen.
You keep working on yours. Real input works there, so apps that ignore background
input can be driven.

## Using it

Ask the agent for it, or run:

```
mochictl mode separate
```

1. **Once:** Windows asks for administrator approval to enable child sessions.
2. A window titled "CoMochi separate desktop" opens. Windows may ask you to sign
   in. That box is yours: CoMochi never sees or stores what you type.
3. When the desktop is up, CoMochi starts its helper inside it. Windows may
   still be finishing the sign-in when the desktop first appears, so the helper
   is started a few seconds after that, and again (up to five times) if it does
   not answer. Then the agent's `apps`, `state`, `look` and `act` happen there,
   and `apps --open` starts programs there.

The window is for watching. It takes focus only when you click it. Closing or
minimizing it just hides it (a truly minimized viewer would stop input); show it
again from the tray icon or `mochictl desktop show`. If you click in and type, you
are typing into the agent's desktop.

End it with `mochictl mode takeover --close`, `mochictl desktop close`, the tray
menu, or right-click the viewer's title bar. Ending it logs that desktop off and
closes everything in it. Stopping the daemon ends it too.

## Know before using it

- It is the same user account: the agent there can reach your files as your apps
  can. It separates input and screen, not data.
- Some of your startup programs start a second time there.
- Apps that run once per user would open on your desktop instead. Browsers
  (Edge, Chrome, Brave, Vivaldi, Firefox) and VS Code therefore start there with a
  profile of their own, kept in `separate\profiles` in CoMochi's folder, so the
  agent's browser has none of your sign-ins, history or tabs, and its VS Code
  none of your settings, sign-ins or extensions. VS Code's start page may
  still list folders you opened recently. Apps that cannot be
  kept apart this way (Notepad, Teams, Spotify and others) are refused there while
  you have them open.
- Links, files and launches can still be handed to an app on your desktop. After
  each `act` or `open` in the separate desktop, the main daemon checks your
  desktop for a window that opened or changed meanwhile, and warns the agent so
  it tells you.
- Clipboard, drive and printer sharing between the two are switched off.
- While it exists, Windows may not lock normally or restart until it is ended.
- It uses Windows' Remote Desktop components on this machine only. Enabling child
  sessions does not turn on Remote Desktop access from other computers.
- To undo the one-time setup: `mochictl desktop disable`.

## Approvals

App approvals are asked inside the separate desktop. When one is waiting, the
viewer is brought into view and the agent is told.

## How it works

`mochid` enables the feature if needed, starts `comochi-desktop viewer` (which
hosts the built-in Remote Desktop control and connects to the child session),
waits for the new desktop, starts `mochid --worker` inside it with a one-off
scheduled task, and passes calls to it over a second pipe.

## Status

The whole path has been run on one Windows 11 laptop: signing in, the worker
starting in the new desktop, an app there being opened, read and driven with real
input, the work going on while the viewer was minimized away, the close button
only hiding it, and ending the desktop afterwards. The clipboards stayed separate
in earlier experiments. Reopening it, other machines and Windows Home editions
have not been tried.
