# Contributing to Lume

## Reporting a bug

Open an issue with the version or commit, the hardware (graphics card and monitors), the steps to reproduce and what you expected. Attach `~/.local/state/lume/crash.log` if it is not empty, and remove personal data first. Vulnerabilities go through [SECURITY.md](SECURITY.md), never a public issue.

## Proposing a change

Open an issue before large changes. Lume stays light: nothing runs in the background that the user did not ask for, and a new dependency needs a reason.

## Building and testing

On Arch Linux:

```bash
sudo pacman -S --needed base-devel rust seatd libinput libxkbcommon mesa libdrm systemd-libs libpipewire clang pkgconf shaderc
```

The commands CI runs and what needs a virtual machine are in [docs/TESTING.md](docs/TESTING.md).

## Code

- Everything is in English: code, commits, documentation and interface text.
- Follow the layers in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) and the style around you.
- `vendor/` holds patched third-party code: change it only as [vendor/README.md](vendor/README.md) says.
- Keep comments rare and about why, not what.
- New interface text needs a line in every file of `po/`: see [docs/TRANSLATING.md](docs/TRANSLATING.md).

## Pull requests

One subject per pull request, with [Conventional Commits](https://www.conventionalcommits.org/) messages (`feat:`, `fix:`, `docs:`). Say what you tested and on what. Update the documentation and [CHANGELOG.md](CHANGELOG.md) when behavior changes.

Contributions are accepted under [GPL-3.0-or-later](LICENSE).
