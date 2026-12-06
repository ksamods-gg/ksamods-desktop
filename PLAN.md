# PLAN.md — ksamods.gg desktop content manager
 
A desktop content manager for Kitten Space Agency (KSA), written in Rust on [GPUI](https://gpui.rs/) with [GPUI Kit](https://gpui-kit.com/).
It does what Borea (github.com/KSAModding/Borea) does, and it is the desktop companion to ksamods.gg.
Name: `ksamods-desktop` (app, config dir, window title). The CLI binary is `ksamods`.
 
## How to work in this repo (read first, Claude)
 
Claude implements the milestones (the owner changed this on 2026-12-05). So:
 
- Work milestone by milestone, in order. Each change stays limited to the current milestone item; no sweeping refactors.
- Only use the dependencies this plan lists. Ask before adding any other dependency or changing the workspace layout.
- Explain non-obvious decisions briefly in the reply, not in long comments.
- The owner publishes as **SafeShows** and doesn't want their real name in the repo. Never put it in code, docs, commits or metadata.
- When reviewing, flag bugs, missing error handling, and differences from the content-index RFCs. Don't rewrite style you merely dislike.
- Tick checkboxes in this file only when the owner says a task is done.
- If a GPUI or GPUI Kit API is uncertain, say so and check the crate's source or docs in `~/.cargo/registry` rather than guessing. The APIs move fast.
 
## Goal and non-goals
 
**Goal:** a fast, native app that installs and manages KSA mods from the community content index into isolated instances, then launches the game through the mod loader.
 
**Non-goals for v1:**
- Hosting files. Releases come from GitHub or the host the author chose, which is the same rule ksamods.gg follows.
- Steward and moderation tools. Those stay on GitHub and ksamods.gg.
- macOS. Target Windows first and Linux second; macOS only if it comes for free.
- Full Linux parity. Linux builds and tests run in CI so `core`, `index` and `store` stay cross-platform. Finding and launching the game on Linux is best effort.
 
## Source of truth
 
- The content index format is defined by the RFCs in `KSAModding/content-manager-design` (`rfcs/`). Vendor them into `docs/rfcs/` as a git submodule or subtree, and read the relevant RFC before implementing anything that touches listings, releases, dependencies, packs or index status.
- Data comes from one snapshot: `https://ksamodding.github.io/content-index-releases/v1/index.json` (about 4.6 MB). It has `snapshot_version`, `sources` (the commits of `content-index` and `content-index-releases`) and `listings[]`, each with `authored`, `releases[]` and `downloads`. Don't read the two repos directly.
- The RFCs that matter most: 0031 (metadata, dependency kinds, loader), 0033 (index), 0017 (game version compatibility), 0067/0112 (per-platform launch and downloads), 0078 (releases that are gone), 0080 (packs).
- Use Borea as a behaviour reference: what it does and how it handles edge cases. Don't treat it as code to port, because it is C#/Avalonia, MIT-licensed.
 
## Architecture
 
Cargo workspace. Keep the UI thin, and put all logic in crates that compile and test without a window.
 
```
crates/
  core/      # domain types, dependency resolver, install planner. No I/O.
  index/     # fetch, cache and parse index.json; HTTP + JSON
  store/     # filesystem: library, instances, shared mod store, backups
  game/      # find the game install, read its build, mod loader handling, launch, logs
  ops/       # shared operations (install, remove, launch) the cli and app call; returns data and events, never prints
  cli/       # `ksamods` binary (clap) over ops
  app/       # GPUI Kit desktop app; calls the same services as cli
```
 
## UI stack: GPUI + GPUI Kit
 
- **One UI dependency.** `crates/app` depends on `gpui-kit` only, pinned exactly (e.g. `gpui-kit = "=0.12.0"`; check crates.io for the current version first). GPUI Kit pins the matching GPUI release and re-exports it, `gpui-base`, `gpui-component` and the assets, so you don't need to list them separately.
- **Never add `gpui`, `gpui_platform` or `gpui-component` as separate dependencies, and never pull in another GPUI distribution** (zed git, gpui-box, forks). Rust treats types from two GPUI packages as different types even when they look identical, so mixing them breaks the build in confusing ways.
- Imports: `use gpui_kit::*;` is GPUI itself; styled widgets are under `gpui_kit::component::…`, unstyled behaviour under `gpui_kit::base::…`. Use the styled `component` layer (on by default). Drop down to `base` only for a custom widget that needs it.
- Entry point:
```rust
fn main() {
    gpui_kit::application().run(|cx| {
        gpui_kit::init(cx);
        // gpui-kit doesn't quit when the last window closes; the app does.
        cx.on_window_closed(|cx, _| if cx.windows().is_empty() { cx.quit() }).detach();
        // open_window wraps the view in a Root itself: return app content, not a Root.
        gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| cx.new(|_| Shell))
            .expect("failed to open window");
    });
}
```
(Checked against gpui-kit 0.12.0, which pins `gpui-pre` 0.3.15.)
- GPUI model: each screen is an `Entity` that implements `Render`; state lives in entities, and changes go through `cx.notify()` / `cx.emit()`. Keyboard shortcuts are `actions!` bound in a keymap. The service crates are synchronous: blocking HTTP (`ureq`, rustls) and `std::fs`, with no tokio. The app runs them inside `cx.background_spawn(...)` and updates entities from `cx.spawn`; the CLI calls them directly. Parallel downloads use `std::thread::scope`. Don't block the UI thread.
- Long lists (Discover, mod lists, logs) use virtualized lists (`uniform_list` or the kit's list/table components), never a `div` with 1000 children.
- Use the kit's headless UI-test helpers (`gpui_kit::test`) for app-level tests of key flows such as install and launch.
- GPUI and the kit are pre-1.0 and break between releases. Upgrade on purpose, one version at a time, in a separate commit. Before writing UI code, read the kit's examples and docs.rs for the pinned version.
- Linux needs system libraries for GPUI (Wayland/X11, fontconfig, Vulkan drivers). List them in the README once they are confirmed.
 
Rules:
- `core` has no I/O and no async. Everything in it has unit tests.
- Each operation is described by a **plan** before anything runs: a list of add, remove and change steps that are shown to the user and then executed. This gives dry-run, conflict detection and clear UI for free.
- Writes are atomic: write to a temp file, then rename. An install that fails halfway rolls back.
- One process lock per library, so the CLI and the app don't run conflicting operations at the same time. Use `std::fs::File::try_lock` (Rust 1.89 or later) on `<library>/.lock`, held only while an operation that writes runs. Reads take no lock. If the lock is busy, fail at once with "another ksamods operation is running" rather than waiting.
- Other suggested crates (confirm before adding): `serde`, `serde_json` (index), `toml` (settings, instance.toml), `ureq` (rustls), `clap`, `semver`, `sha2`, `zip`, `directories`, `tracing`, `thiserror` / `anyhow` (anyhow in binaries only).
 
## Data layout
 
```
<app dir>/                      settings.toml, index cache, logs, mod loaders
                                (%LOCALAPPDATA%\ksamods-desktop on Windows, not Roaming; ~/.local/share/ksamods-desktop on Linux)
<library dir>/                  (movable; the app asks on first launch, with local app data as the default; the CLI uses that default or --library)
  store/<mod-id>/<version>-<sha12>/  shared mod store: one copy per release, plus its snapshot
  instances/<name>/
    instance.toml               format = 1, mods, versions, enabled, pinned, loader, launch args, playtime
    <game data dir>             mods (linked from store), saves, vehicles, settings.toml
  backups/<instance>/...
```
 
`instance.toml` versioning: if `format` equals the current version, parse the file. If it's older, run a migrate function in `store`. If it's newer, stop with "made by a newer ksamods-desktop; update the app". New fields use `#[serde(default)]`, so most changes don't need a format bump.

Store linking follows Borea's behaviour (see `Borea.Storage/Files/DirectoryLinker.cs` and `Mods/ModStore.cs`):
- An instance's mod folder is a directory **junction** to its store entry on Windows (needs no admin or Developer Mode, works across local volumes) and a directory **symlink** on Linux.
- If the link can't be made, the mod gets a private copy instead.
- A mod whose listing says it rewrites its own files always gets a private copy.
- Each store entry has a snapshot. After the game exits, a changed entry is "broken out": it's copied into every instance that links to it, and the mod becomes copy-only from then on.
- Deletes never follow a link.
- A setting turns linking off; turning it off breaks out every link.
 
## Milestones
 
### M0 — Skeleton
- [x] `git init`, `LICENSE` (PolyForm Noncommercial 1.0.0 with a `Required Notice: Copyright <owner>` line)
- [x] Workspace with `rust-version = "1.89"` (needed for `File::try_lock`), CI (fmt, clippy `-D warnings`, test on Windows + Linux). **Status:** done; CI runs on every push
- [x] Vendor the RFCs: `git subtree add --prefix docs/content-manager-design https://github.com/KSAModding/content-manager-design main --squash` (the RFCs end up in `docs/content-manager-design/rfcs/`). Update with `git subtree pull`, same arguments
- [x] `tracing` + `tracing-appender`: one log file per day in `<config>/logs/`, keep 7 days. A panic hook writes the panic and backtrace to the log, then shows the crash and the log location, with an "Open log folder" button
- [ ] `crates/app` with `gpui-kit` pinned; window opens and closes cleanly on Windows and Linux. **Status:** done on Windows; Linux untested
- [x] `rust-i18n` with `locales/en.yml`: every user-facing string in the CLI and app goes through `t!("key")` from the start. Error types in the library crates carry data, and the binaries turn them into text
- [x] Spike: a virtualized list of 500 fake mods with images, scrolling smoothly, plus a text input that filters it
- [x] Spike: a blocking `ureq` fetch of index.json in `background_spawn` that updates an entity, and the window stays responsive

M0 spike findings (2026-12-05, Windows 11, gpui-kit 0.12.0):
- index.json: 62 listings plus 1 delisted entry (it has only `id` and `index_status`, no `authored`), 2 packs, top-level `game_versions`, `tags`, `hosts`. Fetch and parse take 360–700 ms. GitHub Pages sends `ETag` and `Last-Modified`.
- Dependency kinds in use: `required` 46, `recommends` 42, `suggests` 57, `optional` 23, `conflict` 9. So conflicts are real data, and M3 must handle them.
- **ureq has no timeout by default**: one stalled icon host hung the whole icon task. Every request goes through an agent with `timeout_connect` 10 s and `timeout_global` 30 s.
- GPUI's default HTTP client is a no-op, so `img("https://…")` shows nothing. Load images from cached files; GPUI guesses the format from the bytes, so `<sha256>` with no extension works.
- Icon hosts fail: i.imgur.com answers 429. The cache must remember a failure and not retry it for every row.
- `uniform_list` with 500 rows and icons scrolls smoothly, and the gpui-component `Input` filter updates on each keystroke. CJK text renders.
- Closing the window logs a few `ERROR: Invalid window handle` lines from GPUI's Windows backend. They're harmless; filter them out of the log in M5 if they get noisy.
- Linux is untested; it needs CI or a Linux machine.
 
### M1 — Read the index (CLI only)
- [x] Types for listing, release, dependency and pack, following the RFCs
- [x] Fetch and cache index.json; refresh with ETag / If-Modified-Since; reject an unknown `snapshot_version`. Refresh on start, on demand (`ksamods refresh` / a Refresh button), and before any install or update plan if the cache is older than 15 minutes; `--offline` skips the check. Don't refresh on a timer
- [x] `ksamods search <query>`, `ksamods show <mod-id>`, `--json` on every read command
- [x] Release channels from `release_status`: stable / testing / dev

M1 status (2026-12-05), ticked by the owner:
- Types live in `core::model`; parsing, the HTTP client and the cache live in `index`. Each listing and pack is parsed on its own, so one this client can't read goes to `Index::unreadable` instead of failing the whole index. All 63 entries in the live index parse.
- Unknown values for `type`, `release_status`, dependency `kind` and index state become `Unknown` instead of an error (RFC 0031).
- The cache is in `<app dir>/cache/index/` (`index.json` + `index.meta.json`) and is written atomically. A new download is parsed before it replaces the cache. Refresh is a conditional GET (`If-None-Match` / `If-Modified-Since`); a test with a local HTTP server checks the 304 path.
- CLI read commands (`search`, `show`) refresh when the cache is older than 15 minutes, which costs one 304 when nothing changed. If the refresh fails, they fall back to the cached copy and warn. `--offline` skips the network; `refresh` always checks.
- Channels: `--channel stable|testing|dev` on `search`; `show` lists the latest release on all three. Yanked releases and versions that aren't SemVer are never "latest". The channel isn't a saved setting yet; that waits for `settings.toml` (M2).
 
### M2 — Game and instances
- [x] Detect the game install the way Borea does (`Borea.Storage/Game/*InstallCandidateSource.cs`): on Windows, the registry uninstall keys of the game's installer and of the Ahwoo client (HKCU and HKLM, 64- and 32-bit views); on Linux, the Ahwoo manifest under `~/.config/Ahwoo/Manifests/`; also the game folder a found loader is configured with. Fall back to `settings set game <dir>`
- [x] Read the installed game build
- [x] `instance create | list | rename | delete | activate`
- [x] Never touch the game's own profile in Documents/My Games (one exception the owner asked for: copying an instance's settings there, M9)

M2 status (2026-12-05), ticked by the owner:
- Detection finds both installs on this machine (Ahwoo 2026.11.25.5949, installer 2026.10.13.5602), newest first. The build comes from KSA.dll's FileVersion. Linux detection is written but untested.
- "The game folder a found loader is configured with" is left for M4, when loaders are handled.
- `settings show | set | unset` (game, library, channel) are added; the channel setting is now the default for `search`.
- Instances live in `<library>/instances/<name>` with `instance.toml` (format 1). Every change takes the library lock. A library inside the game's profile folder is refused.
 
### M3 — Install, resolve, remove
- [x] Dependency resolver in `core`, using the kinds in RFC 0031: `required`, `optional`, `recommends` (pre-selected but can be deselected), `suggests`, `conflict` (with optional bounds), and `any_of`. Game-build compatibility per RFC 0017 (warn; only "incompatible" blocks)
- [x] Download with sha256 verification (`download.sha256`; fall back to `download.mirrors`); shared store; link into the instance (see Data layout)
- [x] `install`, `remove`, `enable`, `disable`, `pin`, `unpin`
- [x] Conflict handling: stop, explain, offer to remove the mod that conflicts

M3 status (2026-12-05), ticked by the owner:
- New crates, approved by the owner: `sha2` and `zip` (deflate and deflate64 only).
- Resolver (`core::resolve`): `required` and `recommends` come along (`--without` drops a recommendation), `optional` and `suggests` are listed and added with `--with`, `any_of` is met by any member already there or else its first listed member. Conflicts honour their bounds. Compatibility follows RFC 0091, which replaced 0017's table: `game_max` blocks too, and only "unknown" just warns. Yanked and gone (RFC 0078) releases are skipped unless asked for by version. It's greedy with no backtracking: bounds are checked once more at the end, and a clash is reported, not worked around.
- Downloads try the platform archive (RFC 0112), then `download.url`, then each mirror, keep the first whose sha256 matches, and run in parallel. Archives unpack into `store/<id>/<version>-<sha12>/`, which a second instance reuses without downloading.
- Instances get a junction (Windows) or symlink (Linux), or a private copy when linking fails. ksamods records the mods in `instance.toml` and sets their entries in the instance's `manifest.toml` (Core first, dependencies before the mods that need them; the game's own entries and their order are left alone). A failed change puts the instance back as it was. A folder in `mods/` that ksamods didn't put there is never replaced.
- Commands: `install ID[@VERSION]… [--with] [--without] [--remove-conflicting] [--dry-run]`, `remove`, `enable`, `disable`, `pin`, `unpin`, `mods [--json]`; all take `--instance`, defaulting to the active one. Removing a mod something still requires is refused. A conflict stops the plan and names both ways out: remove one, or `--remove-conflicting`.
- Left for later: loaders install at launch (M4); store snapshots and "break out" after the game exits (M4, when ksamods watches the game); the "always copy" rule for mods that rewrite their own files waits until the index carries RFC 0035's `manages` (no listing has it yet); removing dependencies nothing needs any more, and cleaning unused store entries. The plan's "Download" size also counts archives already in the store.
 
### M4 — Launch
- [x] Install the mod loader automatically when a launch needs it; pin a loader version per instance
- [x] Launch with the instance's data dir and launch arguments
- [x] Capture the game log; detect a failed launch or crash and name the mod responsible where the log shows it
- [x] Playtime and last played: process start to exit for launches the app watches. If the app wasn't watching the whole session (closed mid-game, or it crashed), save the start time and settle it from the game log on the next start. Launches under 1 minute don't count
 
M4 status (2026-12-05), ticked by the owner:
- Loaders are driven entirely by their listings, so StarMap and Oxidizer both work with no loader-specific code: `[provides].launch` and `[provides.platform]` (RFC 0067, e.g. `dotnet StarMap.dll` on Linux), `[provides.configure]` for the game path (JSON or TOML, other keys kept), `[provides.instance]` for `-InstancePath` and the variable (RFC 0049). A loader that can't take an instance is refused rather than started on the shared profile.
- The loader comes from the enabled mods' `loader` bounds (two different loaders stop with a message); with no code mods, the loader the most listings use. It's installed into `<app dir>/loaders/<id>/<version>-<sha12>/` and pinned in `instance.toml`; the pin holds until a mod's bounds rule it out.
- `ksamods launch [--instance] [--detach] [-- ARGS]` and `ksamods instance args <name> [ARGS]` (saved per instance). The loader's console goes to `<instance>/Logs/ksamods-launch.log`.
- After the game closes: playtime (sessions under 1 minute don't count), and a crash or failed start is explained from the game's own `*.abnormal-exit.log`, the loader's output and the mods' own logs. A mod is named only when a failure line spells out its id or it's the mod's own log, with a note that this points at the mod but doesn't prove the cause.
- A session the app didn't watch to the end (`--detach`, or ksamods closed) is settled at the next launch from the game log's last write. A launch is refused while the instance's game log was written in the last minute.
- From M3: store entries get a snapshot when unpacked; one the game changed is broken out after the session (every linking instance gets a private copy, the entry leaves the store). From M2: `game` also finds the game through a hand-installed loader's config in `Program Files`.
- Tested on Windows against a fake game folder (StarMap downloaded, configured, started with the instance path; its failure reported). Not yet run with the real game, and Linux is untested.
- Not done: the "linking off" setting (Data layout), and blocking installs while the game runs from that instance.

### M5 — Desktop app v1
- [x] App shell: a Sidebar (the kit's `gpui_kit::component::sidebar`, in gpui-component 0.12.0) for navigation (Discover, Instances, Tasks, Settings), with the selected page beside it
- [x] Discover: search, filters (hide installed, hide incompatible), mod page with description, images and sizes
- [x] Image cache: fetch with `ureq` in `background_spawn`, check the sha256 from the index, and store as `<config>/cache/images/<sha256>`. Show from the file path. Only rows on screen request images. Delete cached files unused for 30 days. Add thumbnails (`image` crate) only if the M0 spike stutters
- [x] Opt-in crash reports, sent to Umami as a `crash` custom event with: app version, OS, panic location (`file:line`), the panic message (truncated, usernames removed from paths) and a short hash of the backtrace so identical crashes can be grouped. The full backtrace stays in the local log; Umami can't hold stack traces. No `sentry` crate
- [x] First-run screen: choose the library folder, plus two separate checkboxes, "Send crash reports" and "Send anonymous usage stats", both off, with a link to the privacy note. Both can be changed later in Settings
- [x] Discover layout: list rows first (`uniform_list`), then a card grid behind a toggle (a `uniform_list` over rows of N cards, with N recomputed on resize)
- [x] Opt-in usage analytics through the self-hosted Umami at `https://insights.ksamods.gg`: a `ureq` POST of custom events to `/api/send` (or the path set in `COLLECT_API_ENDPOINT`). Use the same opt-in prompt and setting as crash reports, and send no personal data: only events like `app_started` (app version, OS) and `mod_installed` (mod id). ksamods.gg is a separate website in the same Umami. The app's website (hostname `desktop.ksamods.gg`) has its ID read at build time from the `KSAMODS_UMAMI_ID` env var (`option_env!`), so it isn't in the repo; a build without it sends nothing
- [x] Instances: mod list with enable/disable/pin, launch button, log viewer
- [x] Tasks panel that shows the running and finished operations
- [x] Toasts for errors; nothing fails silently
- [x] Dark and light theme, following the OS setting by default (and when it changes), with a Light / Dark / System setting
 
### M6 — Updates and packs
- [x] Update one mod or all, with a plan preview
- [x] Modpacks: install as a new instance; pack update keeps pinned and detached mods unchanged
- [x] Export / import a mod list
- [x] Installers: MSI or NSIS on Windows, AppImage or .deb on Linux (cargo-packager or WiX; check what the current cargo-packager supports before choosing). The installer registers `ksamods://` and creates the Start menu and uninstall entries
- [x] Self-update from GitHub releases: download the new installer, check its sha256, and run it. Keep the previous installer in the config dir as the rollback
 
### M7 — Bring in existing setups
- [x] Import the game's shared profile into a new instance (copies the mods; load order and enabled state preserved)
- [x] Scan for unmanaged mod folders; adopt them by matching archive hashes to index releases
 
### M8 — Saves, vehicles and ksamods.gg integration
- [x] Automatic backups before risky operations (update, pack update, remove, loader change): zip the instance's saves, vehicles and `instance.toml`. Mods are not backed up, since they come back from the store or the index. Restore and delete. Keep the newest 5 per instance (a setting)
- [x] Safe rename of saves and vehicles (folder plus `meta.toml`). Validate as the user types and block with a clear message when the name is taken, has characters Windows can't use (`\ / : * ? " < > |`, same rule on Linux), has trailing dots or spaces, or is a reserved name (CON, NUL, …). Never rename implicitly
- [x] `ksamods://` deep links, registered by the installer (`ksamods://mod/<id>` opens the mod page; an "Install" button on ksamods.gg opens the app)
- [x] Single instance with handover (behaviour reference: Borea `SingleInstance/Handover*`). The running app listens on `127.0.0.1:<random port>` and writes the port and a random token to the config dir. A second process sends its arguments with the token, then exits. The receiver accepts only `ksamods://` URLs and focuses its window. If nothing answers, the second process starts normally. Build this early, because double-starting the app hits it too.
- [x] GitHub device-flow sign-in; share a vehicle or save via ksamods.gg (follow RFC 0085 once it is settled)
 
### M9 — Redesign (owner's mockups, 2026-12-05)
The owner's 16 mockups set the look and add features. New operations still go into the CLI first.
- [x] Shell: sidebar "Playing" card (instance switcher, loader and mod count, Play, install progress), version and update state at the foot, page headers with a subtitle, tab counts
- [x] Discover: search with Ctrl+F, sort (recently updated, name), filters menu, tag chips, "N of M shown", "Installed in" pill with Open, inline install progress, restyled grid cards; Packs as cards with their mods and a warning when a pack pins older releases; Vehicles and Saves tabs (empty until ksamods.gg sharing, M8)
- [x] Mod page: breadcrumb, Overview / Changelog / Versions tabs, image gallery with thumbnails, side panel with Install, an "Into" instance picker, details and links
- [x] Install plan dialog: each mod with what happens to it, the checks (game build, conflicts, backup), download and disk size
- [x] Instances: list cards, header actions (Open folder, more menu, Play), Mods table with filter, "Check for updates" and "Add mods", the loader shown as a managed row; an "updates ready" banner; a launch-failed card (disable the mod and play, open the log, report to the author)
- [x] Log tab: level filter chips with counts, search, follow, copy, open file, reload
- [x] Backups tab: a table (what it contains, size, open folder); backups kept by age (a setting, default 30 days) instead of by count
- [x] Launch options tab: loader choice, launch arguments, duplicate, export, delete
- [x] Copy an instance's game settings to the game without mods: only `settings.toml`, the game's old one kept as `settings.toml.ksamods-backup`, after a confirm (the one write to the game's own profile; owner OK'd 2026-12-06)
- [x] Tasks: grouped by day, expandable rows with the instance and time, "Clear finished", an empty state; toasts with Play and Undo
- [x] Settings: sectioned cards, "Move..." for the library (takes instances and backups along), a segmented theme switch
- [x] First run: a three-step wizard (find the game, bring in your mods, pick a starting point)

### M10 — Game settings presets (owner's pick, 2026-12-06)
- [x] Save an instance's `settings.toml` (graphics, controls, sound) as a named preset in `<library>/presets/`, apply it to any instance (its old file kept as `settings.toml.ksamods-backup`, refused while the game runs from it), list and delete presets. CLI `ksamods preset list | save | apply | delete`, then a "Settings presets" row in the Launch options tab

### M11 — Screenshot gallery (owner, 2026-12-06; behaviour reference: Borea `Screenshots`)
- [x] The game writes `ksa_<yyyyMMdd_HHmmss>_<width>x<height>.png` into `exports/screenshots/` of the profile, so of each instance. List them newest first (png, jpg, jpeg; time and size from the name, else the file's time), CLI `ksamods screenshots`, then a Screenshots tab in the instance with thumbnails, open and open folder
- [x] Deleting an instance first copies its screenshots to `Pictures/Kitten Space Agency/<instance>`, never overwriting a file there

### M12 — Language setting (owner, 2026-12-06)
- [x] A language setting (app and CLI) that loads extra locale files next to `en.yml`, falling back to English for missing keys. No translations ship yet; they come from the community

### M13 — 3D vehicle preview (owner, 2026-12-06)
- New crates, approved by the owner: `roxmltree` (part definitions), `gltf` (models), `ktx2` and `ruzstd` (the game's textures are BC1/4/5/7 in KTX2 with Zstandard, which wgpu uploads as is), `wgpu` 30 (the version GPUI already uses), `image` 0.25 (GPUI's own, to hand it the preview's frames without encoding them)
- [x] Render a vehicle with `wgpu` and `gltf` (owner OK'd both) from the game's and the mods' part models (`.glb`, KTX2 textures), drag to rotate. Shown for an instance's vehicles and for shared vehicles in Discover (parts the instance lacks drawn as boxes). Models are read at runtime from the player's own game install and mods; no game data ever ships with the app or goes into the repo (owner, 2026-12-06)

### M14 — Mod conflict report (owner, 2026-12-06)
- [x] Mods sit in their own folders, so they never overwrite each other's files; they clash on game data. List each Id (part, subpart, material, texture, ...) that two or more of an instance's enabled mods define or patch (`Modify`), with the mods in load order (`manifest.toml`) and the last one marked as the likely winner. The winner is a guess until checked against the game. A mod patching only the game's own data isn't a clash. CLI `ksamods conflicts`, then a section in the Mods tab

### M15 — Mod profiles (owner, 2026-12-06)
- [x] Save the on/off state of an instance's mods under a name (in `instance.toml`), apply it later: the mods it names are switched as saved, mods installed since stay as they are. List and delete. CLI `ksamods profile list | save | apply | delete`, then a row in the Mods tab

### M16 — Save details (owner, 2026-12-06)
- [x] Read each save's `universe.xml`: in-game time, star system, and each vessel with where it is. CLI `ksamods saves show <name>`, then shown under each save in the Saves & vehicles tab

### M17 — Disk usage (owner, 2026-12-06)
- [x] How much the store, backups and caches take, in Settings. "Clean up" deletes store releases no instance uses, the caches (listing images, vehicle pictures, the index cache) and backups older than the age setting, after a confirm. CLI `ksamods disk [--clean]`

### Release 1.0.0
- [x] After M14 to M17: bump to 1.0.0, CHANGELOG entry covering M10 to M17

### ksamods.gg integration (owner, 2026-12-06)
The site gained `https://ksamods.gg/api/app/v1/` for these (ksamods.gg repo, `routes/desktop-api.php`), signed in with the share sign-in's token.

### M18 — Ratings
- [x] Each mod's average rating and count from ksamods.gg, shown in Discover (rows, cards, mod page) beside the downloads; sort by rating. Rate a mod 1 to 5 with an optional review, change or remove it. CLI `ksamods rate <mod> <1-5> [--review <text>] | --remove`, rating shown in `ksamods show`

### M19 — Follows and notifications
- [x] Follow a mod from its page (`ksamods follow <mod>`, `ksamods unfollow <mod>`, `ksamods follows`). The site's notifications (new releases of followed mods, replies) in the app: a count in the sidebar and a list that opens each one on the site; mark all read. CLI `ksamods notifications [--read]`

### M20 — Instance sync
- [x] Keep an instance on your ksamods.gg account: its mods with versions and on/off, profiles, loader and `settings.toml` (owner: game settings too). Get it on another PC as a new instance, which downloads the mods. CLI `ksamods sync list | push [-i] | pull <name> [--as <name>] | delete <name>`, then in the instance's menu and the new instance dialog

### M21 — Publish packs
- [x] Publish an instance's enabled mods as a pack, or the next version of your pack, with the same form as the site (id, version, name, authors, abstract, description, changelog, license, tags, forum thread, repository, game min, icon) inside the app (owner: full form in the app). The site opens the pull request under your GitHub account. CLI `ksamods pack publish [-i] --id ... --version ...`

### M22 — Mod crash hints
- [x] A new setting, off by default: "Send mod crash hints". When a launch fails and the app blames a mod, send that mod's id and version, the game version and the other enabled mods (`id@version`), no account. Mod managers see them on the site's My mods page. CLI `ksamods settings set crash-hints on|off`

### Release 1.1
- [x] After M18 to M22: 1.1.0 with a CHANGELOG entry covering M18 to M22; 1.1.1 and 1.1.2 for the Windows app icon, every mod loader in the loader menu, the sidebar and the window title

### More ksamods.gg (owner, 2026-12-06)
The site side is in the ksamods.gg repo; it also shows public crash reports on mod pages and has a desktop app page.
- New crate, approved by the owner: `tungstenite` 0.30 (live notifications, over the rustls already built)

### M23 — More links
- [ ] `ksamods://pack/<id>`, `ksamods://vehicle/<id>`, `ksamods://save/<id>` open them in Discover; `ksamods://instance/<id>` opens a shared instance (M24). The site's "Open in ksamods" buttons use them

### M24 — Shared instances
- [ ] Share an instance kept on the account on a public page (mods with versions, profiles and loader; not game settings or launch arguments); stop sharing. Anyone sets one up as a new instance from its link. CLI `ksamods sync share <name>`, `sync unshare <name>`, `sync get <id|url>`; "Share on ksamods.gg" in the instance's menu, Share / Stop sharing in "From ksamods.gg"

### M25 — Live notifications
- [ ] While signed in, stay connected to ksamods.gg's Reverb server (`GET /api/app/v1/realtime`, Pusher protocol) and refresh notifications the moment one arrives; reconnect with backoff, and keep the 15-minute poll. CLI `ksamods notifications --watch`

### Later / maybe
- Nothing yet.
 
## Open questions
 
- [x] Which mod loaders to support at launch, and how each one is told which data dir to use. **Answer:** every `mod-loader` listing in the index whose `[provides]` says how to install and start it and how to pass the instance (flag or variable). Today that's **StarMap** and **Oxidizer**; ones added later work without a new release. The enabled mods' `loader` bounds pick the loader, else the instance's pin, else the one most mods use; an instance whose mods need two different loaders can't launch. Any loader can be pinned from the instance's loader menu or `ksamods instance loader`
- [x] Privacy note covering crash reports and analytics (what is sent, where it goes, how to turn it off). **Answer:** [ksamods.gg/privacy](https://ksamods.gg/privacy) covers crash reports, usage stats and mod crash hints; all three are off until turned on during setup or in Settings
- [ ] Whether GPUI Kit is stable enough on Windows and Linux. The M0 spikes answer this; if they fail, rethink the UI before M5
- [x] Which GPUI Kit components cover Discover (grid of cards), mod page (Markdown description) and log viewer. **Answer:** the kit's own components cover all three; Discover, the mod page and the Log tab are built with them

## Decisions

- Data source: index.json only (see Source of truth). No ksamods.gg API in v1.
- Store linking: same as Borea (see Data layout).
- License: PolyForm Noncommercial 1.0.0. The code is source-available, not OSI open source: commercial use is not allowed, and the copyright notice must be kept.
- Linux: CI-tested, best effort.
- Repo: https://github.com/ksamods-gg/ksamods-desktop.
- Name: `ksamods-desktop`; CLI `ksamods`.
- Async: no tokio. Sync service crates, run from `background_spawn` in the app.
- Library dir: chosen on first launch, defaulting to local app data (`%LOCALAPPDATA%` / `~/.local/share`). Not Documents, because OneDrive sync clashes with junctions.
- RFCs: git subtree at `docs/content-manager-design/`.
- Library lock: `File::try_lock` for each operation that writes; fail fast when it's busy.
- `instance.toml`: has `format = 1`; refuse files from a newer version.
- Shipping: cargo-packager, every format it makes (NSIS, MSI, .deb, AppImage, Pacman, DMG). Self-update installs itself only from the NSIS installer and the AppImage; the other formats get a link to the release page.
- Deep links and starting twice: hand over to the running app through localhost TCP with a token.
- Logs: kept locally, rotated daily, 7 days kept; a panic hook; crash upload is opt-in.
- Images: our own cache, keyed by sha256.
- Backups: saves, vehicles and `instance.toml`; the newest 5 kept per instance.
- Index refresh: on start, on demand, and before a plan when the cache is older than 15 minutes.
- Analytics: self-hosted Umami at `insights.ksamods.gg`, opt-in, custom events only.
- Crash reports: also sent to Umami, as `crash` events; backtraces stay local.
- Consent: asked on the first-run screen, with two separate checkboxes, both off.
- Code signing: none (dropped 2026-12-05); releases ship unsigned.
- Discover: list rows first, with a toggle to a card grid.
- App layout: a Sidebar for navigation (owner, 2026-12-05).
- Window chrome: a custom app bar (the kit's `TitleBar`) instead of the OS title bar (owner, 2026-12-05).
- Umami website ID: from the `KSAMODS_UMAMI_ID` build-time env var, set as a CI secret; never committed (owner, 2026-12-05).
- Theme: follows the OS, with an override setting.
- Playtime: process time, with the game log as fallback.
- Save and vehicle rename: block invalid or taken names; never rename implicitly.
- i18n: `rust-i18n` with `t!("key")` from M0; English only until translators arrive.
 
## Definition of done (every milestone)
 
- `cargo fmt`, `cargo clippy -D warnings` and `cargo test` pass on Windows and Linux
- Every new operation works from the CLI before it gets UI
- User-facing errors say what happened and what to do next
 
