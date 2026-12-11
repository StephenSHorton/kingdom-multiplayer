# kingdom-multiplayer

Online co-op for **Kingdom Two Crowns** with more than two players. The game's own online co-op is
built for exactly two monarchs; this mod lets one host run a kingdom with N players, each with their
own crown.

It is a native `version.dll` proxy (Rust, no dependencies) that loads with the game, finds the game's
classes and methods by name at runtime, and keeps the game's own replication. It adds its own
transport, session and router layer underneath it so that more than one remote player can join.

> **Status: in development, not released.** The loader, test rig and transport are done. N-player
> sessions, the host/join flow and the game rules below are still being built. Nothing here is
> ready to play yet.

**AI-assisted.** This project was written with AI assistance (Anthropic's Claude).
**Unofficial:** not affiliated with or endorsed by Raw Fury, Fury Studios, noio or Coatsink.
If the official Kingdom communities don't accept AI-made mods, please don't post or promote this mod
in their official spaces (Discord, forums, Steam discussions). You need to own Kingdom Two Crowns on
Steam. This repository contains none of the game's code or asset files.

- Supported game builds: Steam app 701160, buildid 27314101 (game 2.5.3) and the earlier 27257709
  (see [`TARGET.md`](TARGET.md)). What happens after a game update is under
  [Game updates](#game-updates).
- The decompiled reference used during development (`dump/`) and other people's mods used as
  reference (`ref/`) are local only, gitignored, and never committed or redistributed.

## How it plays

These are the rules the mod is built to (host decides, everyone follows):

- **Online only.** No split screen.
- **Lose together.** The run is lost when **any** player's crown is lost (the game's own co-op
  challenge rule).
- **All aboard.** The boat sails only when every player is aboard.
- **One dog, a steed each.** Only the host gets the dog. Every player gets their own steed, like
  vanilla 2-player mode, special steeds included.
- **Difficulty scales with player count** on the host (configurable, conservative default).
- **Player cap** is configurable; the default is whatever testing shows the game holds up to.

## Install

1. Close Kingdom Two Crowns.
2. Unzip the release anywhere (for example your Desktop).
3. Double-click `Install.bat`. It finds the game through Steam.
   If Windows SmartScreen asks, choose "More info" > "Run anyway".
4. Start the game through Steam as usual.

What the installer does (`tools\install.ps1`):

- finds the game through Steam's `libraryfolders.vdf` (or pass `-GameDir "<folder>"`);
- refuses to run while `KingdomTwoCrowns.exe` is running;
- if the game folder already has a `version.dll` from **another mod**, it stops and says so. Two
  `version.dll` mods cannot run side by side. Remove the other mod first, or run
  `tools\install.ps1 -Force`, which backs it up to `version.dll.kmp-backup-<timestamp>`
  (the uninstaller puts it back). An older kingdom-multiplayer `version.dll` is simply replaced;
- copies `version.dll` into the game folder;
- writes a default `%LOCALAPPDATA%\kingdom-multiplayer\kmp.toml` only if you have none;
- records every file it wrote (with its sha256) and every backup in
  `<game>\kingdom-multiplayer.install.json`.

`tools\install.ps1 -DryRun` prints what it would do and writes nothing.

It never changes the game's own files or your saves. Steam "Verify integrity of game files" does not
remove `version.dll`; use the uninstaller.

## Uninstall

Double-click `Uninstall.bat` (`tools\uninstall.ps1`). It:

- deletes only the files the installer recorded, and only if they are unchanged (a file that changed
  since install is left alone with a warning; `-Force` removes it anyway);
- restores a backed-up `version.dll` from another mod;
- removes `kmp.toml` only if you never edited it;
- with `-RemoveUserData`, also deletes the whole `%LOCALAPPDATA%\kingdom-multiplayer` folder (config,
  logs, and on a developer PC the test rig's profiles and runs).

To go back to vanilla by hand: delete `version.dll` from the game folder.

## Hosting and joining

> **TODO:** to be written when the in-game host/join flow is final (Steam lobby, invites, late join,
> version check between players). Everyone will need the same mod version.

### Host

> **TODO:** steps to host a game.

### Join

> **TODO:** steps to join a friend's game.

## Configuration

`%LOCALAPPDATA%\kingdom-multiplayer\kmp.toml` (plain `key = value` lines, `#` comments). Changes take
effect on the next game start.

| Key | Default | What it does |
|---|---|---|
| `enabled` | `true` | `false` turns the mod into a plain `version.dll` proxy; the game runs vanilla. |
| `log_max_kb` | `4096` | Rotate `logs\kmp.log` at this size (keeps 3). |
| `mute_audio` | `false` | Mutes the game. For the test rig. |
| `tick_hooks` | `false` | Loader self-test: logs per-second Update counters. (The installer's file sets `false`; a `kmp.toml` the loader writes itself still defaults to `true`, TODO.) |
| `ctl_port` | `0` | Localhost control channel for the test rig (127.0.0.1 only, 0 = off). |
| `player_cap` | TODO | Most players a host accepts. |
| `difficulty_*` | TODO | Host-side difficulty scaling per extra player. |

> **TODO:** final multiplayer keys and defaults land with the host/join UI and the player-count soak.

The environment variable `KMP_DISABLE=1` also turns the mod off for one launch.

## Game updates

The mod never patches game files and finds everything it uses by name when the game starts (the
"contract": a fixed list of classes, methods and fields). After a game update:

- **Known build** (listed in `crates/kmp-loader/data/known_builds.txt`): co-op runs as tested.
- **Unknown build, and every required contract entry is found:** co-op runs, and `kmp.log` warns
  that the build is untested (`build gate: UNKNOWN build ... co-op stays ON`). Everyone in a session
  must be on the same game build: the mod's handshake refuses a player whose game files differ from
  the host's.
- **Unknown build, and any required entry is missing:** co-op is switched off (no co-op hooks are
  installed, host/join are unavailable) and the game runs unmodified. `kmp.log` lists what is
  missing.

## Troubleshooting

- **Log:** `%LOCALAPPDATA%\kingdom-multiplayer\logs\kmp.log`. The game's own log is
  `%USERPROFILE%\AppData\LocalLow\noio\KingdomTwoCrowns\Player.log`.
- **"build gate: UNKNOWN build" in the log:** the game updated to a build this mod version was not
  tested on. If the next lines say co-op stays ON, everything the mod needs was found and co-op runs;
  report problems with the log. **"required missing" / "co-op stays OFF":** something the mod needs
  moved or was renamed; co-op is off and the game runs as vanilla until a mod version supports the
  new build. Set `enabled = false` in `kmp.toml` to keep the mod out of the game entirely.
- **Installer says another mod owns version.dll:** see [Install](#install). Only one `version.dll`
  mod can load.
- **Installer says the game is running:** close it (check Task Manager for `KingdomTwoCrowns.exe`).
- **Game crashes or misbehaves:** set `enabled = false` in `kmp.toml` (or uninstall) and check that
  it goes away, then report it with `kmp.log` and `Player.log` attached.
- **Uninstaller says a file changed:** another tool replaced `version.dll` after install. Remove it
  yourself or run `tools\uninstall.ps1 -Force`.

## Building from source

Requirements: Windows, Rust (stable, `x86_64-pc-windows-msvc`), Python 3, PowerShell 5.1+.

```powershell
# build the loader (target\release\version.dll)
powershell -NoProfile -ExecutionPolicy Bypass -File tools\build.ps1 build --release --package kmp-loader
# install your build into the game (same installer as the release)
powershell -NoProfile -ExecutionPolicy Bypass -File tools\install.ps1
# player release zip in dist\ (builds, runs every check and test; publishes nothing)
powershell -NoProfile -ExecutionPolicy Bypass -File tools\release.ps1
```

`tools\build.ps1` is the only supported way to run cargo here: it serialises builds machine-wide and
runs them at low priority with 4 jobs.

Layout:

- `crates/kmp-loader`: the `version.dll` proxy, own il2cpp bindings and detours, config, logging,
  localhost control channel.
- `crates/kmp-net`: transport and session layer (loopback, localhost UDP, Steam).
- `crates/kmp-rig`: the multi-instance test rig.
- `tools/`: build, install/uninstall, release, contract and game-code overlap checks.
- `docs/`, `research/`: design, protocol and research notes (no game code).

## Testing

- Unit tests: `tools\build.ps1 test --workspace`.
- Installer: `tools\test-install.ps1` runs install/uninstall against a fake game folder, fake Steam
  library and fake mod home in a temp folder.
- No game code: `python -I tools\check_game_code_overlap.py --self-test` compares every tracked file
  against your local decompiler output and checks that `dump/`, `ref/` and `tools-dl/` are ignored.
- In-game: several muted, isolated game instances on one PC through `kmp-rig`; see
  [`docs/TESTING.md`](docs/TESTING.md).

## License

MIT, see [`LICENSE`](LICENSE). Kingdom Two Crowns and its code and assets belong to their owners and
are not covered by this license.
