# The app

![The app's controls and chat](../assets/app.png)

Open it from the Start menu, the tray menu, or with `comochi-desktop app`. Closing
the window leaves CoMochi running; it is only a place to change things.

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
  choose one. Here answers are shown in full and not read aloud. "This window"
  means the last one you used.

CoMochi never lists this window for agents. An agent with a shell of its own could
still edit the settings files, as any program can. The app has no settings of its
own; it
changes the files described in [configuration.md](configuration.md).

For a clean screen, such as when recording, turn off *Mochi on the desktop* and
close the window. Agents work the same without either.

It needs Microsoft Edge WebView2, which comes with Windows 11.
`comochi-desktop app --picture <file> [--tab chat] [--dark] [--zoom 1.5]` saves how
it looks without showing it.

**Not tried yet:** Narrator or NVDA, high contrast themes, Codex, and starting with
Windows after a real sign-in.
