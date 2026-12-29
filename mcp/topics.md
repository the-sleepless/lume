# logs
`logs` sources: `lume` (the desktop, this start of the computer), `system` (the whole journal), `crashes` (programs that crashed), `lume-crashes` (backtraces of Lume), `assistants` (what assistants did). `filter` keeps the lines with that text, ignoring case; `lines` is 40 by default, 400 at most, the latest ones. A slow desktop: ask the user to start Lume with LUME_TRACE=<file>, and read that file.

# state
`windows` lists every window, also minimized and on other desktops; the first is the front one. Places are in logical pixels, the same as pointer positions, with the origin at the top left of the first monitor. `state` with `about`: `monitors`, `usage` (processor, memory, disk, battery) or `settings` (with `filter`, by the name of the key; one key alone also shows its options).

# screen
`screenshot` takes `window` (works even if it is covered or minimized), or `monitor` by name, or nothing for the monitor in use. `area` is [x, y, width, height] inside it, in logical pixels. `width` is that of the picture, 1000 by default; what is small needs `area`, not a larger width. `see` in an action is the same for the window in front, with its menus, taken right after the action; if the window had not reacted yet, `wait` and take another. The answer tells the scale: position = origin + picture position x scale.

# elements
`elements` reads a window as a screen reader does: reference, kind, name, text and state. `click` and `fill` with `window` and `name` find it themselves, and do nothing if several fit. With many, use `filter` (text) or `role` (part of the kind, such as "button"). References stay valid while the element exists; `click` and `fill` look again for its place first, and fail if it left. What an application does not tell (games, some Electron ones, the settings of Lume) needs `screenshot` and `pointer`. To pick from a list, use `choose`; where the application refuses it, click the list, look and click the item. Password fields are never read or filled.

# input
`force: true` (on `pointer`, `keys`, `text`, `click`, `fill`, `choose`) ignores the mouse and keyboard of the user while the action runs, and needs the permission Force input besides Input. Their shortcut that cuts assistants still works. In `batch`, put it on each step.
`text` writes any language, whatever the keyboard: the field gets it whole when its application allows that. New lines are the Return key, which may send a message. `keys` is for combinations, by name: ctrl, shift, alt and super, then a letter or a name such as Return, Tab, Escape, Delete, Left, F5. Both take the `window` they are for and bring it to the front; `text` stops if another one comes over it. The pointer glides so that the user sees it. Shortcuts of the desktop work too.

# windows
`open` waits up to 8 s for the window and tells its id. `window` with `move` takes [x, y, width, height] of the inside, without the title bar; monitors are in `state`. `close` is what the button of the window does: the application may ask to save. `set` changes one setting at once; those that could lock the user out ask them to confirm.

# commands
`run` starts `sh -c` in the user's home, and answers the output and the exit code. Unless the user allowed all of them, each one is a question on their screen: keep it short and clear, one purpose for each, and say in the chat why. What runs for long goes in the background with its output in a file. `admin` is the same as root and always asks for the password; prefer `run`. `inject` loads a library inside a program: with `app` when it opens (LD_PRELOAD), with `window` in one that is open, which needs gdb and the password. Browsers, password managers, games and Lume are refused.
