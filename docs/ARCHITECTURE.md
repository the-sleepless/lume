# Architecture

One binary crate: a Wayland compositor built on Smithay that also draws the desktop, so there is no IPC between layers.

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

`core` still calls `shell` (rendering composes its layers, input routes clicks to it). The compiler does not enforce the layer rules; separate crates would, once that coupling is gone.

Windows of other desktops are unmapped and kept in `Windows::parked`. Tiling runs once per frame and moves windows only when the layout changes.

## When a frame is drawn

On request (`core/wake.rs`): input and every thread or event source that changes the screen call `wake`. Client messages call `poke`: one frame is drawn, and more follow only if it differs. Work that finishes outside a client message (a released sync blocker, a background read) must call one of them. While frames keep changing they are drawn at the fastest monitor's refresh rate, otherwise every 500 ms (`core/pacing.rs`), which picks up timeouts and watched files. A new source of change must call `wake`, and an animation that may start without one must keep calling it. Frame callbacks go out at most once per refresh of each monitor (`core/tty.rs`). Moving parts of controls take their value from `shell/slides.rs`; painted surfaces include its `stamp` in their redraw key. Tray items and media players are followed through D-Bus signals (`services/signals.rs`).

D-Bus services are ordinary threads that enter `zbus::block_on` for each piece of bus work; between calls a helper thread of `zbus` serves the connection. Wait for channels outside `block_on`, since blocking inside it stops the connection, and never call it from a served interface method, where it panics.

Two things are released only when Lume asks, or memory grows with every window: textures (`release_textures`, once per frame) and activation tokens, which keep their surface alive (`expire_activation_tokens`).

## Slow work

Nothing slow runs on the compositor thread. The icon index, the wallpaper and the application list are built in threads while the previous ones stay in use; settings pages read the system through jobs, brightness uses a coalescing worker and screenshots are encoded in their own thread. Clients are flushed after every dispatch, not once per frame. The clock runs `date` only when what it shows changes.

## Rendering

- Screenshots are taken by the compositor: the scene without the pointer is drawn offscreen and read back (`core::render::capture`), so no client gets the screen. A delayed capture waits in `Screenshot::Requested`; the request is taken before drawing, so the countdown is not in the picture.
- Glass samples a quarter-size copy of the scene, blurred in two passes (`core/blur.frag`) only when it changes; `core/glass.frag` reads it once per pixel. It is made after the shell layers, and only if one of them asked for glass, so a full-screen window costs no blur. Only the changed areas are blurred again, and each pane reports as damaged just what changed behind it. Offscreen textures repeat by default, so both shaders clamp their sampling.
- Transitions (`core/render.rs`: window effects, panel slide, overview, fade of closed menus in `Sheets`) change only what is drawn; input uses the final state.
- `core/corners.rs` rounds a window's own surface and averages it when shown small. Popups are drawn apart, so never cut; turned buffers are left as they are.
- Built-in wallpapers are painted by `shell/paper.rs` in a thread. The light theme shows the dawn until a wallpaper is picked.
- Painted art is cached by key; a full cache drops what was used longest ago.

## Monitors

One scene (`core::render::elements`) is shifted by each monitor's position: shell layers use global coordinates. Each monitor has its own glass backdrop; wallpaper, veils and lock screen are local to it. Work area, snapping, maximizing and tiling use the window's monitor, or the pointer's when a window is dropped. What is not tied to a window (notifications, confirmations, overview, screenshot tool) opens on the pointer's monitor (`active_screen`) and stays there.

## Subsystems

- **Keys:** Lume's commands and each application's shortcut (user's choice, else `X-KDE-Shortcuts`) are resolved in `services/shortcuts.rs`; `core/input.rs` asks on each press that could be one. A key whose press Lume takes does not send its release either, and a shortcut that leaves the focus in place removes it while its modifiers are held (`input::Taken`).
- **Global shortcuts:** `services/global_shortcuts.rs` is the portal backend, on the same connection as screen sharing. Applications name actions, only the user assigns keys (`global-shortcut-<app>/<id>` settings). Lume's commands and launch shortcuts win; a held action is released on key release or when leaving for a console.
- **X11 windows:** `core/xwayland.rs`. Smithay follows state requests but not the `_NET_WM_STATE` a window has before it opens; `core/x11_state.rs` reads it on its own connection and thread, and the compositor waits 50 ms at most. Override-redirect windows (menus, overlays) stay above the others, never take the focus, and hide the panels when they cover a monitor. A managed window with `GAMESCOPE_EXTERNAL_OVERLAY` is an overlay (`is_overlay`): on top, on every desktop and in no list of windows. A window that grabs the keyboard keeps it until the focus changes (`end_x11_grab`). Smithay comes from `vendor/`, with a patch for transparent windows (`vendor/README.md`).
- **Built-in applications:** Settings and Screenshot are entries `services/apps.rs` adds to the list; `shell/menu.rs` launches them without a process.
- **Screen sharing:** `services/screencast.rs` is the portal backend (D-Bus thread) and only queues events; `shell/share.rs` renders each session offscreen on the compositor thread when it differs from the last frame sent; `services/cast_stream.rs` runs one PipeWire loop per session. A window session renders only that window. Invariants: no frame while locked; the indicator is added after the capture; the approved monitor stays unchanged, or the window alive, or the session closes; a question whose application left or cancelled it is withdrawn. No capture protocol exists for clients to bind. See [SCREEN_SHARING.md](SCREEN_SHARING.md).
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
- **Desktop icons and clipboard:** places are grid cells saved by file name (`desktop-positions`). Deleting uses `gio trash`. The clipboard holds bytes, so it can offer `image/png`; history images are decoded off the compositor thread, with limits.
- **Sound:** `services/audio.rs` keeps the only copy of the state, applies a change to it first, then a worker runs `pactl` and reads back; `pactl subscribe` brings external changes. A reading that lacks a change asked before or during it is dropped, or a dragged slider would jump back. Names from other programs are stripped and truncated.
- **Launching:** applications start with `systemd-run --user --scope` in `app.slice` (`Lume::app_command`), so task managers list them apart from the session.
- **Application appearance:** `services/appearance.rs` (not nested) writes Lume's colors over the Breeze groups of `kdeglobals`, the GTK 3/4 dark preference and `color-scheme` (`dist/lume-portals.conf`); children get `QT_QPA_PLATFORMTHEME=kde` if installed. Overwritten values are kept in `~/.config/lume/before` and restored by `lume --restore-appearance`, run by the session-end watcher (`core/startup.rs`), a separate process that also sees a crash. Konsole keeps its colors; the package installs `Lume Night` and `Lume Dawn` schemes. It also asks GTK and Chromium title bars for the minimize, maximize and close buttons.
- **Settings window:** `core/appwindow.rs` is an in-process Wayland client owning the "Settings" toplevel; `shell/settings_window.rs` paints it. Choices are staged in `Prefs::staged` and apply only on Apply (applying each slider step froze the session). `shell/confirm.rs` reverts risky changes (screen, keyboard, pointer, shortcuts) unless confirmed within 10 seconds.
- **File dialogs:** `services/picker.rs` runs `kdialog` in a thread. Portal applications get the KDE dialog; GTK applications with their own keep it.
