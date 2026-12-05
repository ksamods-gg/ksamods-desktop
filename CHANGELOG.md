# Changelog

All notable changes to ksamods-desktop. Versions follow [SemVer](https://semver.org/).

## [0.1.0] - 2026-12-05

The first release: a desktop app and a command line tool (`ksamods`) that install and manage
Kitten Space Agency mods from the community content index.

### Mods and the index
- Browse and search every mod in the content index, as a list or as cards. Each mod has a page
  with its description, images and download size.
- Install, remove, enable, disable, pin and unpin mods. Dependencies come along on their own;
  conflicts stop the change and say how to resolve them. Game builds a mod doesn't support are
  blocked.
- Choose a release channel: stable, testing or dev.
- Every download is checked against its sha256. A release is downloaded once and shared by every
  instance that uses it.
- Update one mod or all of them, with a preview of what will change first.

### Instances
- Keep separate setups ("instances"), each with its own mods, load order, saves, vehicles and
  settings. The game's own profile folder is never changed.
- Play an instance: the mod loader (StarMap or Oxidizer) is installed and set up when needed.
- After a crash or a failed start, the log viewer shows what went wrong and, where the logs say
  so, which mod was involved.
- Playtime and last played, per instance.
- Modpacks: make a new instance from a pack, and update it later. Mods you pinned or changed by
  hand are kept.
- Export an instance's mod list to a file and import it into another instance.
- Import the game's own profile into a new instance, with its mods, load order, saves, vehicles
  and settings.
- Adopt mod folders ksamods didn't install, when they match a release in the index unchanged.

### App
- Light and dark themes that follow the system, or a fixed choice.
- A Tasks page with every running and finished operation; errors always show.
- Self-update: the Windows installer and the AppImage update themselves from GitHub releases.
  Other installs get a link to the new release.
- Crash reports and anonymous usage stats, both off unless you turn them on
  ([what is sent and why](https://ksamods.gg/privacy)).

### Downloads
- Windows: installer (`-setup.exe`, per user, no admin needed) or MSI.
- Linux: AppImage, `.deb`, or a Pacman package.
- macOS: DMG for Apple Silicon (untested).

### Known limitations
- Releases aren't code-signed, so Windows SmartScreen and macOS Gatekeeper warn on first start.
- Linux and macOS builds are tested only in CI.
- Uninstalling on Windows leaves the `ksamods://` link handler registered.

[0.1.0]: https://github.com/ksamods-gg/ksamods-desktop/releases/tag/v0.1.0
