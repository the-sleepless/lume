# logs
`logs` sources: `lume` (the desktop, this start of the computer), `system` (the whole journal), `crashes` (programs that crashed), `lume-crashes` (backtraces of Lume), `assistants` (what assistants did). `filter` keeps the lines with that text, ignoring case; `lines` is 40 by default, 400 at most, the latest ones. A slow desktop: ask the user to start Lume with LUME_TRACE=<file>, and read that file.

# state
`windows` lists every window, also minimized and on other desktops; the first is the front one. Places are in logical pixels, the same as pointer positions, with the origin at the top left of the first monitor. `state` with `about`: `monitors`, `usage` (processor, memory, disk, battery) or `settings` (with `filter`, by the name of the key; one key alone also shows its options).

# screen
`screenshot` takes `window` (works even if it is covered or minimized, with its menus), or `monitor` by name, or nothing for the monitor in use. `area` is [x, y, width, height] inside it, in logical pixels. `width` is that of the picture, 1000 by default; what is small needs `area`, not a larger width. The answer tells how to turn a place of the picture into a position.
The first picture of a view comes at once. The next ones of the same window and area wait until something new is there and still, for `seconds` (10; 0 only looks; up to 3600), and tell where it changed. Without a change there is no picture: the one you have is right. Carets, small sways and what is animated all the time do not count. A text inside an animation may be missed: give its `area`, or `sensitivity` high; use low where too much counts. `fresh: true` if you no longer have the last picture. To follow a game, one `screenshot` for each turn is enough.
`filters` tunes this for an application, when pictures come for what does not matter: `add` with a `window` and `area` or `cut` ([x, y, width, height] inside it), `mode` ignore. `mode` watch with `cut` gives a picture only when it appears, as a "You died" banner or a dialog: make the `cut` once while you see it, small and with details. Remove yours when the task changes; the user's stay.

# elements
`elements` reads a window as a screen reader does: reference, kind, name, text and state. `click` and `fill` with `window` and `name` find it themselves, and do nothing if several fit. With many, use `filter` (text) or `role` (part of the kind, such as "button"). References stay valid while the element exists; `click` and `fill` look again for its place first, and fail if it left. What an application does not tell (games, some Electron ones, the settings of Lume) needs `screenshot` and `pointer`. To pick from a list, use `choose`; where the application refuses it, click the list, look and click the item. Password fields are never read or filled.

# input
With `window`, an action happens in that window wherever it is, and the user keeps their pointer and keyboard. X11 windows (many games, Steam, Wine) need them for a moment: Lume waits until the user pauses, and gives them back; `focus: true` keeps such a window in front for many actions in a row. Positions of `pointer` with `window` are inside it, as in its pictures; without, on the desktop.
`text` writes any language, whatever the keyboard. New lines are the Return key, which may send a message. `keys` is for combinations, by name: ctrl, shift, alt and super, then a letter or a name such as Return, Tab, Escape, Delete, Left, F5. Copy and paste need `focus: true`. Shortcuts of the desktop work without a window.
In games, `pointer` `look` moves the mouse itself, which turns the camera: start with `by` [200, 0], take a picture to learn how far that turned, and scale. `keys` there are held while it moves (w to walk). `keys` with `hold` holds them: "w shift", `hold` 2. Both bring the window to the front.
`force: true` ignores the mouse and keyboard of the user while the action runs, and needs the permission Force input besides Input. Their shortcut that cuts assistants still works. In `batch`, put it on each step.

# windows
`open` waits up to 8 s for the window and tells its id. `window` with `move` takes [x, y, width, height] of the inside, without the title bar; monitors are in `state`. `close` is what the button of the window does: the application may ask to save. `set` changes one setting at once; those that could lock the user out ask them to confirm.

# commands
`run` starts `sh -c` in the user's home, and answers the output and the exit code. `admin` is the same as root. Unless the user allowed all of them, each one is a question on their screen (and `admin` wants the password): keep it short and clear, one purpose for each, and say in the chat why. When allowed, there is no question: be as careful as if there were. Over 120 s use `background: true`, up to an hour. `inject` loads a library inside a program: with `app` when it opens (LD_PRELOAD), with `window` in one that is open, which needs gdb. Browsers, password managers and Lume are refused, and games unless the user marked them as offline.

# together
`batch` with `lanes` runs lists of steps side by side: [[{"tool": "fill", ...}, {"tool": "click", ...}], [{"tool": "run", ...}]]. Each lane keeps its order, and one that fails stops alone. Actions in different applications really happen at the same time; in the same one, or in X11 windows, they take turns.
`background: true` on `run`, `admin`, `wait`, `screenshot` or `batch` answers at once with the number of a job. Go on with something else; `jobs` lists them, waits for the answer of one (or of the first that ends) and cancels. Each answer is told once. Jobs end when you disconnect. Good ones: a build, a download, a `wait` for a window, a `screenshot` that tells when a game changes.
