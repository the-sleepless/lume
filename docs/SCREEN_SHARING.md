# Screen sharing

Applications ask `xdg-desktop-portal` (`org.freedesktop.portal.ScreenCast`), and Lume is its backend. There is no Wayland capture protocol, so no client can capture the screen on its own.

## Flow

| Step | Where |
|---|---|
| The portal calls `CreateSession`, `SelectSources`, `Start` | `services/screencast.rs` |
| The compositor asks the user | `shell/confirm.rs` |
| Frames are rendered and passed to PipeWire | `shell/share.rs`, `services/cast_stream.rs` |

## Guarantees

- The backend answers only the owner of `org.freedesktop.portal.Desktop`.
- Every session is approved with a click. Enter does not approve, Esc refuses, and the request expires after 30 seconds. Nothing is remembered. The question, or the area selection, closes if the application leaves or cancels it.
- While a session runs, a "Sharing this screen" indicator with a Stop button is drawn on the monitor. It is not part of the frames.
- Nothing is sent while the screen is locked.
- A session covers one monitor, a region of one or a window. When the application accepts windows, the dialog also lists the windows of the current desktop: up to 20, fewer on a small screen. With several monitors each one is listed. Nothing is preselected.
- "Part of this screen" opens the same area selection as the screenshot tool; Escape or Cancel refuses. Choosing it counts against the time the application is given to wait for an answer.
- A monitor session ends if that monitor is disconnected, moved, rotated or changes resolution or scale. A window session ends when the window closes.
- A shared window is sent alone, without what covers it, and keeps updating while minimized or on another desktop.
- The pointer is drawn into the frames unless the application asks to hide it. An application that names no mode gets it too, against the letter of the portal: Chromium names none when the one it wants (metadata) is not offered.

## Limits

- A region is taken from the monitor under the pointer and keeps its place and size; it does not follow a window.
- The window's frame and title bar drawn by Lume are not part of the picture.
- The stream keeps the size the window had when approved; a larger window is scaled down, a smaller one leaves a margin.
- The dialog names sandboxed applications. For others the portal sends no name and the dialog says "An application".
- As with other Wayland desktops, while a session runs any unsandboxed process of the same user can read the PipeWire stream.
- The stream is `Video/Source`, so some programs may also list it among cameras.
- Frames are copied through memory (no DMA-BUF), at most 30 a second, only when something changed.

## Files

`dist/lume.portal` registers the backend and `dist/lume-portals.conf` selects it.
