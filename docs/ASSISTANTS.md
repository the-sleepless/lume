# Assistants

An assistant such as Claude can see and use a Lume session through MCP: logs, windows, pictures, elements, pointer and keyboard, settings and commands. Off by default, in Settings > Developer.

## Connecting

1. Settings > Developer: turn it on, turn the server on and choose the permissions. Each change asks for the administrator password.
2. Add `lume-mcp` to the assistant's program. For Claude Code: `claude mcp add lume -- lume-mcp`.
3. Accept the question that Lume shows on the first request of each connection.

Ctrl+Alt+Escape (can be changed) cuts every connection and turns the server off, over anything.

## Permissions

Off, Ask or Allow. Ask is one question for each connection, and one for each command.

| Permission | Tools | Allow possible |
|---|---|---|
| Logs | `logs` | yes |
| State | `windows`, `state`, `wait` | yes |
| Screen | `screenshot` | yes |
| Applications | `open`, `window` | yes |
| Elements | `elements` | yes |
| Input | `pointer`, `keys`, `text`, `click`, `fill`, `choose` | yes |
| Force input | `force: true` on an Input tool | yes |
| Settings | `set` | yes |
| Commands | `run` | yes |
| Code injection | `inject` | no: its own password to turn on, and a question each time |
| Administrator | `admin` | no: a question and the password each time |

`guide` and `batch` need none. Every request goes to `~/.local/state/lume/assistants.log`, without the text that was typed.

## Few calls

Each call costs the assistant seconds of thinking, and Lume a fraction of one, so a task is fast when it takes few:

- `see` in an action also answers with a picture of the window in front, with its menus. `lume-mcp` asks Lume for it as for any other picture, with the same permission and refusals. Without a picture, the answer says that the action was done, so that it is not repeated.
- `click`, `fill` and `choose` find an element by window and name. `choose` asks the application to pick an option of a list, without opening it. When several fit, nothing is done and the answer lists them.
- `batch` does known steps in one call.
- An action answers after 25 ms, so what the window does later needs `wait`. After `open`, it waits for the window and for it to be quiet for 80 ms, at most 1 s.

## Writing

`text` says which window it is for and stops if another one comes to the front. Without a window it only writes in a field of Lume itself. `keys` without a window go to the one in front, unless the assistant runs in it: a Return there would answer the assistant itself.

`text` and `fill` do not depend on the user's keyboard:

1. The field takes the text whole, as from an input method (text-input-v3), when its application allows it.
2. Other Wayland applications get keys of a keymap made of the characters of the text; the user's comes back at the end.
3. X11 applications get the keys that the user's keyboard has. If a character has no key of its own, as accents made with dead keys, the text is pasted with Ctrl+V and the last copy of the clipboard history comes back. With the history off, that copy is lost.

Combinations (`keys`) use the active layout, then the user's other layouts, then the American place of the key, as applications do.

## Guarantees

- The permissions are in `/etc/lume/development/<uid>`, of root. Any program can write to `~/.config/lume`, so what it says about them is ignored. Only turning things off needs no password.
- Lume decides every request. `lume-mcp` is another process and decides nothing, and the socket is only for the user, never on the network.
- With the session locked everything is refused. Pictures, elements, windows and input are refused while a password window, a question of Lume or Settings > Developer is in sight, also in the middle of an action.
- Questions are not answered by Enter, by a click in the first 0.7 s, nor by an assistant. Without an answer they are a no.
- A command is shown whole, or refused: characters that would hide part of it are not accepted.
- The user's hands win: a move of the mouse or a key stops the assistant and lets go of what it held. With Force input, an action that asks for it goes on and their pointer and keys are ignored until it ends; the shortcut that cuts assistants and switching terminals still work.
- A tray icon that cannot be hidden while the server is on, in another color while something is connected. Over a full-screen window nothing shows it. Panels without a tray get a mark on every monitor instead.
- Password fields are never read or filled: the application tells which ones they are, to the accessibility service or with the field. One that tells neither is not known. Code injection refuses browsers, password managers, applications marked for frame generation and Lume.

## Limits

- With Input or Commands allowed, an assistant can do what the user can. The guarantees above protect the password and the permissions, not files.
- The windows for passwords are known by a list of names (`core/tools.rs`).
- Elements come from the accessibility service (AT-SPI): games, some Electron applications and Lume's own windows tell none.
- Injecting into an open program needs `gdb`, which is not installed by default.

## Files

| Path | Does |
|---|---|
| `mcp/` | `lume-mcp`: the protocol, the tools' descriptions, `wait`, `batch` and the guide (`GUIDE.md`, at most 2 KB, and `topics.md`) |
| `dist/development` | Writes the permissions, through `pkexec` |
| `src/services/development.rs` | Permissions, socket and log |
| `src/services/elements.rs` | Reads elements |
| `src/core/development.rs` | Decides each request, with the questions |
| `src/core/tools.rs`, `hands.rs`, `typing.rs`, `commands.rs` | What the tools do |
| `src/shell/development.rs` | Popup, and the mark for panels without a tray |

A new tool needs its permission in `needs` (and in `sees_or_touches` if it shows or reaches windows), its code in `run_tool` and its description in `mcp/src/tools.rs`.
