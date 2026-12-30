# Privacy

Lume has no telemetry, account, ads or server. It does not send data to the project or to anyone else, and it starts few network connections. While the Spotify widget is on the desktop, it downloads the cover of the current album from Spotify's image server (`i.scdn.co`), which sees your IP address. Remove the widget to stop it. Settings > Updates looks for new versions on GitHub, which sees your IP address: when you press the button, or once a day if you choose to be reminded or to update automatically. Updating programs and the kernel there, or installing an icon pack, runs `pacman`, which downloads from your Arch mirrors.

## What stays on your computer

| Data | Where |
|---|---|
| Settings, panels, widgets and shortcuts | `~/.config/lume/` |
| Clipboard history (when turned on): texts, images and the names of copied files | Memory only; gone when the session ends |
| Filters for assistants, with the small pictures you cut from the screen | `~/.config/lume/filters/` |
| Permissions of assistants, programs that always connect and games listed as offline | `/etc/lume/development/`, written with the administrator password |
| Resized copy of your profile picture | `~/.cache/lume/` |
| Count of failed unlock attempts | `~/.local/state/lume/attempts` |
| Crash log: error messages and backtraces, never sent anywhere | `~/.local/state/lume/crash.log` |
| Log of frame generation, a line for each second while it is on: frame counts, times and use of the graphics card, never which game. The last 2 MB | `~/.local/state/lume/framegen.log`, `framegen.log.1` |
| Last 60 frames of a game, only if you set `LUME_FRAMEGEN_RECORD` | The folder you set |
| Profile picture | Handed to AccountsService when you choose one |

Settings > Developer, off by default, lets an assistant that you connect see what you allow: windows, pictures of the screen, logs. What it sees goes to whoever makes that assistant, under their policy. A log of its requests stays in `~/.local/state/lume/assistants.log`.

To tell you when one of your programs crashes, Lume reads its name and signal from the system journal. To show the microphone icon, it asks the sound server whether a program is recording. While one is, Lume listens to the microphone to make the icon glow when there is voice; the sound is only measured, never kept or sent.

Turn off clipboard history in Settings if you copy passwords or other sensitive data.

## Other software

Apps you run, the system monitor, the file dialog, media players shown by widgets and the system services have their own privacy policies.

## Data protection laws

Because the project receives no personal data, it is not a controller or processor of your data under laws such as the GDPR, the LGPD or the CCPA. Data on your computer stays under your control: delete the folders above to erase it.

## Contact

Questions: open an issue in the project repository, without personal data.
