# The mochi on the desktop

![The mochi eating, listening, thinking, being happy and asleep](../assets/mochi.gif)

A small companion that shows what CoMochi is doing, with its most useful tools
one click away. It is off until you want it: *Mochi on the desktop* in the tray
menu.

| It | Means |
|---|---|
| Sits, blinks, nibbles, hums | Nothing is going on |
| Eats without stopping | An agent is using the computer |
| Leans in, with dots | The microphone is open |
| Looks up, with dots | The assistant is working on your question |
| Hops, with `!` | There is a question for you on screen |
| Tilts, with `?` | You stopped an agent; click to let it go on |
| Sleeps | Nobody has touched the computer for 3 minutes |

- **Click** it for a menu: talk to the assistant, say or type what to do, write by
  speaking, read the window or the selection aloud. The tools act on the window
  you were in. The same menu has its size, *Always on top* and *Hide*.
- **Drag** it anywhere. It remembers its place.
- **Stroke** it with the pointer. It likes that.

Questions to the assistant and its answers also appear in a speech bubble, for
those who would rather read than listen. What the other tools read out of a window
does not.

It never takes the keyboard. Clicks beside it go to what is behind it. When an
agent has to press something under it, it fades and lets the click through. It
hides while a game, film or presentation fills the screen, and keeps still if you
have turned off *Animation effects* in Windows. Its settings are in `buddy.json`.

It is drawn from shapes as it moves, so there are no pictures to load and it is
sharp at every size. `comochi-desktop buddy --pictures <folder>` saves every mood
as files.

**Not tried yet:** dragging and clicking with a real mouse (tests use a pretend
one), several screens with different scaling, and Narrator or NVDA. Everything in
its menu also has a key, listed in [access.md](access.md).
