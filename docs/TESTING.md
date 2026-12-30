# Testing

## Build and test

```bash
cargo fmt --check
cargo build --locked
cargo test --locked
cargo clippy --all-targets --locked -- -D warnings
```

CI (`.github/workflows/ci.yml`) runs these and `cargo audit` on Arch, for `framegen/` and `mcp/` too.

## Running

How to run it is in the [README](../README.md#build-and-run). The direct session and screen sharing need a virtual machine or a spare computer.

The package uses the `dist` profile: a smaller binary with function names for crash reports, about four times slower to build than `release`.

## Screen sharing

In a virtual machine, install `dist/lume.portal` and `dist/lume-portals.conf` under `/usr/share/xdg-desktop-portal` (the portal file goes in `portals/`) and request a stream with any portal client. Check: Enter does not approve; Esc and the 30 s timeout refuse; frames follow changes and none arrive while the screen is idle or locked; Stop, and changing the scale, end the session. Then share a covered window: only it is sent, it updates while minimized, the pointer is placed right after maximizing, and closing it ends the session. Share a part of the screen: only that part arrives, with the pointer in place. Quit the client, or cancel its request, while asked: the question closes.

## Notifications

Send four: three cards stay, and closing one, by hand or by its application, leaves the others.

## X11

With GPU Screen Recorder (it needs a GPU; without one, a fake `gpu-screen-recorder` that answers `--info` opens its interface): the overlay is full screen and transparent, hides the panels, stays out of Alt+Tab, and closing it gives the keyboard back to the window. A click in the context menu of an X11 application works and the application keeps the keyboard.

## On a real computer

Nothing here can be tested in a virtual machine. Install the package, log in from the login screen and check, on each machine:

| Area | Check |
|---|---|
| Intel, AMD, NVIDIA graphics (one run each) | Session starts; a video plays; a game or `vkcube` runs; full screen and back; screenshot; crash log stays empty (`~/.local/state/lume/crash.log`) |
| Night light | On, the screen turns warm and screenshots stay neutral; off, colours return; still right after suspend and after switching virtual terminals |
| Color profile | Selected per monitor on a calibrated screen, with and without the night light |
| Monitors | Plug and unplug while running; scale 150%; windows and panels on the second one |
| Laptop lid and suspend | Closing the lid suspends; it comes back locked |
| Brightness and media keys, battery | Keys change brightness and control a real player; battery status updates; warning at 15% and 5% |
| Wi-Fi | List, connect with a password, turn off and on |
| Bluetooth | Search, pair, connect, forget |
| Sound | Output and input choice, volume keys, microphone mute, headphones plugged in |
| Calls | In a browser and a chat application, the microphone icon appears with the call, mutes it and leaves after it |
| Shortcuts and switching | With an Electron application focused, a shortcut and Alt+Tab do not open its menu; windows that are minimized, from X11 or many at once show in Alt+Tab; an image copied in a browser enters the history and pastes |
| Screen sharing | A browser and Discord show the pointer |
| Games and input | Mouse stays locked in a game (native and XWayland); an input method such as fcitx5 types |
| Frame generation | A marked game in full screen: it starts with only the counter; with the shortcut the counter shows the multiplied frames, and after turning it off the real ones; options changed while the game is open; adaptive to 240 with VSync off; the three quality modes; a queue of 2, which restarts it for a moment; a scene cut without a mix of both places; `~/.local/state/lume/framegen.log` gets a line a second; compare the delay of the controls with "Less delay" on and off; `pkill lume-framegen` during the game leaves it running, with a notice |
| Assistants | From Claude Code: open an application, read its elements, fill a field and type with accents, in Qt, GTK, Electron and X11 applications, at 100% and 125%; move the mouse and type in the middle, with and without Assistant first, also holding Shift; click a button by name with the pointer elsewhere, in GTK 4 too and followed by a key; check the picture that comes with an action, in front and behind, and one that changes nothing; an Electron application started with `--force-renderer-accessibility`; wait at low sensitivity while hovering; a password window opens in the middle; Ctrl+Alt+Escape. Type in one window while it fills others that are covered, minimized and of X11. A `screenshot` that waits in a real game: idle movement does not count, a new number does; `look` turns the camera and `hold` walks; filters ignore and wait for what they should; a `wait` of over half an hour is not cut by the assistant's program and its answer wakes it. Injection into a game is refused until it is listed as offline. Administrator allowed: a command without a password, and Ask again in the next session |
| Heavy game | The pointer and panels stay smooth, and the system is normal again soon after it closes |

The exchange of frames with the generator has a test that needs a graphics card, not a session:

```bash
(cd framegen && cargo build --release)
LUME_FRAMEGEN=$PWD/framegen/target/release/lume-framegen cargo test a_frame_goes -- --ignored
```
