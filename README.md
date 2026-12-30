# Lume

The graphical interface of [Zzzyra](https://github.com/the-sleepless/zzzyra): a Wayland compositor (with XWayland for X11 apps) and desktop environment written in Rust on [Smithay](https://github.com/Smithay/smithay) (a patched copy is in [vendor/](vendor/README.md)).

| | |
|---|---|
| ![Desktop](docs/screenshots/desktop.png) | ![Application menu](docs/screenshots/menu.png) |
| ![Alt+Tab](docs/screenshots/switcher.png) | ![Settings](docs/screenshots/settings.png) |

## Installing

- **With Zzzyra:** [download the installer ISO](https://github.com/the-sleepless/zzzyra/releases/latest), which offers Lume with a login screen.
- **On Arch Linux** and systems with its repositories (x86_64): [download the package](https://github.com/the-sleepless/lume/releases/latest) and run `sudo pacman -U lume.pkg.tar.zst` (it then updates itself in Settings > Updates), or build it:

```bash
sudo pacman -S --needed base-devel git
git clone https://github.com/the-sleepless/lume
cd lume/dist && makepkg -si
```

The package adds a "Lume" session: pick it on your login screen (SDDM, Plasma Login Manager, Ly and others list it). Lume has none of its own. Optional features (network, Bluetooth, sound server, frame generation) need the packages under `optdepends` in [dist/PKGBUILD](dist/PKGBUILD).

To update a build of your own, run `git pull` and `makepkg -si` again; pacman warns when a system update leaves Lume needing one. With `CARGO_TARGET_DIR` set to a folder you keep, later builds reuse the compiled libraries. To remove it: `sudo pacman -Rns lume`.

## Status

Beta. Tested in virtual machines, with little use on real hardware. Changes are in [CHANGELOG.md](CHANGELOG.md).

Interface languages: English, Portuguese, Spanish, French and German.

## Build and run

```bash
cargo run
```

Runs as a window inside the current environment. An argument changes the terminal: `cargo run -- foot`. `--help` lists the options.

On a virtual terminal (no graphical environment) it runs directly on the hardware, through `libseat` (`seatd` package, also needed to build). Barely tested on real hardware; on the first test, limit the time:

```bash
cargo build --release
timeout 120 ./target/release/lume 2> ~/lume.log
```

## Features

- [Frame generation](docs/INTERFACE.md#frame-generation) for games you choose, on graphics cards with Vulkan 1.3.
- Updates from Settings, with a progress bar, by hand, with a reminder or automatic.
- [Assistants](docs/ASSISTANTS.md) such as Claude can use the desktop through MCP, off by default and within permissions that you give.
- Classic floating windows with title bars, glass and smooth animations, snapping, virtual desktops, overview, tiling and rules by application.
- Panels edited on screen, application menu with search and favorites, window previews, system tray and desktop widgets.
- Themes, wallpapers, icon packs and desktop icons. Dark by default, and applications follow it.
- Settings window with search; risky changes revert unless confirmed.
- Alt+Tab with the contents of each window; global shortcuts for applications (push-to-talk) with keys you choose.
- Brightness also on monitors without a backlight.
- Screenshot application with marking, notifications (also of crashed programs), clipboard history of texts, images and files, microphone switch while in use, sound per device and application, screen sharing through the portal.
- Lock screen with limited password attempts; X11 applications through XWayland.
- Several monitors, resolution, rotation and ICC profiles (hardware session only).
- Files with Dolphin and system monitor from Plasma.

Details: [docs/INTERFACE.md](docs/INTERFACE.md).

## Shortcuts

| Shortcut (default, editable in settings) | Action |
|---|---|
| Ctrl+Alt+Enter | Terminal |
| Ctrl+Alt+← / → / ↑ | Left half, right half, maximize |
| Ctrl+Super+← / → | Previous, next desktop (with Shift, take the window) |
| Super+D / Super+W / Super+T | Show the desktop (again: bring the windows back), overview, tiling |
| Print | Screenshot |
| Alt+Tab / Alt+F4 | Switch windows (hold Alt to choose) and close |
| Brightness and media keys | Screen brightness; play, pause, next, previous (Spotify) |
| Super (tap) or Super+A | Menu |
| Super+E / Super+I | Files, settings |
| Super+L | Leave to the login screen |
| Ctrl+Alt+G | Frame generation on or off, in a full-screen game |
| Ctrl+Alt+Esc | Disconnect assistants |
| Each application's own | Its `.desktop` default (e.g. Super+Esc: system monitor), editable in settings |
| Esc | Close menu, panel or edit mode |
| Ctrl+Alt+F1…F12 | Switch virtual terminal (on hardware) |
| Ctrl+Alt+Backspace | Leave the session, after confirming (on hardware) |

Settings and favorites are stored in `~/.config/lume/`.

## Documentation

| Document | Content |
|---|---|
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Code layout and layer rules |
| [docs/INTERFACE.md](docs/INTERFACE.md) | How panels, menus and settings behave |
| [docs/ASSISTANTS.md](docs/ASSISTANTS.md) | Assistants through MCP: permissions, guarantees and limits |
| [framegen/README.md](framegen/README.md) | How frames are generated, and its tools |
| [docs/TESTING.md](docs/TESTING.md) | Building and testing |
| [docs/TRANSLATING.md](docs/TRANSLATING.md) | Translations |
| [docs/SCREEN_SHARING.md](docs/SCREEN_SHARING.md) | Screen sharing through the portal |
| [CHANGELOG.md](CHANGELOG.md) | Changes |

## Contributing

Bug reports, translations and pull requests are welcome: see [CONTRIBUTING.md](CONTRIBUTING.md). Report vulnerabilities as described in [SECURITY.md](SECURITY.md).

## License

[GPL-3.0-or-later](LICENSE), without warranty. [Terms](TERMS.md) · [Privacy](PRIVACY.md)
