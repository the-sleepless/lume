# Interface

How the desktop is used and customized. KDE Plasma is the reference for what a user can do.

## Principles

- Right-click is the entry point: what is under the pointer offers its actions and leads to its editor.
- One edit mode for all panels, on the panels themselves; changes apply and save immediately.
- Settings holds system preferences; panel layout is edited on the desktop.

## Visual design

Two styles, each dark and light (Settings > Appearance: Style, Mode). **Beacon** is the default: black, greys and white, square 1px lines, flat surfaces, Noto Sans, a grey lighthouse. **Graphite** is the neutral graphite with one warm light, rounded, in Overpass. New screens follow these rules; colors live in `shell::theme`.

| Role (`theme` name) | Beacon dark / light | Graphite dark / light |
| --- | --- | --- |
| Settings page (`ground`) | `#000000` / `#FFFFFF` | `#111214` / `#FFFFFF` |
| Bars, title bars, sidebar (`surface`) | `#0A0A0A` / `#F2F2F2` | `#1A1B1E` / `#F2F2F4` |
| Cards (`raised`) | `#0A0A0A` / `#F7F7F7` | `#24262A` / `#F7F7F8` |
| Text (`text`) | `#D9D9D9` / `#1A1A1A` | `#ECEDEF` / `#1E2024` |
| Secondary text (`dim`) | `#8C8C8C` / `#5E5E5E` | `#A2A6AD` / `#5C6068` |
| Default accent (`accent`) | white / near black | amber |
| Errors, irreversible (`alarm`) | `#F28472` / `#B93A27` | the same |

- Corners go through `theme::corner`: `Canvas` squares every shape in Beacon, so code keeps asking for its radius.
- The accent only marks what is on and where the user is (`accent`, `fill`, `accent_text`, `on_accent`). A choice among options is neutral (`Canvas::track`, `Canvas::chosen`); text on the chosen one is `on_chosen`.
- A selected row uses `Canvas::selected` (wash and lamp mark), not a filled block.
- The interface draws its own icons (`shell::glyphs`); the icon theme is only for applications. Its own icons are drawn in the text color; application and tray icons keep their colors, and an application has the same icon in every place. The menu button is a waning moon in the accent color on every panel.
- Windows have 12 px corners in Graphite, square in Beacon and when maximized, snapped or full screen.
- Text sizes: caption 12.5, body 14, page title 23. Bold (Beacon) or semibold for titles and what is chosen, light for the lock clock.
- Related rows share a card with dividers. Controls align right; drop-downs and sliders are 224 wide.
- Gradients are only for the wallpaper and the wash behind the lock screen.

## Pointer and text fields

A hand over what can be clicked, a text cursor over fields, resize arrows on edges, and the loading pointer after a launch until a window shows (8 s at most). Over a window the pointer is the application's.

Every text field is `shell::input::Input`: click places the cursor, Ctrl+A/C/X/V and Shift+Insert work, right-click offers Paste, search fields show a magnifier. A field takes typing only once it has the focus (search fields of menus have it when they open). Password fields mask and paste but never copy or cut; this includes the lock screen, so the clipboard can be pasted there. The note widget is the exception: it types at its end, with Backspace, Enter and Ctrl+V.

## Panels and dock

A panel is an edge, a shape and an ordered list of items; the default top bar and dock are ordinary panels. A spacer takes the free length (a clock between two is centered). Panels on one edge stack in list order; vertical ones sit between horizontal ones. Only always-visible panels reserve space. Each is stored in `~/.config/lume/settings` as `panel-<id>=key=value;...`, listed by `panels=`; out-of-range values are clamped. While a window is maximized, floating panels that are always visible or fill their edge attach to it and keep their length; the others stay floating. A hidden panel comes back when the pointer rests for 0.18 s on the edge where it is, not elsewhere along that edge; from 24 pixels away the edge lights up, stronger as the pointer gets closer. It leaves when the pointer moves well past its ends, and stays while a menu, popup or preview it opened is on screen. Over a full-screen window the pointer brings nothing; a key that opens the menu still brings the panels. While the menu is open, every panel on its monitor shows.

A pinned icon collects its application's windows; other windows are grouped by application in the task item. One window: click brings it up. Several: click or hover previews each. Resting on an icon without windows shows its description. While an application opens, its icon breathes (stays faint without animations).

The Super key and Super+A open the menu from the bottom panel that has the menu button, else the first that has one.

### Panel edit mode

From a panel's context menu or Settings > Desktop. Up to eight panels (choosing a panel's monitor is untested). A toolbar sits beside the edited panel; clicking another panel edits it.

| Toolbar | Does |
| --- | --- |
| Add widgets | Searchable list grouped into panel items, launchers, desktop widgets and application categories; drag to a position or click to append. This is the only way to add desktop widgets |
| Add spacer | Appends a flexible spacer |
| Panel options | Edge, length, alignment, visibility, surface, floating, thickness, spacing, monitor; add, clone, delete, reset |
| Done | Leaves, as do Escape and a click elsewhere |

Drag an item to reorder or move it between panels (it may appear more than once), an empty part of a panel to change its edge, and its inner side to change thickness. Clicking an item offers **Remove** and **Configure**. Empty items get a placeholder so they can be moved.

## System tray

One panel item holding the system icons (network, battery, clipboard, notifications, volume, power) and, after them, running applications' icons, with no plate behind them. Dragging an icon moves it among its kind, and the order is kept; an icon never dragged, such as a new application's, stays in its usual place. An application's icon that refuses the left click opens its menu, where checked entries carry a mark. A microphone icon appears while an application records from one; a click mutes or unmutes every microphone, and it glows while there is voice. **Configure system tray** in its context menu (or Configure in panel edit mode) opens a popup beside it that turns each system icon on or off at once (also in Settings > Desktop); application icons always show, and so does the one of [assistants](ASSISTANTS.md) while their server is on. Panels saved with separate system items get one tray in their place, and icons that were on no panel start off.

## Application menu

The menu has a settings window of its own (context menu of the menu button, or Settings > Desktop): size (small, medium, large), list or grid, at its button or centered, a dot on applications not yet opened from it, and which sections show (All always does). The known ones are kept in `~/.config/lume/seen-apps`. The context menu of the menu button switches list and grid and opens these settings. A right click on an application offers the actions its desktop file declares.

## Welcome

The first session of a user shows a dialog about the system (updating, performance, main shortcuts, author), closed with Continue, the cross, Enter or Esc. It points to Settings > Updates; it is remembered in `~/.config/lume/welcomed`.

## Startup

The user's autostart files run unless turned off there; the system's only once turned on. Settings > Applications lists what was added by the user, the user's autostart files and anything already turned on, with application icons. **Show system items** adds the system's autostart entries and the running user services.

## Context menus

Entries are grouped with separators, always in this order: open, window state, move, pin and favorite, application rules, add, customize, close and remove (the last two coral).

| Target | Entries |
| --- | --- |
| Panel item | In edit mode: move, remove, edit this panel. Always: the tray opens its settings; every application, Lume's own launchers included, opens (a new window if one is open), unpins, goes to the favorites and closes its windows; those with a desktop file also have launcher actions (edit, new, reset or delete). An item with nothing to offer shows no menu |
| Panel background | Edit this panel, new launcher |
| Volume | Output and microphone sliders with mute, sound settings, then the panel item entries |
| Application in the menu | Open, pin, favorite, launcher actions |
| Open window | Window actions, send to desktop, favorite, pin, application rules, close, close all windows of the application |
| Widget | Remove; the clock also shows or hides the time or the date |
| Desktop icon | Open, show in files, trash; launchers also edit, and reset or delete those Lume changed or created |
| Desktop | Terminal, desktop folder, overview, new launcher, icon size, show icons, wallpaper, display settings |

An entry belongs only if it acts on what was right-clicked or on the place itself. Panels are added, cloned and deleted only in edit mode.

## Shortcuts

Settings > Shortcuts groups them by windows, desktops, applications and system. Click a combination and press the new one; one in use is refused and names its owner. **Reset** appears on changed rows; settings search finds shortcuts by key.

Applications keep the default their `.desktop` file declares (`X-KDE-Shortcuts`, e.g. Super+Esc for the system monitor); shortcuts of desktop actions are not read. Running applications that use the GlobalShortcuts portal (in Vesktop, turn on its portal option) get a section of their own where each action is given keys. Keys that the application suggests are offered to accept, and it is not told of any other key. The focused window keeps the keyboard, so a game is not interrupted by push-to-talk. **Application shortcuts** lists those that have one, to change or remove, and adds one to any application. Conflicts: Lume's own wins, then the user's choice, then the declared default. Esc cancels recording only when pressed alone.

## Screenshots

The tool is part of Lume, listed as the application **Screenshot** so it can be searched and pinned. It opens from there, with Print (rebindable) or from the desktop menu, and freezes the screen under the pointer, pointer excluded. Drag an area, click a window or take the whole screen; Enter takes the selection or screen, Esc or right click cancels. **Options** opens Settings > Screenshot and clipboard:

- Save automatically (on): PNG in a folder of the pictures folder; folder and file names are in the interface language.
- Copy to clipboard (on): always on while not saving.
- Delay (none, 1, 3, 5 or 10 s): counts down on screen, leaving the desktop usable to open a menu first. It does not apply when picking a region to share.

While the assistant server is on, **Filter** turns a selection inside a window into a [filter for assistants](ASSISTANTS.md#filters): ignore the area or what is in it, or wait for it to appear.

With **Edit** on in the toolbar (remembered), a selection opens for marking before it is delivered: pen, arrow, box, text and blur, four colors, Undo (Ctrl+Z), Copy (Ctrl+C) and Save (Ctrl+S). Enter does what the settings above say; Esc ends a text, or discards the picture. Blur uses coarse blocks. Text takes no input methods.

## Launchers

A launcher is a `.desktop` file: created on a panel or in the menu it goes to `~/.local/share/applications` (pinned to that panel); on the desktop, to the Desktop folder, turning desktop icons on. The editor sets name, description (shown on hover), command, arguments, icon (theme name or PNG, SVG, JPEG, WebP) and terminal.

- Editing an installed application writes a same-named file that takes precedence; **Reset to original** removes it. A hand-written file is first copied to `<name>.desktop.bak` (hidden `.<name>.desktop.bak` on the desktop).
- Files by Lume carry `X-Lume=true`; only those can be reset or deleted.
- Drag an application from the menu onto a panel to pin it. From another application (`text/uri-list`), a `.desktop` file is copied or pinned, an executable gets a launcher, the rest is ignored; a dropped file is never run. Drag from X11 applications is untested.
- A panel entry whose application is missing is hidden until it returns.
- Built-in panel items cannot be edited; replace them with launchers.

## Icons

Looked up in the chosen pack, then Papirus, Breeze, hicolor, Adwaita and `/usr/share/pixmaps`, in the variant matching the theme. Folders are checked every two seconds, so new installs show without restart. Settings > Appearance > Icon packs lists packs from the official repositories; **Install** runs `sudo pacman -S --needed` in a terminal. Desktop icons have three sizes; dragging snaps to free cells and places are remembered.

## Windows and keys

- Alt+Tab shows the contents of the desktop's windows, minimized included, while Alt is held; a quick press goes back to the previous one. The pictures shrink when there are many.
- A shortcut of Lume or of an application is not passed to the focused window: its key never arrives and, until Ctrl, Alt or Super are released, the window has no keyboard.
- New windows open centred on the pointer's monitor (dialogs over their parent) and shrink to fit the free area. Floating windows cast a shadow.
- The windows of a monitor that is removed move to another one; those that filled half of it take their own size again. A request for the administrator's password stays above the window that was clicked.
- Settings > Display and the brightness keys set the brightness. With no backlight (desktop monitors) the picture itself is dimmed, from 25% to 100%, 75% by default.
- Media keys control the Spotify player. Laptops warn at 15% and 5% of battery.
- Application search also reads generic names and keywords, ranked.
- The overview (Super+W) shows a card per desktop, all monitors in it, and the current windows: click a card to switch, drag a window onto one to move it, click a window to focus it or close it with the hover button.
- Ctrl+Alt+Left/Right or dragging to a side: half of the screen; Ctrl+Alt+Up or dragging to the top: all of it.
- Overlays of X11 programs (GPU Screen Recorder) cover the panels and stay on top, out of the dock, Alt+Tab, the overview and Super+D.
- Super+D minimizes the windows of the current desktop and shows it; again, it brings the same windows back.
- With tiling (Super+T) the first window takes the left side and others stack right. Dialogs, full screen and "Never tile" applications float; rules come from the window menu and are listed in Settings > Windows.
- Settings > Windows turns off virtual desktops, overview and tiling, with their shortcuts and menu entries. Desktop icons and notification popups (Do not disturb) have their own switches.

## Motion

Settings > Effects & Animations: one switch and one speed slider (50% to 200%) for every animation. Clicks follow the final state, not the frame on screen. With motion on, a dark screen with the lamp covers the session start. Switches and segmented selectors slide to their new value.

A closing window stays until its program closes it, and then its last picture fades, also when it closes by itself. A minimized window brought back and the choices of Alt+Tab animate too.

## Frame generation

Settings > Frame generation, off by default, for the applications added there (or from a window's menu) while one fills a monitor. Each game starts with it off, showing only the counter: the shortcut turns it on until the game closes. Changes apply to the open game; a message suggests restarting it, because some games only take a new pace well from the start.

| Option | Does |
| --- | --- |
| Use recommended | Measures the card for about two seconds and picks the options, to apply or discard. It leaves about two thirds of the card to the game. From 100 Hz up it fills the screen with VSync; under it, it goes to 120 FPS without |
| Mode | Fixed shows two, three or four frames for each real one; adaptive makes as many as needed for the target. When the card cannot make them all, it makes fewer, evenly spaced |
| Limit the game | Off leaves only the limit of the game itself |
| FPS limit | The most the game itself draws, 30 to 120. With VSync and twice the frames at 60 Hz, 30 of them are used; letting the game draw 60 makes those 30 more recent, so the controls answer sooner |
| Less delay | Experimental, off. Holds the game by its buffers, so that it waits before it draws. Turns itself off for a game that does not follow it |
| VSync | Off shows each frame at once, over the refresh rate, and the picture can tear |
| Quality mode | How motion is searched. Balanced, the default, does it at half of the size; Performance tries fewer motions there, for about a third less time; Quality does it at the whole size, more than twice the time for a little more quality |
| Frame queue | 0 to 3 shown frames that everything waits for, 0 by default. It hides a frame that comes late, and each one adds the time of one frame on the screen to the delay |
| Shortcut | Ctrl+Alt+G by default: on or off for the game in full screen in front. Turning it on also marks the game |
| Show FPS | On by default. Real frames, all the frames on the screen, or both, at the top left; only the real ones while frame generation is off |

While it is on, a line for each second goes to `~/.local/state/lume/framegen.log` (at 1 MiB it becomes `framegen.log.1`): frames drawn by the game, used, generated, shown and late, time of the card for each frame, delay added by Lume (not the whole delay from the controls to the screen, which it cannot measure), and memory and use of the card, only with `amdgpu`.

If the graphics card cannot keep up, only real frames are shown for some seconds; after the third time it turns off with a notification, and the shortcut tries again.

## Updates

Settings > Updates works through `zzzyra-update` on systems installed by Zzzyra, and elsewhere through Lume's own updater, which covers Lume only (programs open `pacman -Syu` in the terminal). The password is asked in the system's dialog, a system service does the work (it goes on if the session ends), and a notification tells the result.

| Option | Does |
| --- | --- |
| System version | Checks for a new Zzzyra and Lume, and installs them |
| When I check | Default: nothing is looked up by itself |
| Remind me | Looks once a day and notifies once for each version |
| Automatic | Installs once a day and notifies. Turning it on or off asks for the password |
| Programs and kernel | The same as `pacman -Syu`, answering the default to its questions. If it fails, a button opens it in the terminal |

A new Zzzyra or Lume is not installed from here while other programs wait to be updated, because it may need their newer libraries.

## Assistants

See [ASSISTANTS.md](ASSISTANTS.md).

## Clipboard

The history keeps texts up to 1 MiB, the five latest images and copied files (icon and names); what is selected has a section above the rest. A click selects an entry, and dragging it drops its content into a window (not into X11 ones). Its tray icon shows only while it has something. Removing what is selected also empties the clipboard. Each entry can be removed alone, and the list scrolls. A one-line entry can be edited (Enter saves, Esc cancels).

## Notifications

Do not disturb can turn off after 30 minutes to 8 hours, turn on later, or follow daily times.

When one of your programs crashes, a notification names it and the signal, at most once a minute for the same program.

Up to three popups, newest on top; a full stack drops the oldest non-critical one. A popup shows icon or image, several lines and up to three buttons, and leaves when its application closes it. Critical ones stay until dismissed and show even with "do not disturb". History keeps icon and two lines, scrolls, and each entry can be removed alone.

## Opening applications

Settings > Opening apps adds arguments to every application or to one. They apply from the menu, the dock, autostart, desktop icons and, through copies of the desktop files in `~/.local/share/lume/launch`, from other programs such as a file manager; a desktop file in the user's own folder comes before the copy. The same page can give `--force-renderer-accessibility` to all Electron and Chromium applications or to chosen ones, so assistants can read them.

## Auto inject

Settings > Auto inject loads a `.so` library into an application every time Lume opens it; the switch and each change ask for the administrator password. Adding one opens a window that checks the file (64-bit ELF, dependencies, an application that may receive it, a test run of it), with a short log, and Apply waits until it passes. The copy that is loaded belongs to the system, so updating the library means choosing it again. Only the application itself gets it, not what it runs. **Advanced** lists the libraries the Lume package ships, with nothing to change.

## Lock screen and session

One column at the bottom left over a wash: clock, date, a phrase, with network and battery at the top right; colors follow the wallpaper's brightness. Enter, Space or a click shows avatar, name and password; errors replace the phrase; Esc or a minute idle goes back. The picture is set in Settings > Account and power (else the initial). Five wrong passwords block for 1 minute, doubling up to 1 hour.

The screen locks before suspend and on system request. Super+L and "Leave Lume" return to the login screen after confirmation, closing what is open; Ctrl+Alt+Backspace also confirms. Administrator actions ask for the password in a dialog. KDE and GTK color preferences changed by Lume are restored when the session ends, even after a crash. A crash is logged to `~/.local/state/lume/crash.log`.
