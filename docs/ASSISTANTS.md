# Assistants

An assistant such as Claude can see and use a Lume session through MCP: logs, windows, pictures, elements, pointer and keyboard, settings and commands. Off by default, in Settings > Developer.

## Connecting

1. Settings > Developer: turn it on, turn the server on and choose the permissions. Each change asks for the administrator password.
2. Add `lume-mcp` to the assistant's program. For Claude Code: `claude mcp add lume -- lume-mcp`.
3. Accept the question that Lume shows on the first request of each connection. "Always connect this program" asks for the password once and never again for that program; Settings > Developer forgets it.

Ctrl+Alt+Escape (can be changed) cuts every connection and turns the server off, over anything.

## Permissions

Off, Ask or Allow. Ask is one question for each connection, and one for each command.

| Permission | Tools | Allow possible |
|---|---|---|
| Logs | `logs` | yes |
| State | `windows`, `state`, `wait` for a window title | yes |
| Screen | `screenshot`, `filters` | yes |
| Applications | `open`, `window` | yes |
| Elements | `elements`, `wait` inside a window | yes |
| Input | `pointer`, `keys`, `text`, `click`, `fill`, `choose` | yes |
| Assistant first | none: what the Input tools do goes on whatever the user touches | yes. A no to the question leaves Input as it is |
| Settings | `set` | yes |
| Commands | `run` | yes |
| Code injection | `inject` | yes, with a password of its own to turn on |
| Administrator | `admin` | yes: no question and no password. Ask wants both each time |

Allow for the administrator goes back to Ask when the session ends, or after the time chosen. `guide`, `batch` and `jobs` need none. Every request goes to `~/.local/state/lume/assistants.log`, with how long it took and without the text that was typed.

## Few calls, side by side

Each call costs the assistant seconds of thinking, and Lume a fraction of one, so a task is fast when it takes few, and when nothing waits for something else:

- A connection takes up to 16 requests at once, answered as they are ready.
- `batch` does known steps in one call, and its `lanes` run side by side. `background: true` makes a job of what takes long, and `jobs` lists, waits and cancels.
- `click`, `fill`, `choose`, `pointer`, `keys`, `text` and `open` answer with a picture unless `see` is false, and in `batch` only the last step of a lane does. `lume-mcp` first has Lume keep how the window is (`baseline`, with no picture), then asks for what changed since, for up to 3 s; a small change comes alone, cut out. It is an ordinary request with the permission for the screen, so an Ask there asks. Without a picture, the answer says that the action was done, so that it is not repeated.
- A window or an application that is not there is answered with those that are.
- The tools used most are marked to be loaded from the start (`anthropic/alwaysLoad`).
- `click`, `fill` and `choose` find an element by window and name. `choose` asks the application to pick an option of a list, without opening it. `click` asks a button, check box, radio, switch, link, tab or menu item to act by itself, without the pointer or bringing the window forward; other elements, and applications that offer no such action, get the pointer. When several fit, nothing is done and the answer lists them.
- An action answers after 25 ms (300 ms for a click that the application does by itself, which GTK 4 does late), so what the window does later needs `wait` or `screenshot`. After `open`, it waits for the window and for it to be quiet for 80 ms, at most 1 s.

## Watching

A wait has no limit of its own: without a time it answers only when what is awaited happens, and costs no tokens meanwhile. Every 25 s `lume-mcp` sends an MCP progress notification, so that the assistant's program does not drop the call; that program may still limit it (Claude Code: about 28 hours by default).

`wait` with an element (or a window) answers with what appeared in it and what left, with no picture and no calls in between. `lume-mcp` reads the elements again, 0.3 s to 5 s apart by how long a reading takes, and keeps what each watch last saw, so a change between two waits is told by the next. Elements are compared by what they tell, not by reference, and only those on screen count.

## Games

`pointer` `look` sends movements of the mouse, not places, as games that hold the cursor read them; `keys` with `hold` keeps keys down, up to 10 s. Both put the window in front, and without Assistant first a movement of the user stops them.

## Pictures

The first picture of a window, monitor or area comes at once. The next one waits until something really changed, for 10 s by default and as long as asked, and without a change there is none. `core/changes.rs` compares cells of 16 pixels in shades of gray:

- New content counts once it is still for 200 ms, down to one letter.
- A caret, noise, and what is the same up to 6 pixels to the side do not count.
- With `sensitivity` low, what counts is a change of edges from one pixel to the next, so a highlight under the pointer does not; icons or text that a hover brings up still do.
- A cell that moves all the time is animated: it counts only when it rests with something that it did not show before.
- What returns to the same looks three times in 12 s is a loop.
- When over 35% of the picture leaves what it usually shows, it is a new scene, also in motion.

It looks at most 8 times a second, and only when something was drawn.

### Filters

Each belongs to an application and applies to pictures of its windows, not of a monitor. The user makes them with Filter in the screenshot tool, and forgets them in Settings > Developer; they are kept in `~/.config/lume/filters/`. An assistant makes its own with `filters`, which end with its connection.

- **Ignore** an area, or a cut picture wherever it is (80% of its pixels have to fit, so an animated figure escapes it).
- **Wait for** a cut picture: then only its appearing gives a picture.

`core/filtering.rs` covers what is ignored with what the last picture showed, before comparing. Lume does not read text: to act on words, cut a picture of them.

## In the background

With `window`, an action happens in that window wherever it is, unless `focus: true` brings it to the front.

- **Wayland** (`core/ghost.rs`): each application only knows the events that it gets, so it is told of a pointer and a keyboard of its own. The user's stay where they are. Each application has its own hand, so several work at once.
- **X11** (`core/loan.rs`): XWayland has one pointer and one keyboard for all its windows. Lume waits for a pause of the user (1.5 s, for up to 5 s; not when the assistant comes first), lends them for a moment and puts everything back: the window in front, the order, the pointer, minimized windows. What the user types meanwhile reaches their own window. With an application of the user in full screen it is refused, unless the assistant comes first.

## Writing

`text` says which window it is for. In the one in front, it stops if another one comes over it. Without a window it only writes in a field of Lume itself. `keys` without a window go to the one in front, unless the assistant runs in it: a Return there would answer the assistant itself.

`text` and `fill` do not depend on the user's keyboard:

1. In the window in front, the field takes the text whole, as from an input method (text-input-v3), when its application allows it.
2. Other Wayland applications get keys of a keymap made of the characters of the text; the user's comes back at the end.
3. X11 applications get the keys that the user's keyboard has. If a character has no key of its own, as accents made with dead keys, the text is pasted with Ctrl+V and the last copy of the clipboard history comes back. With the history off, that copy is lost.

Combinations (`keys`) use the active layout, then the user's other layouts, then the American place of the key, as applications do.

## Guarantees

- The permissions are in `/etc/lume/development/<uid>`, of root. Any program can write to `~/.config/lume`, so what it says about them is ignored. Only turning things off, and forgetting a program or a game, need no password.
- Lume decides every request. `lume-mcp` is another process and decides nothing, and the socket is only for the user, never on the network.
- With the session locked everything is refused. Pictures, elements, windows and input are refused while a password window, a question of Lume or Settings > Developer is in sight, also in the middle of an action.
- As root without a password, `dist/development` decides by itself: the file has to allow it, and the caller has to be the Lume of the session, not one that another program started. It ends the command when Lume lets go of it.
- Questions are not answered by Enter, by a click in the first 0.7 s, nor by an assistant. Without an answer they are a no.
- A command is shown whole, or refused: characters that would hide part of it are not accepted.
- Without Assistant first, the user's hands win: a move of the mouse or a key stops what the assistant does in front, and typing in an application stops what it does there.
- With it, actions go on (`core/held.rs`): where one needs the keyboard, the user's keys wait and are typed when it ends; in front, their pointer is ignored. What they held down is let go first. The shortcut that cuts assistants, Ctrl+Alt+Backspace and switching terminals never wait.
- A tray icon that cannot be hidden while the server is on, in another color while something is connected. Over a full-screen window nothing shows it. Panels without a tray get a mark on every monitor instead.
- Password fields are never read or filled: the application tells which ones they are, to the accessibility service or with the field. One that tells neither is not known. Code injection refuses browsers, password managers, Lume, and games that the user did not list as offline in Settings > Developer (adding one asks for the password; open windows come first in the list, for games with no entry in the menu). The list shows while Code injection is not off. A game is what runs through Steam, Wine, Proton, Gamescope or Lutris, is in the Games category of the menu, or is marked for frame generation.

## Limits

- With Input or Commands allowed, an assistant can do what the user can. The guarantees above protect the password and the permissions, not files. With Administrator allowed, nothing is protected.
- A program that always connects is known by its path. Another program of the user can replace it or pretend to be it, and gets the same permissions.
- In the background, copying and pasting do not work, and two windows of one application count as one: without Assistant first, while the user writes in one, the other waits.
- For an X11 window the screen may blink, and a game that pauses without the keyboard pauses.
- A text that changes inside an animation may not count as a change.
- Lume does not see whether a listed game goes online, and a game that none of those signs tells apart is taken for an ordinary program.
- The windows for passwords are known by a list of names (`core/tools.rs`).
- Elements come from the accessibility service (AT-SPI): games and Lume's own windows tell none, and Electron and Chromium applications only when started with `--force-renderer-accessibility`, which the user can turn on in Settings > Opening apps.
- Injecting into an open program needs `gdb`, which is not installed by default.

## Files

| Path | Does |
|---|---|
| `mcp/` | `lume-mcp`: the protocol, the tools' descriptions, `wait`, `batch`, `jobs` and the guide (`GUIDE.md`, at most 2 KB, and `topics.md`) |
| `dist/development` | Writes the permissions and runs commands as root, through `pkexec` |
| `src/services/development.rs` | Permissions, socket and log |
| `src/services/elements.rs` | Reads elements |
| `src/core/development.rs` | Decides each request, with the questions |
| `src/core/tools.rs`, `hands.rs`, `typing.rs`, `commands.rs` | What the tools do |
| `src/core/shots.rs`, `changes.rs`, `filtering.rs` | Pictures, what counts as a change, and filters |
| `src/services/filters.rs`, `src/shell/shot_filter.rs` | The user's filters, and Filter in the screenshot tool |
| `src/core/ghost.rs`, `loan.rs` | Windows that are not in front: Wayland and X11 |
| `src/core/held.rs` | What the user touches and waits |
| `src/shell/development.rs` | Popup, and the mark for panels without a tray |

A new tool needs its permission in `needs` (and in `sees_or_touches` if it shows or reaches windows, and `uses_hand` if it points or types), its code in `run_tool` and its description in `mcp/src/tools.rs`.
