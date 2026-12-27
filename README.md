# Lume

The graphical interface of [Zzzyra](https://github.com/the-sleepless/zzzyra): a Wayland compositor (with XWayland for X11 apps) and desktop environment written in Rust on [Smithay](https://github.com/Smithay/smithay) (a patched copy is in [vendor/](vendor/README.md)).

| | |
|---|---|
| ![Desktop](docs/screenshots/desktop.png) | ![Application menu](docs/screenshots/menu.png) |
| ![Alt+Tab](docs/screenshots/switcher.png) | ![Settings](docs/screenshots/settings.png) |

## Get it

- **With Zzzyra:** [download the installer ISO](https://github.com/the-sleepless/zzzyra/releases/latest).
- **On Arch Linux:** [download the package](https://github.com/the-sleepless/lume/releases/latest) and run `sudo pacman -U lume.pkg.tar.zst`, or [build it](#installing).

## Status

Beta. Tested in virtual machines, with little use on real hardware. Changes are in [CHANGELOG.md](CHANGELOG.md).

Interface languages: English, Portuguese, Spanish, French and German.

## Design

- Classic: free-floating windows.
- Glass and blur, with smooth animations. Amber accent by default, on neutral graphite.
- Floating dock, centered at the bottom; panels attach to their edge while a window is maximized.
- Application menu in a compact panel, with search and favorites.
- Close and minimize buttons on the right.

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

Runtime dependencies are listed in [dist/PKGBUILD](dist/PKGBUILD), the optional ones (network, Bluetooth, sound server) under `optdepends`.

## Features

- Floating windows with title bars, snapping, virtual desktops, overview, tiling and rules by application.
- Panels edited on screen, application menu with search and favorites, window previews, system tray and desktop widgets.
- Themes, wallpapers, icon packs and desktop icons. Dark by default, and applications follow it.
- Settings window with search; risky changes revert unless confirmed.
- Alt+Tab with the contents of each window; global shortcuts for applications (push-to-talk) with keys you choose.
- Brightness also on monitors without a backlight.
- Screenshot application with marking, notifications (also of crashed programs), clipboard history of texts and images, microphone switch while in use, sound per device and application, screen sharing through the portal.
- Lock screen with limited password attempts; X11 applications through XWayland.
- Several monitors, resolution, rotation and ICC profiles (hardware session only).
- Files with Dolphin and system monitor from Plasma. Your autostart files run unless turned off in Startup; the system's only once turned on.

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
| Super (tap) | Menu |
| Super+A / Super+E / Super+I | Menu, files, settings |
| Super+L | Leave to the login screen |
| Each application's own | Its `.desktop` default (e.g. Super+Esc: system monitor), editable in settings |
| Esc | Close menu, panel or edit mode |
| Ctrl+Alt+F1…F12 | Switch virtual terminal (on hardware) |
| Ctrl+Alt+Backspace | Leave the session, after confirming (on hardware) |

Settings and favorites are stored in `~/.config/lume/`.

## Installing

Zzzyra's installer offers Lume under "Graphical interface" when the ISO carries its package, with its own login screen on `greetd`.

Lume also installs on plain Arch Linux and on systems that use its repositories (x86_64). From a clone:

```bash
sudo pacman -S --needed base-devel git
git clone https://github.com/the-sleepless/lume
cd lume/dist && makepkg -si
```

`makepkg` installs the dependencies, builds, runs the tests and installs the package. The optional features need the packages listed under `optdepends` in [dist/PKGBUILD](dist/PKGBUILD). Set `CARGO_TARGET_DIR` to a folder you keep and later builds reuse the compiled libraries. To update, run `git pull` and `makepkg -si` again (pacman warns when a system update leaves Lume needing a new build); to remove, `sudo pacman -Rns lume`.

The package adds a "Lume" session to `/usr/share/wayland-sessions`: pick it on your login screen (SDDM, Plasma Login Manager, Ly and others list it). Lume has no login screen of its own.

## Documentation

| Document | Content |
|---|---|
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Code layout and layer rules |
| [docs/INTERFACE.md](docs/INTERFACE.md) | How panels, menus and settings behave |
| [docs/TESTING.md](docs/TESTING.md) | Building and testing |
| [docs/TRANSLATING.md](docs/TRANSLATING.md) | Translations |
| [docs/SCREEN_SHARING.md](docs/SCREEN_SHARING.md) | Screen sharing through the portal |
| [CHANGELOG.md](CHANGELOG.md) | Changes |

## Contributing

Bug reports, translations and pull requests are welcome: see [CONTRIBUTING.md](CONTRIBUTING.md). Report vulnerabilities as described in [SECURITY.md](SECURITY.md).

## License

[GPL-3.0-or-later](LICENSE), without warranty. [Terms](TERMS.md) · [Privacy](PRIVACY.md)
