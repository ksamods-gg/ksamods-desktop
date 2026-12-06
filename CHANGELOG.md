# Changelog

All notable changes to ksamods-desktop. Versions follow [SemVer](https://semver.org/).

## [1.2.0] - 2026-12-06

Share instances, live notifications, and links from ksamods.gg for packs, vehicles and saves.

### Added
- Share an instance on a public ksamods.gg page from its menu ("Share on ksamods.gg"); the link
  is copied. It shows the mods with their versions, profiles and loader; your game settings and
  launch arguments stay private. Stop sharing from "From ksamods.gg"
  (`ksamods sync share | unshare <name>`).
- Opening a shared instance's link shows what it holds, then sets it up as a new instance with
  its mods (`ksamods sync get <id or link>`).
- The site's "Open in ksamods" buttons now open packs, vehicles, saves and shared instances, not
  only mods.
- Notifications arrive as they happen while you're signed in, instead of within 15 minutes
  (`ksamods notifications --watch`).

## [1.1.2] - 2026-12-06

### Fixed
- Signed in to ksamods.gg, the sidebar showed only Notifications: Discover, Instances, Tasks and
  Settings are back.
- The window has a title again for the taskbar preview, Alt+Tab and the window list.

## [1.1.1] - 2026-12-06

### Fixed
- On Windows the app has its own icon in the Start menu, taskbar, shortcuts and windows, not the
  generic one.
- An instance's mod loader menu lists every mod loader in the index (StarMap, Oxidizer and any
  that come later) with its releases, so you can pick any of them, not only the one it uses now.
- Notifications sit in the sidebar with the same spacing as the other pages.

## [1.1.0] - 2026-12-06

Your ksamods.gg account in the app: ratings, follows, instances on your account, and packs.

### Added
- Discover shows each mod's rating from ksamods.gg and its downloads, and sorts by "Best rated".
  Rate a mod from 1 to 5 with a short review from its page (`ksamods rate <mod> <1-5>
  [--review <text>]`, `--remove`); `ksamods show` prints the rating.
- Follow a mod from its page to hear about its new releases (`ksamods follow`, `unfollow`,
  `follows`). Your ksamods.gg notifications are in the sidebar with the unread count
  (`ksamods notifications [--read]`).
- Keep an instance on your ksamods.gg account from its menu: its mods and versions, profiles,
  loader and game settings. "From ksamods.gg" sets it up on another computer as a new instance
  (`ksamods sync list | push | pull | delete`).
- Publish an instance's enabled mods as a pack, or the next version of your pack, from its menu.
  ksamods.gg checks it and opens the pull request under your GitHub account
  (`ksamods pack publish`).
- Mod crash hints, off until you turn them on in Settings: when a launch fails, the mod it points
  at, its version, the game version and your other enabled mods go to ksamods.gg, without your
  account, so the mod's authors see it (`ksamods settings set crash-hints on`).

## [1.0.0] - 2026-12-06

Mod profiles, a conflict report, 3D vehicle previews, save details, presets, screenshots, and a
language setting.

### Added
- Mod profiles: save which mods are on in an instance under a name, and switch to it in one step
  from the Mods tab (`ksamods profile list | save | apply | delete`).
- A conflict report in the Mods tab lists the parts, materials and textures that two or more
  enabled mods define or change, in load order, with the one that probably wins
  (`ksamods conflicts`).
- Preview any vehicle in 3D, from an instance or from Discover. It's built from your own game
  install and the instance's mods; no game files ship with the app. Drag to turn it, scroll to
  zoom. Vehicles in an instance show a small picture.
- Saves show their in-game time and which craft are where (`ksamods saves show <name>`
  lists each vessel with where it is and its mass).
- Game settings presets: save an instance's graphics, controls and sound settings under a name
  and apply them to any instance from the Launch options tab (`ksamods preset list | save |
  apply | delete`).
- A Screenshots tab for each instance (`ksamods screenshots`). Deleting an instance copies its
  screenshots to Pictures/Kitten Space Agency first.
- A language setting in Settings > Appearance (`ksamods settings set language <code>`). The
  README says how to add a translation.
- Disk usage in Settings: how much space the mod store, loaders, backups and caches take, and a
  Clean up button that deletes releases no instance uses, empties the caches and deletes old
  backups (`ksamods disk [--clean]`).

## [0.1.4] - 2026-12-06

Vehicles and saves: install shared ones, share your own, and rename them safely.

### Added
- Discover has Vehicles and Saves tabs with what's shared on ksamods.gg. Install puts the mods it
  needs into the instance first, then the vehicle or save (`ksamods vehicles find`,
  `ksamods vehicles install <id>`, and the same for `saves`). When you already have one with that
  name, yours is never replaced: you pick another name (`--as <name>`).
- Share a vehicle or save through ksamods.gg from an instance's Saves & vehicles tab
  (`ksamods vehicles share <name>`). ksamods works out which of your mods it needs, uploads it,
  shows ksamods.gg's checks and publishes it. Sign in once with a code you confirm in your browser
  (`ksamods share login`).
- An instance's Saves & vehicles tab lists them, with Rename and Open folder. Renaming changes the
  folder and the name the game shows together (`ksamods saves rename <from> <to>`,
  `ksamods vehicles list`).
- `ksamods://mod/<id>` links open the mod's page in the app.
- Starting the app again brings the open window forward instead of opening a second one, and
  passes a `ksamods://` link to it.

## [0.1.3] - 2026-12-06

### Fixed
- The Playing card in the sidebar fills the sidebar's width.
- The loader and mod count under the instance's name stay on one line ("Auto loader · 4 mods");
  a long loader name is cut short instead of wrapping.

## [0.1.2] - 2026-12-06

A new look for the whole app, and a few new things to do with instances.

### Added
- A first-run setup in three steps: find the game and the library folder, bring in the mods that
  are already in the game (copied into a new instance, or left where they are), then start from
  Discover or from a pack. "Skip setup" keeps the defaults.
- Duplicate an instance: same mods, versions and enabled state, saves and settings
  (`ksamods instance duplicate <from> <to>`).
- Choose the mod loader version per instance, or leave it on Automatic
  (`ksamods instance loader <name> [loader@version]`).
- Copy an instance's settings (graphics, controls, sound) to the game without mods
  (`ksamods instance copy-settings <name>`). The game's old settings file is kept as
  `settings.toml.ksamods-backup`. This is the only time ksamods writes to the game's own profile.
- Move the library to another folder from Settings (`ksamods settings set library <dir> --move`);
  instances and backups come along.
- When a launch fails, the instance shows which mod is the likely cause, with buttons to disable
  it and play again, open the log, or report it to the mod's author.
- After an install, a notice with Play and Undo.

### Changed
- New look: a sidebar with the instance you're playing and a Play button; Discover with tabs,
  sorting, tag filters and a card grid; mod pages with Overview, Changelog and Versions tabs; an
  install plan that shows sizes and checks before anything changes; and install progress.
- The Instances page has tabs for Mods, Log, Backups and Launch options. Mods shows updates and
  what's new in them; Log has level filters, search, follow and copy; Backups shows what each
  backup holds and its size.
- Packs are cards with their mods, size, and a warning when a pack pins older releases.
- Tasks are grouped by day and open to show what happened.
- Settings are grouped into cards.
- Backups are now kept by age instead of by count: 30 days by default, set in Settings or with
  `ksamods settings set backups-days <days>` (0 keeps them all).
- Deleting an instance also deletes its backups.

## [0.1.1] - 2026-12-05

### Fixed
- Windows: the app no longer flashes console windows while it looks for the game or links mods.
- The running-task count next to Tasks in the sidebar is no longer cut off.

### Added
- Backups. Before an update or removal replaces mods, and before the loader version changes,
  ksamods saves the instance's saves, vehicles and mod list. The newest 5 are kept
  (`ksamods settings set backups-keep <n>` to change). Restore or delete them from the new Backups
  tab, or with `ksamods backup list | create | restore | delete`. A restore puts saves and vehicles
  back and reinstalls the backed-up mods; it makes a backup of the current state first.
  Two backups made within the same second are kept in the right order, so trimming old backups
  never removes the newest one.

### Changed
- The instance log is easier to read: a fixed-width font, wrapped lines, and the time, level and
  message in columns, with errors and warnings in color.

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

[0.1.1]: https://github.com/ksamods-gg/ksamods-desktop/releases/tag/v0.1.1
[0.1.0]: https://github.com/ksamods-gg/ksamods-desktop/releases/tag/v0.1.0
