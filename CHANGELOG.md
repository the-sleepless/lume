# Changelog

## 0.1.0 Beta 15 (2027-01-02)

- New default look, Beacon: black, greys and white with square lines, dark and light. The previous one stays as Graphite, in Settings > Appearance.
- The default panel holds the menu, Settings, Files and Konsole, and moves out of the way of windows.
- Settings > Auto inject loads a library of yours into an application every time it opens.
- Security: zbus 6.12 fixes two ways for another program on D-Bus to hang or cut off Lume (RUSTSEC-2026-0740 and 0752).
- Fixed: widgets added with a click covered each other, and Ctrl shortcuts typed their letter in the note widget.
- Fixed: tray menus showed no mark on checked entries, and doubled underscores lost one.
- Fixed: the administrator password window could hide behind the window that asked for it, and the next request failed.
- Fixed: in half of a small screen, Settings cut off controls.
- Fixed: a window that filled half of a removed monitor stayed partly off the screen.
- Fixed: the Alacritty shortcut opened the terminal without its settings from Settings > Opening apps and its Auto inject libraries.

## 0.1.0 Beta 14 (2026-12-30)

- Assistants can wait for something with no time limit, so automations answer when it happens without asking again and again.

## 0.1.0 Beta 13 (2026-12-29)

- Assistants can watch a window or one element, such as a list of messages, and are told only what changed. Their guide is shorter.
- Lume updates itself on Arch systems without Zzzyra, from its own signed releases, in Settings > Updates.
- Settings > Opening apps: arguments for every application or for one, and a switch that lets assistants read Electron and Chromium ones.
- Right click on an application shows its own actions. The application menu has its own settings window, where sections can be turned off.
- Clipboard: copied files show with an icon, what is selected has its own section, and an entry can be dragged into a text box.
- Do not disturb can turn off after a while, turn on later or follow set times. Shadows can be turned off.
- Tray icons have no plate behind them and can be dragged into another order. The microphone icon glows while there is voice.
- Windows fade when they close, minimized ones animate back with Alt+Tab, and its choices appear with an animation.
- Programs with a window in front get more of the processor when it is busy, and those left without a window less. Leftovers in `/tmp` that nothing uses are removed.
- Fixed: applications inherited a capability from the login, so Mousepad crashed and portals could not tell who was calling.
- Fixed: a window screenshot had panels in it, the menu opened before its panel, clearing the clipboard left it pasting, a dodging panel lost its round corners, and drop-downs in Settings opened in the middle of the window.
- Settings fits the screen at 150% on a 1280×800 monitor. The welcome window tells where to update. Camera test tools are left out of the lists.
- Assistants: an action answers with a picture of what it changed, often only that part, so they ask for far fewer pictures.
- Assistants: buttons of GTK 4 applications are no longer taken for disabled, and a key sent after a click no longer passes in front of it.
- Assistants: errors about a window or an application that is not there tell which ones are, and the log tells how long each request took.
- Assistants: the permission Force input is now Assistant first. With it on, your mouse and keyboard no longer stop an assistant: your keys wait until its action ends and are typed then, and the pointer is ignored meanwhile. Ctrl+Alt+Escape still cuts it. With it off, your touch stops it, as before.
- Assistants: a click on a button, check box, link, tab or menu item by name no longer moves the pointer or brings the window forward, where the application offers that.
- Assistants: waiting for a picture at low sensitivity looks for new edges, such as text, and no longer at tints and highlights.

## 0.1.0 Beta 12 (2026-12-29)

- Assistants do several things at the same time: a request that waits no longer holds the others, steps can run side by side, and long ones go on in the background.
- Assistants use windows that are not in front, even covered or minimized, while you keep your mouse and keyboard. X11 windows borrow the keyboard for a moment when you pause, and what you type then is not lost.
- Assistants: after the first, a picture comes only when something really changed. A blinking caret or a character that breathes does not count.
- Filters for the pictures of assistants, by application: ignore an area or a picture, or wait until a picture appears. Make them with Filter in the screenshot tool, and remove them in Settings > Developer.
- Assistants: the Administrator and Code injection permissions can be set to Allow. Administrator goes back to Ask when the session ends, or after the time you choose.
- Assistants: "Always connect this program" skips the question for that program.
- Assistants: menu items are found by name.
- Assistants: code can be injected into the games that you list as offline, in Settings > Developer. Other games are refused.
- Assistants can turn the camera in games and hold keys down. A wait for a change can take up to an hour.
- Fixed: pasting in an X11 application could bring what was copied before.
- Fixed: Lume in a window of another desktop took the connection of assistants from the main one.

## 0.1.0 Beta 11 (2026-12-29)

- Assistants: a new permission, Force input, lets an action go on even if you touch the mouse or keyboard. Ctrl+Alt+Escape still cuts it.
- Assistants: an action answers after 25 ms instead of up to 350 ms.
- Fixed: opening the menu with Super over a full-screen window brought only the panel with the menu button. Every panel on that monitor now shows while the menu is open.

## 0.1.0 Beta 10 (2026-12-29)

- Frame generation: three quality modes (Performance, Balanced, Quality) replace the scale and the performance mode. What you had chosen becomes the nearest one.
- Frame generation: a queue of up to 3 frames, off by default. It hides frames that come late, and each one adds delay.
- Frame generation: each search starts from the motion of the frames before, which helps in fast turns, most of all in the Performance mode. When the scene cuts to another place, the picture no longer becomes a mix of both.
- Frame generation keeps a log of frames, times and use of the graphics card in `~/.local/state/lume/framegen.log`, to find out what makes a game stutter. It never says which game.

## 0.1.0 Beta 9 (2026-12-28)

- Frame generation: Lume creates frames between those of a game, for the applications you mark in Settings > Frame generation, while one fills the screen. It is off by default and needs a graphics card with Vulkan 1.3. Intel cards should work, but none was tested.
  - Two, three or four times the frames, or a target number, with a limit for the game or its own.
  - A scale from 25% to 150%, a lighter performance mode, and VSync on or off. "Use recommended" measures the graphics card and picks the options.
  - Changes apply to the open game. Each game starts with only the FPS counter until you press the shortcut (Ctrl+Alt+G, can be changed).
  - It adds some delay to the controls. In turns too fast to follow, only the part of the picture that cannot be followed becomes a double image. It keeps up with a fade of the whole picture.
- Settings > Developer: lets an assistant, such as Claude, see and use the desktop through MCP (`lume-mcp`), from logs and pictures to pointer, keyboard and commands. See `docs/ASSISTANTS.md`.
  - Off by default. Each permission is off, asks or allows, and changing them asks for the administrator password.
  - It writes in any language, whatever the keyboard is. It clicks by name, and an action can answer with a picture of its result.
  - A tray icon shows when something is connected, and Ctrl+Alt+Escape cuts it.
- Settings > Updates: looks for a new version of Zzzyra and Lume, installs it, and updates programs and the kernel, with a progress bar and a notification at the end instead of a terminal. It can remind you of new versions or install them every day; by default it only looks when you ask. Needs `zzzyra-system` 0.1.0-12: with an older one it still opens the terminal.
- Settings reorganized: each option is in a single page. The clipboard is with screenshots, sounds with sound, the cursor with the mouse, the terminal and startup in Applications, the profile picture in Account and power, and the tray icons also in Desktop.
- The edge of the screen lights up when the pointer gets near a hidden panel, before the panel opens.
- Heavy applications slow the desktop down less: Lume asks the graphics card for priority and no longer waits for a frame an application has not finished.
- Sharing the screen shows a live picture of each screen and window to choose from.
- Accents made with dead keys work in Lume's own fields: the menu search, the lock screen, notes, settings and the text of screenshots.
- Shortcuts that applications declare for their actions, such as a new private window, work.
- Settings > Shortcuts offers the keys an application suggests for its global shortcuts.
- Fixed: maximizing or resizing the Settings window was choppy, because it was painted again in every frame. Painting it is also about twice as fast.
- Fixed: the notice that an application wants global shortcuts came back every time it opened. It now comes once for each application.
- Fixed: the notice of a shared screen covered the buttons for picking another region to share.
- Fixed: a hidden panel opened over a full-screen window when the pointer touched the edge.
- Fixed: a program that takes long to close vanished and came back for a moment. It now stays until it really closes.
- Fixed: removing the last entry of the clipboard moved its popup to the middle of the screen.
- Fixed: a theme applied from Appearance left out the wallpaper and the effects.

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

## 0.1.0 Beta 4 (2026-12-27)

- A welcome screen in the first session.
- Less processor use in Settings; a dodging dock opens only where it is.
- Applications opened from Lume are listed by System Monitor.
- Fixed: the bell stayed lit, parts of the screen could keep the text console, and some text stayed in English.

## 0.1.0 Beta 3 (2026-12-27)

- The menu button's context menu switches list and grid and opens the menu settings.
- Fixed: high processor use while moving the pointer over a long settings page.
- Fixed: applications that draw their own title bar showed only the close button.

## 0.1.0 Beta 2 (2026-12-27)

- Application menu settings: size, list or grid, position, and a mark on new applications.
- Neutral gray surfaces; application and tray icons in color.
- Remove single notifications and clipboard entries; edit one-line entries.
- The clock widget can show only the time or only the date.
- Fixed: typing focus, maximized panels, the dock's menu button, System Monitor sensors and autostart.

## 0.1.0 Beta 1 (2026-12-27)

The list below was kept as one up to Beta 4, so part of it may have arrived in Beta 2 to 4.

### Added

- A welcome dialog about the system in the first session.
- A hidden panel leaves when the pointer slides away from it along the edge.
- The menu button's context menu switches list and grid and opens the menu settings.
- Clipboard entries and notifications can be removed one by one, and one-line clipboard entries can be edited.
- The clock widget can show only the time or only the date.
- Application menu settings: size, list or grid, at the button or centered, and a mark on new applications.
- Neutral gray surfaces instead of petrol blue, stronger dividing lines, and application and tray icons in color again.
- Faster drawing: the blur is made only when something is shown over it, only where something changed, panels cost less with many windows, idle messages from programs no longer redraw the screen continuously, and frames follow the monitor's refresh rate instead of 60 Hz.
- The panel's Files, System monitor and terminal items use the application's own icon, as the menu does.
- One System tray panel item, with a popup to turn each system icon on or off.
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
- New look: own system icons, rounded windows, and a redrawn overview, settings window, lock screen and wallpapers, with a dawn for the light theme.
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
