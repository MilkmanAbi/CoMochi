# The mochi on the desktop

![The mochi eating, listening, thinking, being happy and asleep](../assets/mochi.gif)

A small helper you can call from anywhere. Press **Ctrl+Alt+M**, or click it. It
hops over to the page you are on, says hello, and asks what you want.

The first time CoMochi starts, the mochi says hello and asks, one thing at a time:

1. What would make it easier to use: reading aloud, larger words, larger buttons.
2. Whether it may come when you say **"Hey Mochi"**. Off unless you choose it.
3. Who should answer questions it cannot: an AI program found here, any other AI, or
   nobody. Nobody unless you choose.
4. Whether to *show you how* or *do it with you*.

It speaks and has the keyboard from the start, and nothing has to be chosen. If a
form is open it starts helping with it at once. To change any of it, click the mochi
and choose *Settings*. From there, *More* leads to the chat, all settings, keeping
the mochi above other windows, and hiding it.

## Talking to it

Press **Ctrl+Alt+T**, choose *Talk to me* in its bubble, or say "Hey Mochi" if you
turned that on. Then say what you want. You can type it instead.

| Say | It |
|---|---|
| "help me with this", "I'm stuck", "show me how" | goes through the page with you |
| "fill this in with me" | asks for the answers and puts them in |
| "what is this page for" | tells you what it can see |
| "read this to me" | reads the page aloud |
| "scroll down" | does it |
| "open Notepad", "press Sign in" | says what it heard, and does it after a yes |
| "ask" and a question | says what it heard, and asks the AI you chose, after a yes |
| "change settings" | asks the first questions again |

Your voice is understood on this computer. It knows these sentences, and the names of
what is on the page; it is not a conversation. With "Hey Mochi" on, the microphone
stays open while the mochi is on the desktop, except while it is helping you. Nothing
is recorded or sent. A question for an AI goes to the company behind it as words,
with what it reads on your screen. [Which AIs](access.md#talking-to-an-assistant).

On a page with things to fill in it goes with you from box to box:

- A soft ring goes round the box, and its bubble says what goes there. It looks
  for an empty part of the page to stand in, so that it covers as little as it can.
- **You type; it notices** when you are done and hops to the next one. Go to
  another box yourself and it follows you.
- It speaks up where people stop and wonder: whether the page shows a price before
  you pay, which button sends the form, what the page said after you pressed it.
  It says only what it can read there, and says so when it cannot see it.
- **Do it for me**: tell it the answer, or pick it from large buttons, and it puts it
  in the box and checks that the page kept it. *I'll do it* switches back.
- **Say it**: speak the answer instead. Out of a list, this computer listens for just
  those choices and nothing leaves it. For other answers it uses what you chose for
  [dictation](access.md#dictation): Windows' voice typing, which may use Microsoft's
  servers, or the offline recogniser. Nothing goes on the page before you have
  seen or heard what it understood.
- **Press it for me**: it reads your answers back and presses the button only if you
  say yes to just those. It offers only a button whose name says that it sends the
  page, never *Cancel* or the like. Where it cannot be undone CoMochi's own
  question follows, in the same look, which no program can answer for
  you, the mochi included.
- Passwords and card numbers are yours to type. It does not read them, and only puts
  the keyboard in the box.
- *Skip this* and *Stop* are always there. Escape sends it away.

Its buttons are real ones for the keyboard and for screen readers: after the
shortcut they have the keyboard, and Tab, the arrows and Enter work. Called with
the shortcut it also speaks aloud, as it does when *Speak aloud* is on in Chat.

**Ctrl+Alt+M** types a character on some keyboards with an AltGr key, such as µ on
a German one. While CoMochi runs, that key calls the mochi instead.

| It | Means |
|---|---|
| Sits, blinks, nibbles, hums | Nothing is going on |
| Eats without stopping | An agent is using the computer |
| Leans in, with dots | The microphone is open |
| Looks up, with dots | The assistant is working on your question |
| Hops, with `!` | There is a question for you on screen |
| Tilts, with `?` | You stopped an agent; click to let it go on |
| Sleeps | Nobody has touched the computer for 3 minutes |

- **Right-click** it for the menu: help with this page, Chat, *Pin*, *Stay in
  the corner* (it then helps from there, without coming over), and closing it.
- **Drag** it anywhere. It remembers its place.
- **Stroke** it with the pointer. It likes that.

Questions to the assistant and its answers also appear in a speech bubble, for
those who would rather read than listen. What the other tools read out of a window
does not.

It takes the keyboard only when you call it with the shortcut, and gives it back
as soon as you choose. Clicks beside it go to what is behind it. When an
agent has to press something under it, it fades and lets the click through. It
hides while a game, film or presentation fills the screen, and keeps still if you
have turned off *Animation effects* in Windows; then it is simply there, without
hopping over. Its settings are in `buddy.json`.

It is drawn from shapes as it moves, so there are no pictures to load and it is
sharp at every size. `comochi-desktop buddy --pictures <folder>` saves every mood
as files.

**Tried** from the first start to an order sent with its help, with spoken answers
from a recording, and on about 15 public pages without sending anything.

**Not tried yet:** dragging and clicking with a real mouse (tests use a pretend
one), several screens with different scaling, Narrator or NVDA, and, most of all,
people with a disability.
