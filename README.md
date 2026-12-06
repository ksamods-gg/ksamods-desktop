# ksamods-desktop

A desktop mod manager for [Kitten Space Agency](https://ahwoo.com/app/100000/kitten-space-agency) (KSA).
It installs mods from the community content index into separate instances, keeps them up to date,
and starts the game through the right mod loader. It's the desktop companion to
[ksamods.gg](https://ksamods.gg).

Written in Rust on [GPUI](https://gpui.rs/) with [GPUI Kit](https://gpui-kit.com/). Comes with a
command line tool, `ksamods`, that does everything the app does.

## What it does

- **Browse and install mods** from the [community content index](https://github.com/KSAModding/content-index-releases), as a list
  or as cards. Dependencies come along; conflicts and unsupported game builds are caught before
  anything changes, and you see the plan first.
- **Instances.** Each instance has its own mods, saves, vehicles and settings, so a modded career
  never touches the game you play without mods. Duplicate, export and import them, or make one
  from the mods already in your game. Save an instance's game settings as a preset and apply it
  to any other instance. Browse each instance's screenshots; deleting an instance keeps them in
  your Pictures folder.
- **Mod profiles.** Save which mods are on in an instance as a named profile and switch between
  them in one step. A conflict report lists the parts, materials and textures that two mods
  both define or change, and which one probably wins.
- **Packs.** Make a new instance from a tested set of mod versions.
- **Updates.** Update one mod or all of them, read what's new first, and pin the ones you want to
  keep where they are.
- **Vehicles and saves.** Install shared ones from [ksamods.gg](https://ksamods.gg) with the mods
  they need, rename your own safely, and share them after signing in to ksamods.gg. Preview any
  vehicle in 3D first, drawn from your own game's files (none ship with the app). Each save shows
  its in-game time and where its vessels are.
- **Backups.** Saves, vehicles and the mod list are backed up before an update or removal replaces
  anything. Restore one with a click.
- **Play.** The right mod loader is fetched and set up for the instance. If a launch fails, the app
  points at the mod most likely to blame.
- **Your ksamods.gg account.** Rate mods and follow them, with your notifications in the app as
  they arrive. Keep an instance on your account and set it up on another computer, share it on a
  public page anyone can set it up from, and publish an instance's mods as a pack. The site's
  "Open in ksamods" buttons open mods, packs, vehicles, saves and shared instances in the app.
- **Disk usage.** Settings shows what the mod store, backups and caches take up, and cleans up
  releases no instance uses, the caches and old backups.
- Every download is checked against its sha256, and a release is stored once and shared by every
  instance that uses it.

ksamods never changes the game's own profile in Documents, with one exception you have to ask for:
copying an instance's settings to the game.

## Install

Download the installer for your system from
[Releases](https://github.com/ksamods-gg/ksamods-desktop/releases/latest):

| System | File |
|---|---|
| Windows | `ksamods-desktop_<version>_x64-setup.exe` (or the `.msi`) |
| Linux | `.AppImage`, `.deb` or `.tar.gz` |
| macOS (Apple Silicon) | `.dmg`, best effort |

Windows is the main target. On Linux, building and the mod tools work; finding and starting the
game is best effort. The app updates itself when a new release is out.

The installers aren't code-signed yet, so your system warns the first time:

- **Windows:** SmartScreen says "Windows protected your PC". Click **More info**, then
  **Run anyway**.
- **macOS:** if it won't open, go to System Settings → Privacy & Security and click
  **Open Anyway** next to ksamods.

On first start, a short setup finds the game, picks where your instances live, and offers to bring
in the mods you already have.

## The `ksamods` command line tool

The installers put `ksamods` next to the app. A few examples:

```sh
ksamods search map                    # search the index
ksamods instance create Career        # a new instance
ksamods install DeltaVMap             # into the active instance, with what it needs
ksamods update                        # everything that has a newer fitting release
ksamods launch                        # start the game for the active instance
ksamods pack install <pack-id>        # a new instance from a pack
ksamods vehicles install <id>         # a shared vehicle, with the mods it needs
ksamods share login                   # sign in to ksamods.gg, to share
```

`ksamods --help` lists every command, and `ksamods <command> --help` explains one.

## Translations

All text is in [`locales/en.yml`](locales/en.yml). To add a language, copy it to
`locales/<code>.yml` (for example `de.yml`), translate the values and keep the keys and the
`%{...}` placeholders as they are, and set `language.name` to the language's own name. Anything
left out shows in English. Pick it in Settings, or with `ksamods settings set language <code>`.

## Privacy

Crash reports, anonymous usage stats and mod crash hints (which mod a failed launch points at, for
its author) are all off unless you turn them on, during setup or in Settings. What is sent and why: [ksamods.gg/privacy](https://ksamods.gg/privacy).

## Build from source

You need Rust 1.89 or newer.

```sh
cargo build --release -p ksamods-desktop -p ksamods-cli
```

The binaries land in `target/release/` (`ksamods-desktop` and `ksamods`). On Linux, install the
system libraries first:

```sh
sudo apt-get install libxkbcommon-x11-dev libwayland-dev libfontconfig-dev \
  libx11-xcb-dev libxcb1-dev libvulkan-dev libssl-dev
```

Before sending a change, run what CI runs:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

The code is split into crates under `crates/`: `core` (index model and dependency resolution),
`index` (fetching and caching the index), `store` (library, instances, backups), `game` (finding
the game), `ops` (the operations both front ends share), `cli` and `app`. The user-facing text is
in `locales/en.yml`.

[PLAN.md](PLAN.md) has the roadmap and [CHANGELOG.md](CHANGELOG.md) what changed in each release.

## License

[PolyForm Noncommercial 1.0.0](LICENSE): free to use, change and share for any noncommercial
purpose.
