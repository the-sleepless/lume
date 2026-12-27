# Privacy

Lume has no telemetry, account, ads or server. It does not send data to the project or to anyone else, and it opens one kind of network connection: while the Spotify widget is on the desktop, it downloads the cover of the current album from Spotify's image server (`i.scdn.co`), which sees your IP address. Remove the widget to stop it.

## What stays on your computer

| Data | Where |
|---|---|
| Settings, panels, widgets and shortcuts | `~/.config/lume/` |
| Clipboard history (when turned on): texts and images | Memory only; gone when the session ends |
| Resized copy of your profile picture | `~/.cache/lume/` |
| Count of failed unlock attempts | `~/.local/state/lume/attempts` |
| Crash log: error messages and backtraces, never sent anywhere | `~/.local/state/lume/crash.log` |
| Profile picture | Handed to AccountsService when you choose one |

To tell you when one of your programs crashes, Lume reads its name and signal from the system journal. To show the microphone icon, it asks the sound server whether a program is recording; it never records.

Turn off clipboard history in Settings if you copy passwords or other sensitive data.

## Other software

Apps you run, the system monitor, the file dialog, media players shown by widgets and the system services have their own privacy policies.

## Data protection laws

Because the project receives no personal data, it is not a controller or processor of your data under laws such as the GDPR, the LGPD or the CCPA. Data on your computer stays under your control: delete the folders above to erase it.

## Contact

Questions: open an issue in the project repository, without personal data.
