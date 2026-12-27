# Changelog

## Unreleased

## 0.1.0 Beta 8 (2026-12-27)

- Dock icons breathe while their application opens. Right click works on all of them: open or new window, close one or all windows, unpin.
- A panel that hides stays while a menu, popup or window preview it opened is on screen.
- The clipboard history and the notifications scroll.
- The dock's own items have tooltips.
- Ctrl+Alt+Up maximizes a window that holds half of the screen.
- Fixed: GPU Screen Recorder's overlay opened small, over black, and left no window with the keyboard. X11 overlays now cover the panels and stay on top, out of the dock, Alt+Tab and Super+D.
- Fixed: a click on a menu of an X11 application took the keyboard from it, and the menu could end up behind windows.
- Fixed: X11 windows could be resized beyond their limits, showed no focus mark in the dock, and had an icon apart from the Wayland windows of the same application.
- Fixed: panels vanished with animations off.
- Fixed: passing by the edge of the screen brought a hidden panel under the click. It now waits for the pointer to rest there.
- Fixed: the pointer was missing from the shared screen in applications that do not say how they want it, as browsers do.
- Fixed: a question to share the screen stayed after its application cancelled it.
- Fixed: the question to share the screen could name the wrong application when the one asking gave no name.
- Fixed: with several monitors, a full-screen window hid the panels of all of them, full screen ignored the monitor an application chose, and context menus opened on the first.
- Fixed: a window closing took the context menu open elsewhere with it, and menus that change size could leave the screen.
- Fixed: a window sent to the left half could be shorter than one sent to the right.
- Fixed: the file chooser opened behind the launcher editor.
- Fixed: names of desktop icons were hard to read in the light theme.
- Fixed: without gamma tables, the lock screen ignored the brightness and the night light.
- Fixed: texts left in English, and the application font size described as if it changed Lume.
- New widgets and the last row of the overview are centred.

## 0.1.0 Beta 7 (2026-12-27)

- Super+D shows the desktop and, pressed again, brings the windows back.
- Fixed: applications of a Flatpak installed during the session were missing from the menu until the next login.
- Fixed: X11 windows that ask for full screen or to be maximized just before they open, such as GPU Screen Recorder, opened small.

## 0.1.0 Beta 6 (2026-12-27)

- Security: an unusual D-Bus message from another program could cut Lume off from notifications, the tray and the portals (RUSTSEC-2026-0724).
- Fixed: the question to share the screen stayed after its application left, and accepting it shared with nobody.
- Fixed: a notification closed by its application stayed on the screen.
- Fixed: a tray item that refuses the left click now opens its menu.
- Fixed: Settings did not show that a profile picture is set, so it could not be removed.
- Fixed: a volume slider jumped back while it was dragged.

## 0.1.0 Beta 5 (2026-12-27)

- Alt+Tab shows the contents of each window, with its icon and title.
- A shortcut of Lume or of an application no longer reaches the focused window: it loses the keyboard until Ctrl, Alt or Super are released, so releasing Alt does not open its menu bar.
- A notification tells when one of your programs crashes.
- Brightness on monitors without a backlight, from 25% to 100%. It starts at 75%.
- Panel items offer to move, remove and edit only in edit mode.
- The loading screen leaves as soon as the wallpaper is ready, and several monitors make less work.
- A screenshot can be marked before it is copied or saved: pen, arrow, box, text and blur.
- Applications can have global shortcuts, such as push-to-talk, with keys chosen in Settings > Shortcuts.
- Fixed: screenshots and copied images were missing from the clipboard history.
- Fixed: text taken from the history or copied in Lume was not offered to X11 applications.
- The clipboard icon shows only when the history has something.
- While a microphone is in use, a tray icon mutes and unmutes all microphones.

## 0.1.0 Beta, up to Beta 4 (2026-12-27)

### Added

- Fixed: after switching back from a text console, parts of the screen could stay with the console on them.
- Fixed: the bell stayed lit after the notifications were read or removed.
- A welcome dialog about the system in the first session.
- Fixed: System Monitor did not list the applications opened from Lume.
- A hidden panel leaves when the pointer slides away from it along the edge.
- Fixed: Settings painted the wallpaper and theme previews again on every pointer movement.
- The menu button's context menu switches list and grid and opens the menu settings.
- Fixed: high processor use while moving the pointer over a long settings page.
- Fixed: applications that draw their own title bar showed only the close button.
- Clipboard entries and notifications can be removed one by one, and one-line clipboard entries can be edited.
- The clock widget can show only the time or only the date.
- Application menu settings: size, list or grid, at the button or centered, and a mark on new applications.
- Neutral gray surfaces instead of petrol blue, stronger dividing lines, and application and tray icons in color again.
- Fixed: typing with the menu open went to the Settings window, and fields took text without having the focus.
- Fixed: a maximized window stretched floating panels to the whole screen edge.
- Fixed: the menu button of a dock was taller than the icons beside it.
- Fixed: System Monitor reported missing sensors (`networkmanager-qt` is now installed with Lume).
- Fixed: applications set to start with the session were listed turned off.
- Faster drawing: the blur is made only when something is shown over it, only where something changed, panels cost less with many windows, idle messages from programs no longer redraw the screen continuously, and frames follow the monitor's refresh rate instead of 60 Hz.
- Fixed: the glass at the edge of the screen picked up colors from the opposite edge.
- The panel's Files, System monitor and terminal items use the application's own icon, as the menu does.
- One System tray panel item, with a popup to turn each system icon on or off.
- Fixed: a window opening maximized with its own title bar left a gap at the top.
- Add widgets is grouped by category.
- Switches and selectors are animated.
- Screenshot toolbar with icons and dividers.
- Startup shows application icons and keeps the system's entries and services under Advanced.
- Applications' default shortcuts work, and each application's shortcut can be changed in Settings > Shortcuts.
- Screenshot is listed as an application, with settings for saving, copying and a delay with countdown.
- The Super key opens the menu of the bottom panel.
- The pointer becomes a hand over what can be clicked, a text cursor over text fields and a loading pointer while an application opens. Animated cursors play.
- Screen sharing of a monitor, a region or a single window through the desktop portal, approved by the user each time.
- Up to three notification cards on screen.
- Interface in Portuguese, Spanish, French and German, following the chosen language.
- Alt+Tab switcher with the desktop's windows, minimized ones included.
- Brightness, play, pause, next and previous keys; low battery warning.
- Shadows under floating windows; new windows centred on the pointer's monitor and dialogs over their parent.
- Lock on suspend, lock on logind request, administrator password dialogs, confirmation before leaving the session.
- Text shaping for any script and emoji; sharp drawing at fractional scales.
- Notification actions, icons and urgency.
- Pointer lock and relative motion, idle inhibit and notification, text input and input method, security context, presentation time, explicit sync.
- `--help`, `--version`, crash log, CI.
- With motion on, a dark screen with the lamp covers the start of the session while the colors are applied.

### Removed

- Lume's own greetd login screen and its settings page: the system's login screen is used.

### Changed

- Screenshots go to a folder, with a file name, in the interface language.
- The menu button shows a waning moon.
- Super+L leaves to the login screen, after a confirmation, instead of locking.
- New look: petrol surfaces, own system icons, rounded windows, and a redrawn overview, settings window, lock screen and wallpapers, with a dawn for the light theme.
- KDE applications use Lume's colors instead of Breeze's; Lume color schemes are offered to Konsole.
- Slow work runs outside the compositor thread.
- Frames are drawn on demand; the idle desktop wakes about 3 times a second instead of 67.
- Every monitor is usable by panels, windows and the lock screen.
- The overview, screenshot tool, notification popups and confirmation dialogs open on the pointer's monitor.
- Settings shows every page in a low window.
- The night light uses the monitor's gamma tables where it has them.
- App search looks at generic names and keywords and ranks the results.
- Startup entries honour `OnlyShowIn`, `NotShowIn`, `Hidden` and `TryExec`.

### Fixed

- Closing menus no longer appear in a screenshot.
- The count of attempts left on the lock screen is translated.
- After a system update that breaks Lume's libraries, pacman says so.
- The overview's desktop cards show the windows of every monitor.
- Long translations in confirmation dialogs wrap instead of being cut.
- The caret and selection in text fields follow right-to-left text.
- Leaving the session stops its portals and removes the variables it exported, so the next desktop can open applications. This also happens if Lume crashes or is killed.
- Leaving Lume gives the other desktops their KDE colors and GTK preference back.
- Memory no longer grows with each window closed or resized.
- Programs use the KDE wallet, as in Plasma, so logins saved there are no longer lost in Lume; the wallet is unlocked with the login password where the login screen supports it.
- Cursor themes in the home directory load.
- Settings offers installed terminals only and says when `nmcli` or `bluetoothctl` is missing.
