# Crownkit (kingdom-multiplayer)

**Crownkit** is a mod kit for Kingdom Two Crowns; its first and main mod is N-player online co-op.
The repository, the crates (`kmp-*`) and the install folder keep the name `kingdom-multiplayer`.

**Website:** <https://stephenshorton.github.io/kingdom-multiplayer/> (what it is, screenshots, install).

Online co-op for **Kingdom Two Crowns** with more than two players. The game's own online co-op is
built for exactly two monarchs; this mod lets one host run a kingdom with N players, each with their
own crown.

It is a native `version.dll` proxy (Rust, no dependencies) that loads with the game, finds the game's
classes and methods by name at runtime, and keeps the game's own replication. It adds its own
transport, session and router layer underneath it so that more than one remote player can join.

> **Status: 0.1.3, early testing.** N-player sessions, the rules below and the Steam lobby flow
> are built and tested with several game copies on one PC (up to 12 players joined and walking,
> gameplay up to 6). Two players on two PCs over Steam were tested on 2026-12-11 (join, play,
> leave, rejoin), and three players on three PCs the same day; 0.1.2 fixes the coin bugs that
> session found. Four or more players over Steam are not tested yet; see
> [Known limitations](#known-limitations). Install from the
> [latest release](https://github.com/StephenSHorton/kingdom-multiplayer/releases/latest).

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
- **Player cap** is configurable: default 8, hard limit 12 (`max_players`).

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
- copies the content packs of the release (extra steeds) into
  `%LOCALAPPDATA%\kingdom-multiplayer\packs`. Packs of your own there, and one you changed, are left
  alone;
- writes a default `%LOCALAPPDATA%\kingdom-multiplayer\kmp.toml` if you have none. If you changed
  yours, every line stays, only settings it does not have yet are added (at their defaults), and your
  old file is kept next to it as `kmp.toml.backup-<timestamp>`;
- records every file it wrote (with its sha256) and every backup in
  `<game>\kingdom-multiplayer.install.json`.

`tools\install.ps1 -DryRun` prints what it would do and writes nothing.

**Test versions** have `-test<n>` in the zip name, in the installer's window and in the version that
"Can't join" messages show. Everyone in a session needs the same zip. What is new in one, how to turn
it on and how to go back is in [`docs/TEST-VERSION.md`](docs/TEST-VERSION.md) (`TEST-VERSION.md` in
the zip).

It never changes the game's own files or your saves. Steam "Verify integrity of game files" does not
remove `version.dll`; use the uninstaller.

## Uninstall

Double-click `Uninstall.bat` (`tools\uninstall.ps1`). It:

- deletes only the files the installer recorded, and only if they are unchanged (a file that changed
  since install is left alone with a warning; `-Force` removes it anyway);
- restores a backed-up `version.dll` from another mod;
- removes `kmp.toml` only if you never edited it; one the installer only added settings to is put
  back as it was;
- removes the content packs it installed, but not one you changed and none of your own;
- with `-RemoveUserData`, also deletes the whole `%LOCALAPPDATA%\kingdom-multiplayer` folder (config,
  logs, and on a developer PC the test rig's profiles and runs).

To go back to vanilla by hand: delete `version.dll` from the game folder (or set `enabled = false`
in `kmp.toml`). Your campaign saves are the game's own; the mod never writes them in a different
format, so they keep working without it.

## Hosting and joining

Everyone needs the same mod version and the same game build (Steam keeps the game updated; the
mod refuses a player whose game files differ from the host's). You play through the game's own
online co-op menu; the mod turns that 2-player lobby into an N-player one underneath.

### Host

1. Start (or load) a campaign as usual.
2. Open the game's online co-op option and host, as in vanilla 2-player online play. The mod
   creates a **friends-only** Steam lobby with room for `max_players` (default 8).
3. Invite friends with the game's invite button, or through the Steam overlay (Shift+Tab, then
   right-click a friend > Invite to game). The pause menu's co-op panel shows who is in, for
   example `Ana +2  4/8`.

Players can join while you play. They join one at a time: each new player waits for the
previous one to finish loading the world. When someone leaves, their monarch is removed and their
slot opens for the next joiner.

### Join

1. Accept the Steam invite (or join through your Steam friends list).
2. The game loads the host's kingdom and then lets you pick your look (skin).
3. If the lobby is not a Crownkit game, runs another Crownkit build, has other mods on, or is full,
   the game shows a one-line message ("Can't join: ...") and nothing else happens. Everyone must
   run the exact same Crownkit release ("Can't join: host runs Crownkit X, you run Y.") with the
   same mods turned on.

### Two players on one PC (second copy)

Host or join as usual, then double-click `Start second copy.bat`. It opens a second, windowed
copy of the game with its own saves. That copy starts a campaign of its own and then joins your
game through your copy, over 127.0.0.1 only: no ports are opened and Steam sees no second lobby
member. Close its window to stop. Both copies share the keyboard focus. Not yet tried on two real
PCs: see docs/design/TWO-COPIES-PER-PC.md for what is and isn't tested.

## Turning mods on and off

Press **Esc** (or **Start** on a pad) for the game's menu and pick **Mods**, under Options. Every mod
is listed with On or Off, and so is every content pack you have installed. Press one to switch it;
the line at the bottom says **Restart the game to apply**, because changes count from the next start.
**Back** (or Esc) goes back to the game's menu. It works with the keyboard, the mouse and a pad, like
the rest of the menu.

- The screen writes the `[mods]` and `[packs]` lines of your `kmp.toml` for you. Every other line,
  note and blank line in the file stays as it was.
- The threat director comes on with Coinfall, so while Coinfall is on the director shows On and
  cannot be switched alone.
- While you host or have joined a co-op game the switches are locked: everyone in a session needs the
  same mods on. Switch things off together, before you host or join.

## Configuration

`%LOCALAPPDATA%\kingdom-multiplayer\kmp.toml` (plain `key = value` lines, `#` comments,
`[section]` headers). Changes take effect on the next game start. Only the **host's** `[rules]`
and `[difficulty]` matter in a session.

| Key | Default | What it does |
|---|---|---|
| `enabled` | `true` | `false` turns the mod into a plain `version.dll` proxy; the game runs vanilla. |
| `coop_hooks` | `true` | The co-op hooks. They do nothing until you host or join. `false` = vanilla game (and vanilla online co-op with vanilla players); the **Mods** entry in the menu stays. |
| `max_players` | `8` | Most players a host accepts, host included. Hard limit 12; higher values are clamped. Also the Steam lobby's member limit. |
| `log_max_kb` | `4096` | Rotate `logs\kmp.log` at this size (keeps 3). |
| `mute_audio` | `false` | Mutes the game. For the test rig. |
| `tick_hooks` | `false` | Loader self-test: logs per-second Update counters. |
| `ctl_port` | `0` | Localhost control channel for the test rig and debug commands (127.0.0.1 only, 0 = off). |
| `local_port` | `47390` | Where a second copy on this PC joins the first (127.0.0.1 only, 0 = off). |
| `[mods] coinfall` | `true` | Coinfall, the draft-a-writ mode, in campaigns you start from now on (`[coinfall] opt_in_new`). Turns the threat director on too. |
| `[mods] director` | not set (off) | `true`: the threat director without Coinfall. Also needs `[director] opt_in_new = true`; switching it on in the **Mods** screen sets both (Coinfall likewise sets `[coinfall] opt_in_new`). |
| `[mods] <mod>` | on | `false` turns another mod off: `counter`, `offscreen`, `content` (pack steeds), `riders`, `multiplayer`, `coop-rules`. In co-op everyone needs the same mods on. The **Mods** screen sets these. |
| `[packs] <pack folder>` | on | `false` turns one installed content pack off. The **Mods** screen sets these. |
| `[coinfall] opt_in_new` | `true` | Campaigns you start from now on play with Coinfall. Older ones stay as they are. |
| `[coinfall] reopen_key` | `"e"` | The game never pauses for a draft. **Sprint** puts an open draft away at once (it also goes away by itself when greed come close, when you lose coins or your crown, and at dusk), and a small badge in the top-left corner shows how many drafts wait. This key brings the draft back anywhere in daylight, with the same cards and choice. One letter or digit, or `"f1"` to `"f11"`, not a key the game uses; `"none"` for no key. |
| `[coinfall] reopen_pad` | `"r3"` | The controller button that does the same: `"r3"` (right stick click), `"l3"`, `"view"` or `"none"`. If it is the counter's button, the counter keeps it. With no key and no button, walking back inside your walls brings the draft back. |
| `[coinfall] signal_key` | `"q"` | The crew signal, for the co-op writs: your steed rears and the writ that fits where you stand acts (send a rook from a tower, hitch behind a crewmate, raise a build two crowns stand at). One letter or digit, or `"none"`. If it is the same as `reopen_key`, the reopen key keeps it. |
| `[coinfall] signal_pad` | `"l3"` | The controller button for the signal: `"l3"` (left stick click), `"r3"`, `"view"` or `"none"`. If it is the counter's or the reopen button, that one keeps it. |
| `[director] opt_in_new` | `false` | `true`: campaigns you start from now on play with the director. |
| `[director] tier` | `0` | 0 (Dusk) to 5 (Last Light): how hard; fixed for a campaign once it has started with the director. |
| `[counter] enabled` | `true` | The villager counter: press **Tab** (on a controller **View/Back**, Share on PlayStation) to show it in the middle of the view, again to hide it. |
| `[counter] pad_button` | `"view"` | The controller button for the counter: `"view"`, `"l3"` (left stick click), `"r3"` (right stick click) or `"none"`. The game's controls bind these buttons only to an unused debug action. |
| `[offscreen] enabled` | `true` | Co-op: a small portrait at the screen edge for every player who is off screen. |
| `[offscreen] distance` | `"digits"` | The distance under it: `"digits"`, `"arrow"` or `"off"`; nothing within `near` (24) world units. |
| `[offscreen] dim` | `"palette"` | The portrait's look: `"palette"`, `"dither"` or `"none"`. |
| `[rules] any_crown_loss` | `true` | The run is lost when any player's crown is lost (`false`: vanilla, lost only when every crown is). |
| `[rules] all_aboard` | `true` | The boat sails only when every player is at the sail point. |
| `[rules] extras_host_only` | `true` | Only the host can free the dog (`false`: player 2 keeps vanilla's dog; players 3+ never get one). Steeds are never limited. |
| `[difficulty] enabled` | `true` | Scale enemy waves with the player count. |
| `[difficulty] baseline_players` | `2` | Player count that gets vanilla waves. |
| `[difficulty] wave_per_extra_player` | `0.25` | Extra regular-wave enemies per player above the baseline (0.25 = +25% each). |
| `[difficulty] boss_per_extra_player` | `0.15` | The same for boss waves. |
| `[difficulty] stealer_per_extra_player` | `0.0` | The same for crown stealers (off by default). |
| `[difficulty] max_multiplier` | `2.0` | Upper bound of the wave factor. |

The wave factor is `min(1 + per_extra_player * (players - baseline_players), max_multiplier)`;
with the defaults 4 players get 1.5x regular waves, 6 or more get 2x.

The environment variable `KMP_DISABLE=1` also turns the mod off for one launch.

## Known limitations

- **Real two-PC Steam join not yet verified.** Hosting a real Steam lobby, its tags, the player
  cap and the join gates ran on one PC with one Steam account; packets have never crossed the
  Steam transport between two accounts. The first real test may find problems.
- **Sailing to the next island is not proven with more than two players.** All-aboard blocking
  works; the arrival on the next island and the world re-sync for players 3+ are not done.
- Players 3+ swapping to a different steed at a stable is not proven (each player does have their
  own steed).
- Gameplay (recruiting, building, game over) is tested with up to 6 players; 7-12 players are
  tested joining and walking only.
- No split screen; online only. Everyone must run the same mod version and game build.
- Players running the mod cannot play online with vanilla players (on purpose: the handshake
  refuses them). Set `coop_hooks = false` to play vanilla online co-op.
- The game's own 2-player save records belong to the host and player 2; players 3+ have no
  campaign record of their own.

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
- **"Can't join: that game is not running Crownkit":** the host has no mod or `coop_hooks = false`.
- **"Can't join: host runs Crownkit X, you run Y.":** you and the host run different Crownkit
  builds (X and Y are the version and build id). Everyone installs the same release.
- **"Can't join: mods differ. ...":** you and the host have different mods turned on (a mod turned
  off counts as missing). Turn on or off the named mods in `kmp.toml` `[mods]` to match.
- **"Can't join: game is full (N/N)":** the host's `max_players` is reached.
- **A friend sits in the lobby and then gets the game's "connection failed" message:** they have
  no mod (or `coop_hooks = false`); vanilla players are refused after about 20 s.
- **Joining takes a while:** joins are one at a time; a joiner waits until the previous one has
  loaded the world.
- **Game crashes or misbehaves:** set `enabled = false` in `kmp.toml` (or uninstall) and check that
  it goes away, then report it with `kmp.log` and `Player.log` attached.
- **Uninstaller says a file changed:** another tool replaced `version.dll` after install. Remove it
  yourself or run `tools\uninstall.ps1 -Force`.

## Building from source

Requirements: Windows, Rust (stable, `x86_64-pc-windows-msvc`), Python 3 with Pillow, PowerShell 5.1+.

Peers must run the exact same build: a dll you build yourself has its own build id and cannot join
(or host) players who run the release zip, only others with the same dll.

```powershell
# build the loader (target\release\version.dll)
powershell -NoProfile -ExecutionPolicy Bypass -File tools\build.ps1 build --release --package kmp-loader
# install your build into the game (same installer as the release)
powershell -NoProfile -ExecutionPolicy Bypass -File tools\install.ps1
# player release zip in dist\ (builds, runs every check and test; publishes nothing)
powershell -NoProfile -ExecutionPolicy Bypass -File tools\release.ps1
# the same as test version 1 (dist\kingdom-multiplayer-<version>-test1.zip)
powershell -NoProfile -ExecutionPolicy Bypass -File tools\release.ps1 -Test 1
```

`install.ps1` from the repo installs no content packs: the repo holds their specs, and their sprites
are drawn when a release is built (Python with Pillow).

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
