# Architecture

The main crate is a Wayland compositor built on Smithay that also draws the desktop, so there is no IPC between layers. Two small programs are crates of their own, so that their faults do not take the session down: `framegen/` ([frame generation](#frame-generation)) and `mcp/` ([assistants](#assistants)).

## Layers

| Folder | Responsibility | May use |
|---|---|---|
| `src/services/` | Data and system access, one file per concern: settings, D-Bus, system tools, installed apps, files | `services`, `core::wake` |
| `src/core/` | Compositor: backends, Wayland and XWayland protocols, windows, input, layout, rendering | `services`; `shell` to compose and route |
| `src/shell/` | Everything the user sees: panels, menu, settings window, lock screen, screenshot tool, popups, theme | `core`, `services` |

`src/main.rs` picks the backend: `winit` inside a graphical session, `tty` on hardware. On hardware the monitors are released (`core::tty::Hardware`) before the event loop is dropped, which closes the seat; otherwise the next compositor inherits their state. `src/cli.rs` reads the command line, `src/crash.rs` records crashes.

## State and rules

`Lume` (`src/state.rs`) is the composition root: Smithay handlers are implemented on it, and its data is grouped by owner: `globals` (protocol states), `windows`, `outputs` (monitors, pending mode change), `shell` (all UI state and the drawing cache) and `services`. Input, seat, space and session handles stay directly on `Lume`.

- `services` never imports `core`, `shell` or `state`, except `core::wake` to ask for a frame and two names (`appwindow::APP_ID`, `windows::DESKTOP`).
- A module extends `Lume` with its own `impl` block, in the layer that owns the behavior.
- New state goes into its owner's group.

`core` still calls `shell` (rendering composes its layers, input routes clicks to it). The compiler does not enforce the layer rules.

Windows of other desktops are unmapped and kept in `Windows::parked`. Tiling runs once per frame and moves windows only when the layout changes.

## When a frame is drawn

On request (`core/wake.rs`): input and every thread or event source that changes the screen call `wake`, and so must any new source of change. Client messages call `poke`: one frame is drawn, and more follow only if it differs. Work that finishes outside a client message (a released sync blocker, a background read) must call one of them. While frames keep changing they are drawn at the fastest monitor's refresh rate, otherwise every 500 ms (`core/pacing.rs`), which picks up timeouts and watched files. An animation that may start without one must keep calling it. Frame callbacks go out at most once per refresh of each monitor (`core/tty.rs`).

Moving parts of controls take their value from `shell/slides.rs`; painted surfaces include its `stamp` in their redraw key. Tray items and media players are followed through D-Bus signals (`services/signals.rs`).

D-Bus services are ordinary threads that enter `zbus::block_on` for each piece of bus work; between calls a helper thread of `zbus` serves the connection. Wait for channels outside `block_on`, since blocking inside it stops the connection, and never call it from a served interface method, where it panics.

Two things are released only when Lume asks, or memory grows with every window: textures (`release_textures`, once per frame) and activation tokens, which keep their surface alive (`expire_activation_tokens`).

## Slow work

Nothing slow runs on the compositor thread. The icon index, the wallpaper and the application list are built in threads while the previous ones stay in use; settings pages read the system through jobs, brightness uses a coalescing worker and screenshots are encoded in their own thread. Clients are flushed after every dispatch, not once per frame. The clock runs `date` only when what it shows changes. The settings window is painted there, since fonts and icons are shared with the shell, but a thread converts the picture and hands it over (`core/appwindow.rs`). Positions given to `Slides` are relative to their control: one relative to the window moves with every resize and repaints the page in each frame.

## Rendering

- Screenshots are taken by the compositor: the scene without the pointer is drawn offscreen and read back (`core::render::capture`), so no client gets the screen. A delayed capture waits in `Screenshot::Requested`; the request is taken before drawing, so the countdown is not in the picture.
- Glass samples a quarter-size copy of the scene, blurred in two passes (`core/blur.frag`) only when it changes; `core/glass.frag` reads it once per pixel. It is made after the shell layers, and only if one of them asked for glass, so a full-screen window costs no blur. Only the changed areas are blurred again, and each pane reports as damaged just what changed behind it. Offscreen textures repeat by default, so both shaders clamp their sampling.
- Buffers are not used before the client's GPU work on them is done (`core/handlers.rs`, `new_surface`): otherwise Lume's frame would wait for it, and every window with it.
- Transitions (`core/render.rs`: window effects, panel slide, overview, fade of closed menus in `Sheets`) change only what is drawn; input uses the final state.
- `core/corners.rs` rounds a window's own surface and averages it when shown small. Popups are drawn apart, so never cut; turned buffers are left as they are.
- Built-in wallpapers are painted by `shell/paper.rs` in a thread. The light theme shows the dawn until a wallpaper is picked.
- Painted art is cached by key; a full cache drops what was used longest ago.

## Monitors

One scene (`core::render::elements`) is shifted by each monitor's position: shell layers use global coordinates. Glass backdrop, wallpaper, veils and lock screen are per monitor. Work area, snapping, maximizing and tiling use the window's monitor, or the pointer's when a window is dropped. What is not tied to a window (notifications, confirmations, overview, screenshot tool) opens on the pointer's monitor (`active_screen`) and stays there.

## Subsystems

- **Keys:** Lume's commands and each application's shortcut (user's choice, else `X-KDE-Shortcuts`) are resolved in `services/shortcuts.rs`; `core/input.rs` asks on each press that could be one. A key whose press Lume takes does not send its release either, and a shortcut that leaves the focus in place removes it while its modifiers are held (`input::Taken`).
- **Global shortcuts:** `services/global_shortcuts.rs` is the portal backend, on the same connection as screen sharing. Applications name actions, only the user assigns keys (`global-shortcut-<app>/<id>` settings). Lume's commands and launch shortcuts win; a held action is released on key release or when leaving for a console.
- **X11 windows:** `core/xwayland.rs`. Smithay follows state requests but not the `_NET_WM_STATE` a window has before it opens; `core/x11_state.rs` reads it on its own connection and thread, and the compositor waits 50 ms at most. Override-redirect windows (menus, overlays) stay above the others, never take the focus, and hide the panels when they cover a monitor. A managed window with `GAMESCOPE_EXTERNAL_OVERLAY` is an overlay (`is_overlay`): on top, on every desktop and in no list of windows. A window that grabs the keyboard keeps it until the focus changes (`end_x11_grab`). Smithay comes from `vendor/`, with a patch (`vendor/README.md`).
- **Built-in applications:** Settings and Screenshot are entries `services/apps.rs` adds to the list; `shell/menu.rs` launches them without a process.
- **Assistant pictures:** `core/shots.rs` waits, `core/changes.rs` decides what is new, `core/filtering.rs` applies the filters of an application first (`services/filters.rs`).
- **Screen sharing:** `services/screencast.rs` is the portal backend (D-Bus thread) and only queues events; `shell/share.rs` renders each session offscreen on the compositor thread when it differs from the last frame sent; `services/cast_stream.rs` runs one PipeWire loop per session. The indicator is added after the capture. Rules: [SCREEN_SHARING.md](SCREEN_SHARING.md).
- **Text and scale:** `shell/font.rs` shapes with `cosmic-text`; the two interface faces load at startup, other fonts in a thread. Art is painted in physical pixels: `shell::theme::Canvas` takes logical coordinates and a `Sprite` carries its logical size. The Settings window tells its size through `wp_viewport`.
- **Translation:** `i18n.rs` embeds `po/` and parses a file only when used. Text is translated where drawn and measured, so the code keeps English; `Canvas::raw` draws what is not Lume's. See [TRANSLATING.md](TRANSLATING.md).
- **Notifications:** `services/notify.rs` serves `org.freedesktop.Notifications` and bounds what a sender can do (text lengths, three buttons, image size, history).
- **Games and sandboxes:** `core/input_protocols.rs`: a locked or confined pointer holds only while the client has the pointer and the shell is not in the way; a visible window inhibiting idle stops screen off, lock and suspend. Security-context clients do not see input method or data control globals. Presentation feedback and explicit sync exist only on hardware.
- **Night light:** scales the monitor's gamma tables with its color profile (`core/tty.rs`, `services/color.rs`); without tables, and nested, an orange layer. Brightness without a backlight works the same way, with a dark layer.
- **Application crashes:** `services/crashes.rs` follows the coredump entries of the journal (`journalctl`, stopped by a shell when Lume's end of its standard input closes).
- **Crashes:** Lume's own panics and fatal errors go, with backtrace, to stderr and `~/.local/state/lume/crash.log`; the process ends and the login screen returns. The `dist` profile keeps function names for this.
- **Pointer:** clients set `Lume::cursor`, which the shell only resets when lock or screenshot take over. `shell/pointer.rs` picks the shell's cursor each frame in click order, so a new clickable layer adds its `*_cursor` there. Code that starts a visible program calls `expect_app`, which also marks its dock icon, or `expect_window` if it does not know the application.
- **Lock and suspend:** `services/logind.rs` follows `Lock` and `PrepareForSleep` (`Unlock` is ignored: only the password unlocks) and holds a `delay` inhibitor until every monitor shows the lock screen. Screen off disables the outputs and stops frames until input.
- **Unlocking:** `shell/lock.rs` checks the password with `unix_chkpwd`; signing in belongs to the system's login screen. `services/attempts.rs` persists failures per user in `$XDG_STATE_HOME/lume/attempts`; only rejected passwords count. It slows someone at a locked screen, not the account owner, who can delete the file; consoles and SSH follow PAM. Profile pictures go through AccountsService (`services/face.rs`).
- **Closing:** `core/farewell.rs` keeps the last picture of a window that closes, to fade it.
- **Do not disturb and voice:** `services/disturb.rs` holds its timer and daily times; `services/voice.rs` measures the microphone only while an application records.
- **Desktop icons and clipboard:** places are grid cells saved by file name (`desktop-positions`). Deleting uses `gio trash`. The clipboard holds bytes, so it can offer `image/png`; history images are decoded off the compositor thread, with limits.
- **Sound:** `services/audio.rs` keeps the only copy of the state, applies a change to it first, then a worker runs `pactl` and reads back; `pactl subscribe` brings external changes. A reading that lacks a change asked before or during it is dropped, or a dragged slider would jump back. Names from other programs are stripped and truncated.
- **Auto inject:** `services/autoinject.rs` keeps the list and the checked copies, both root's and changed only by `dist/development` (`library*` verbs); `launching::command` puts `LD_PRELOAD` in for whatever Lume or a published desktop file opens, not for programs started from a terminal. A command typed in "Startup" gets the libraries of the application it opens (`launching::same_application`). `gate/lume-gate.c`, first in `LD_PRELOAD`, takes the variable out of the application's environment and puts it back only for what is still the application (itself, its folder, wrapper scripts), so what it runs does not inherit the libraries; `tests/gate.rs` states the rules. The refusals are the assistants' (`Lume::injection_refusal`), checked again at each launch. The package's own libraries (`assets/libraries`, installed to `/usr/lib/lume/libraries`) load without the switch and are only listed.
- **Launching:** applications start with `systemd-run --user --scope` in `app.slice` (`Lume::app_command`), so task managers list them apart from the session. `services/launching.rs` adds the user's arguments and publishes desktop files with them.
- **Priority and cleanup:** `services/priority.rs` sets `CPUWeight` on those scopes by what has a window (`core/priority.rs`); `services/cleanup.rs` removes only known leftovers in `/tmp`, owned by the user, a day old and used by no process.
- **Capabilities:** `main` drops what the login grants (`CAP_WAKE_ALARM`) before any thread: applications would inherit it, and then sandboxed image loaders refuse to start and portals cannot identify them.
- **Application appearance:** `services/appearance.rs` (not nested) writes Lume's colors over the Breeze groups of `kdeglobals`, the GTK 3/4 dark preference and `color-scheme` (`dist/lume-portals.conf`); children get `QT_QPA_PLATFORMTHEME=kde` if installed. Overwritten values are kept in `~/.config/lume/before` and restored by `lume --restore-appearance`, run by the session-end watcher (`core/startup.rs`), a separate process that also sees a crash. Konsole keeps its colors; the package installs `Lume Night`, `Lume Dawn` and `Lume Beacon` schemes. It also asks GTK and Chromium title bars for the minimize, maximize and close buttons.
- **Settings window:** `core/appwindow.rs` is an in-process Wayland client owning the "Settings" toplevel; `shell/settings_window.rs` paints it. Choices are staged in `Prefs::staged` and apply only on Apply (applying each slider step froze the session). `shell/confirm.rs` reverts risky changes (screen, keyboard, pointer, shortcuts) unless confirmed within 10 seconds.
- **File dialogs:** `services/picker.rs` runs `kdialog` in a thread. Portal applications get the KDE dialog; GTK applications with their own keep it.

## Frame generation

`framegen/` is installed as `lume-framegen` beside `lume`: see its [README](../framegen/README.md). `core/framegen/` starts it with one end of a socket as standard input while a marked application covers a monitor, and closing the socket ends it. Both sides compile the same `framegen/src/protocol.rs`.

- Lume allocates the memory of the frames (dmabuf, in a layout both drivers accept) and draws the window into it as soon as it commits, not at the next refresh, so arrival times are true.
- `timeline.rs` holds real frames back for as long as making the ones before takes, and picks one picture per refresh. It has no graphics in it and is tested by playing a simulated game.
- A queue makes every frame due later, so a late one still arrives in time, and takes one more place in memory for real and for generated frames. Changing it starts another session.
- `stats.rs` counts and sends a line a second to a thread, which writes the log; when the disk is slow, lines are lost instead of time.
- How many frames fit is decided by the time the card says it worked, not by how long the answer took: that includes the wait for the game. At least one is always asked for, because without asking nothing is measured.
- Another game or monitor starts another process; other settings go to the running one (`Tune`), and until it answers the game's own frames are shown.
- Invariants: the compositor never waits for the generator; a frame on the screen, queued or in use by the card is not written to; a late frame is dropped; any failure shows the game's own frames.
- Delay of the controls comes first. The game is never held after it finished a frame: when it draws more than is used, the extra frames are left out. The picture is put together 7 ms before the refresh, not right after the one before.
- The limit of the game delays its frame callbacks; a game that ignores them is not limited. `hold.rs` is the other way, off by default: buffers are given back one per turn.
- Without VSync each frame is an asynchronous page flip. The driver refuses one that also moves the pointer, and that one waits for the refresh; the log tells how many.

## Updates

`services/updates.rs` runs `zzzyra-update` (Zzzyra repository) or, where there is none, `dist/lume-update`, which takes the same commands and checks Lume's release against `dist/lume-release.gpg` (the Zzzyra release key). Lume never touches packages itself: `--check` as the user, `--start` and `--automatic` through `pkexec`. The work is done by system services, so closing Lume cannot stop pacman half way. They write a percentage under `/run` and the result under `/var/lib`, which Lume reads.

## Assistants

An assistant's program starts `lume-mcp` (`mcp/`). It talks to Lume through a socket, a line of JSON for each request. Threads read the socket and `core::development` decides each request on the compositor thread, where the windows are; what is slow (logs, elements, commands, pictures being shrunk) answers from a thread. Actions in the window in front are steps, some for each frame, through the same path as the devices; Wayland windows behind get events of their own (`core/ghost.rs`), and X11 ones borrow the focus (`core/loan.rs`). The events of real devices enter through `Lume::user_input` (`core/held.rs`), which stops the assistant or, during a loan and for an action with priority, keeps the keys for later. Rules and files: [ASSISTANTS.md](ASSISTANTS.md).

## Finding what is slow

`LUME_TRACE=<file>` writes a line per second, and one per frame over 12 ms, with the time of each step of a frame, the memory and the use of the graphics card (`core/trace.rs`).
