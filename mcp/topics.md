# screen
`screenshot` of a `window` (also covered or minimized), a `monitor` by name, or nothing. `area` [x, y, width, height] for small things, not a larger `width`. The first comes at once; the next ones wait for a real change (`seconds`, 10 by default, any length such as 5m or 2h) and say where. No picture means no change. `sensitivity` high for text inside animations, low to ignore tints. `fresh: true` if you lost the last one. `filters` ignores areas that change for nothing, or waits for a picture (`watch` with `cut`).

# watch
`wait` with `element` (or `window` + `name`, `role`) answers when what is inside changes, with `+` lines that appeared and `-` lines that left. Watch the smallest element that holds what matters, such as the message list, found with `elements` and `role` list. It compares with what your last wait on it saw, so nothing is lost between calls. `text` reports only once something new has it. Without `seconds` the call waits until it happens: for automation, call once and act on the answer. `background: true` only to do other things meanwhile, with `jobs` for the answer. Only what is on screen counts: keep a chat scrolled to its end. Electron and Chromium tell elements only if the user turned it on in Settings > Opening apps.

# input
With `window` the user keeps pointer and keyboard. X11 windows (many games, Steam, Wine) borrow them for a moment. `text` types any language; Return may send a message. `keys` names: ctrl, shift, alt, super, Return, Tab, Escape, Delete, F5. Copy and paste need `focus: true`. `click` acts on buttons and links by itself; if nothing happens, `pointer` at its place. Passwords are never read or filled. Games: `pointer` `look` turns the camera ([right, down], try [200, 0] first), `keys` with `hold` keeps keys down.

# windows
`open` waits for the window and gives its id. `window` moves [x, y, width, height], closes (the app may ask to save) and more. `state` gives monitors, usage or settings; `set` changes one. Places are logical pixels.

# commands
`run` is `sh -c` in the home, `admin` as root. Each may ask the user (`admin` with password): short, one purpose, say why. Over 120 s: `background: true`. `inject` only when the user asked for it.

# logs
`logs`: lume, system, crashes, lume-crashes, assistants. Always `filter` or few `lines`.
