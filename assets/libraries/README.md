# System libraries

Libraries Lume ships and loads into an application as it opens it, such as a
theme for Konsole. Settings lists them under "Auto inject", "Advanced", where
nothing can be changed. There are none yet.

Add one as `<application>/<name>.so`, where `<application>` is its desktop file
without `.desktop` (`org.kde.konsole/theme.so`). Names take letters, digits,
`.`, `_` and `-`. The package installs it to `/usr/lib/lume/libraries`.

- x86-64 ELF, depending only on what the system installs.
- Programs started inside the application inherit `LD_PRELOAD`: a library for
  a terminal should `unsetenv("LD_PRELOAD")` as it loads.
- The user cannot turn it off, so a crash in it keeps the application from
  opening. Test it before adding it.
- Browsers, password managers, Lume and online games never get one.
