# Testing on one PC: several game instances

`kmp-rig` starts several copies of Kingdom Two Crowns on this PC. Each copy is muted, windowed and small, and has its own saves. You drive the copies through the mod's localhost control channel. This is how client behaviour is tested without a second PC or Steam account.

## Build and install

```
powershell -NoProfile -ExecutionPolicy Bypass -File tools\build.ps1 build --release --package kmp-loader --package kmp-rig
copy target\release\version.dll <your folder>\version.dll
kmp-rig launch --count 2 --dll <your folder>\version.dll
```

- Use `--package`, not `-p`. PowerShell reads `-p` as its own `-PipelineVariable`.
- Run `kmp-rig.exe` from a copy, for example `%LOCALAPPDATA%\kingdom-multiplayer\rigbin\`, so a running rig does not lock `target\release` for the next build.
- Use only a rig built with the mirror (below). Older rig copies (`final-rc`, `gaps`, `m7-steam`, `repin-27314101`, `rigbin-m5`, `rigbin-m6`, `soak\*\bin`) run the game from the Steam folder and, with `--dll`, overwrite its `version.dll`, which is the player's installed release. Never run them with `--dll`.

### Testing a release zip

`tools\release.ps1 -Test <n>` builds `dist\kingdom-multiplayer-<version>-test<n>.zip` and checks it (`tools\check_release.py`). To run exactly what a player gets, without touching the Steam folder or your own settings:

1. Unzip it into a scratch folder. Make a scratch game folder that holds an empty `KingdomTwoCrowns.exe`.
2. `tools\install.ps1 -GameDir <scratch game> -HomeDir <scratch home>` from the unzipped folder.
3. `kmp-rig launch --dll <copy of the scratch game's version.dll> --seed-home <scratch home> ...`: every instance gets the installed packs in its own `home\packs`. The rig writes its own muted `kmp.toml`; do not pass the installed one with `--extra-toml`, it would undo the rig's settings.
4. `status` shows `build.loader_release` (`<version>-test<n>`) and `loader_full`; `content.packs` shows the packs with their hash and every steed entry.

## The rig's own game folder (mirror)

Rig runs never start the game from the Steam folder. The supervisor keeps its own mirror at `%LOCALAPPDATA%\kingdom-multiplayer\rig-game\` and starts every instance from there (exe path and working folder). The Steam folder is only read: `GameAssembly.dll` for the build check, and the game files to mirror. Its `version.dll` (Stephen's installed release, for example 0.1.0) stays as it is during and after rig runs.

- **Layout:** real folders; every game file is a hard link to the Steam file (same volume; a copy if linking fails). No junctions or symlinks, so deleting inside the mirror never reaches the Steam folder. `rig.log` says how many files were linked and copied.
- **Not mirrored:** the Steam folder's `version.dll*` (installed loader and its backups), `kingdom-multiplayer.*` (the installer's record), `steam_appid.txt`.
- **Our own files in the mirror:** `version.dll` (from `--dll`) and `steam_appid.txt` (`701160`). Each is a new file with one link. The rig also still sets `SteamAppId`/`SteamGameId` in each instance's environment.
- **No writes through a link.** A mirror file is never opened for writing: `--dll` installs by temp file plus rename inside the mirror, and a refresh deletes and relinks. The supervisor refuses to launch if the mirror's `version.dll` has more than one link.
- **Refresh:** `rig-game\kmp-rig-mirror.txt` records the source folder and its `GameAssembly.dll` sha256, and is written last. If the Steam build changes (and is listed in known_builds), or the stamp is missing because a build was interrupted, the next launch rebuilds the mirror and keeps the mirror's `version.dll`. The supervisor then checks that the mirror's `GameAssembly.dll` has the same sha256.
- **`--dll`:** installs into the mirror only and writes `dll.txt` (source, installed path, sha256, previous). Without `--dll`, the mirror's current `version.dll` is used. The first run has no `version.dll` in the mirror, so it needs `--dll`.
- **Proof in every run:** `rig.log` and `isolation.txt` give the Steam folder's `version.dll` sha256 before and after the run. kmp.log's `attached:` line shows `exe=` and `self=` under `rig-game`.
- **Steam updates while a rig runs:** the hard-linked files are open in the running copies, so Steam may not be able to replace them until the run ends.
- **Firewall:** the mirror exe is a new program path for Windows Firewall. The game holds wildcard UDP sockets on ephemeral ports (seen with Get-NetUDPEndpoint), and our UDP and control sockets are on 127.0.0.1. The first live mirror run (run-1797022147) showed no firewall prompt and created no rule for `rig-game`. The Steam path's two allow rules were added by SteamService at install, not by a prompt.

## Commands

| Command | What it does |
|---|---|
| `kmp-rig launch --count N [--ttl 900] [--base-port 47100] [--fps N] [--min-free-gb 12] [--boot-timeout 180] [--settle 15] [--dll <path\to\version.dll>] [--max-players N] [--mods-off <i>:<mod id>,...] [--stamp <i>:<stamp>,...] [--profile-prefix rig] [--foreground]` | Starts a detached supervisor, then waits until every instance reaches the menu: the title menu (`RunningGame`) with a saved campaign, or the biome select screen (`ShowingSplash`) with a fresh profile. Prints each instance's status and the resource figures. |
| `kmp-rig launch --count N [--ttl 900] [--base-port 47100] [--fps N] [--min-free-gb 12] [--boot-timeout 180] [--settle 15] [--dll <path\to\version.dll>] [--max-players N] [--profile-prefix rig] [--extra-toml <file>] [--foreground]` | Starts a detached supervisor, then waits until every instance reaches the menu: the title menu (`RunningGame`) with a saved campaign, or the biome select screen (`ShowingSplash`) with a fresh profile. Prints each instance's status and the resource figures. |
| `kmp-rig launch --count N [--ttl 900] [--base-port 47100] [--fps N] [--min-free-gb 12] [--boot-timeout 180] [--settle 15] [--dll <path\to\version.dll>] [--max-players N] [--mods-off <i>:<mod id>,...] [--profile-prefix rig] [--foreground]` | Starts a detached supervisor, then waits until every instance reaches the menu: the title menu (`RunningGame`) with a saved campaign, or the biome select screen (`ShowingSplash`) with a fresh profile. Prints each instance's status and the resource figures. |
| `kmp-rig launch --count N [--ttl 900] [--base-port 47100] [--fps N] [--min-free-gb 12] [--boot-timeout 180] [--settle 15] [--dll <path\to\version.dll>] [--max-players N] [--profile-prefix rig] [--extra-toml <file>] [--packs <i>:<pack folder>,...] [--foreground]` | Starts a detached supervisor, then waits until every instance reaches the menu: the title menu (`RunningGame`) with a saved campaign, or the biome select screen (`ShowingSplash`) with a fresh profile. Prints each instance's status and the resource figures. |
| `kmp-rig status` | Shows the run phase, then for each instance: PID, whether it is alive, the control-channel `status` reply, and RAM, CPU and GPU memory. |
| `kmp-rig cmd <i> '<json>'` | Sends one request line to instance `i` and prints the reply. |
| `kmp-rig logs <i> [--player] [--tail N]` | Shows the tail of the instance's `kmp.log`, or its `Player.log` with `--player`. |
| `kmp-rig shot <i>` | Captures instance `i`'s window with PrintWindow (no focus change, no input) into `<run>\shot-i<i>-<unix>.bmp`. |
| `kmp-rig kill` | Stops the run. The supervisor kills the instances, restores the registry, re-hashes the save trees and prints `isolation.txt`. If the supervisor is already dead, `kill` cleans up itself. |

`--mods-off 1:counter,1:riders` writes `[mods] counter = false` / `riders = false` into instance 1's kmp.toml, so peers run different mod lists (the R7 handshake log and `mods.net`).

`--stamp 1:stampb` sets `KMP_TEST_BUILD_STAMP=stampb` for instance 1, so it reports another loader build (`status.build.loader_full` = `<version>-stampb` instead of `<version>-<first 8 hex of the dll sha256>`) in its handshake and `kmp_ver` lobby tag. The host then refuses it as ModVersion ("Can't join: host runs Crownkit X, you run Y."), the exact-build rule, with the one mirror dll. The loader honours the env only with a test profile; stamps are 1..32 of `[A-Za-z0-9._]`. Instances without `--stamp` from one dll always match each other.

`--seed-home <dir> --keep-seed-toml` keeps a `kmp.toml` from the seed as it is: no rig header, no `--mods-off`, no `--extra-toml` (test profiles mute the game whatever the file says). That is how a relaunch reads the file the last run's game wrote, e.g. the Mods screen's changes: copy the run's `i0/home/kmp.toml` into `<dir>`. Without the flag the rig writes its own kmp.toml over the seeded one.

Agent note: a launch from a tool shell can hold that tool call open until the detached supervisor exits. Start `launch` as a background task, then use `status`, `cmd` and `kill` from other calls.

## What the supervisor guarantees

- **One run at a time.** It holds the named mutex `Global\kingdom-multiplayer-rig` for the whole run.
- **Never touches a game you are playing.** It refuses to start while any `KingdomTwoCrowns.exe` is running.
- **Only a known build.** It checks the Steam folder's `GameAssembly.dll` sha256 against the `build` lines of `crates/kmp-loader/data/known_builds.txt` (compiled in; TARGET.md names the current pin) and stops if it is not listed. A new pin is one line there plus a rebuilt rig. It then refreshes the mirror (section above) and checks that the mirror holds a `version.dll` of its own.
- **Your loader, not someone else's.** Several agents build different `version.dll`s and the mirror holds one. Pass `--dll <path>`: the supervisor installs it into the mirror only after it holds the rig mutex and has checked that no game runs, verifies the sha256, and writes `dll.txt` into the run folder. Without `--dll` it records the sha256 of the mirror's current `version.dll`. Never copy a `version.dll` into the mirror or the Steam folder by hand.
- **Registry put back.** It exports `HKCU\Software\noio\KingdomTwoCrowns` and restores it after the run. Unity's window settings and the game's PlayerPrefs live there, and all instances share them. `<rig>\registry-pending.txt` records the export until it is restored. If the supervisor crashes, the next run or `kmp-rig kill` restores it.
- **Real saves checked.** It hashes every file under `%USERPROFILE%\AppData\LocalLow\noio` and `Steam\userdata\*\701160` before and after the run. Any change is listed in `isolation.txt`.
- **Each instance gets its own:**
  - `KMP_TEST_PROFILE=rig<i>`;
  - `KMP_CTL_PORT=<base+i>`;
  - `KMP_HOME=<run>\i<i>\home` (logs and `kmp.toml`, with `mute_audio = true`);
  - `-logFile <run>\i<i>\Player.log`;
  - `KMP_WINDOW_POS` (windows are cascaded);
  - `SteamAppId=701160`, so the game does not relaunch through Steam;
  - `-screen-fullscreen 0 -screen-width 960 -screen-height 540`.
- **Memory floor.** It starts instances one at a time, each only after the previous one reached the menu. Before each start it checks that free RAM will stay above `--min-free-gb` (default 12) after about 2 GB more.
- **Audio watched.** It reads each instance's Windows audio session peak once a second. If the peak goes over 0.01 it mutes that session, and it unmutes before the kill, because Windows remembers per-app mute by exe path.
- **Kills only its own processes.** Instances are killed by PID plus process creation time, together with their own child processes (crash handler). Untracked game processes are reported, never killed.
- **One owner per run.** `<run>/owner` names the tree whose `kmp-rig` launched it. `cmd`, `shot`, `kill`, the MCP tools and `drive.py` from any other tree answer `REFUSED` (exit 4); `status` and `logs` only read and always work. `KMP_RIG_OWNER` sets the name by hand. Send ctl requests through these tools, not through your own socket code, or the check is skipped.
- **Auto-stop.** The run stops on `kmp-rig kill`, when the TTL runs out (default 900 s), or when every instance has exited.

Run folders are `%LOCALAPPDATA%\kingdom-multiplayer\rig\run-<unix time>\`. Each holds `rig.log`, `state.txt`, `measure.txt`, `before.txt`, `isolation.txt`, `dll.txt`, `steam-version-dll.txt`, `noio-registry.reg`, and `i<k>\` with `Player.log` and `home\logs\kmp.log`. `rig\current` names the latest run.

## Inside each instance (kmp-loader, test profile)

Isolation turns on only when `KMP_TEST_PROFILE` is set. A normal launch has no profile, so none of this runs. With a profile set, the loader **fails closed**: if any required isolation hook cannot be installed, it ends the process before game code runs. It also fails closed on:
- a bad profile name;
- `KMP_DISABLE=1` or `enabled = false` together with a profile;
- a failed layout check;
- no `il2cpp_init` hook.

| What | How |
|---|---|
| Saves and settings | `UnityEngine.Application.get_persistentDataPath` is detoured to return `%LOCALAPPDATA%\kingdom-multiplayer\profiles\<name>`. Everything managed builds on it: `Filer.folder` (`Release/`), Rewired user data, the purchase cache and the serializer logs. Callers in Assembly-CSharp call this method's own code address (checked in the dump), so one detour covers them. Profiles persist between runs. |
| Steam achievements and stats | The Steamworks.NET `SteamUserStats` wrappers (`SetAchievement`, `StoreStats`, `ResetAllStats`, `ClearAchievement`, `IndicateAchievementProgress`, `UpdateAvgRateStat`, both `SetStat`) return success without calling Steam. The flat `steam_api64` exports are deliberately not hooked: identical thunks are folded (for example `SetAchievement` and `RemoteStorage_FileDelete` share one address). |
| Steam Remote Storage | The game never calls it. Steam Auto-Cloud syncs files in the real `Release/` folder, which test instances never touch. |
| PlayFab (login, cloud saves, user data, analytics) | Cut at the SDK transport: `PlayFabUnityHttp` and `PlayFabWebRequest` `MakeApiCall` and `Simple{Get,Post,Put}Call`. After 1.5 s each call fails the way an offline network does, through the transport's own `OnError` or the caller's error callback, so the game takes its normal offline path. `KMP_PLAYFAB=drop` drops calls silently instead. |
| Unity Services Analytics | `Dispatcher.Flush` is stubbed. |
| Audio | `AudioListener.volume = 0` on every tick, whatever `kmp.toml` says. |
| Background | `Application.runInBackground = true`, so instances without focus keep simulating. |
| Window | `KMP_WINDOW_POS=x,y` moves the process's own window once, without activating it. |
| Frame rate | `KMP_FPS=n` (rig `--fps n`) sets `vSyncCount = 0` and `targetFrameRate = n`, re-applied every 5 s. |

Not covered by the loader:
- **Native Unity writers.** `Player.log` is handled by `-logFile`. `LocalLow\noio\KingdomTwoCrowns\Unity\` is covered by the rig's hash check. PlayerPrefs are covered by the registry restore.
- **The Steam client** rewrites `userdata\<id>\701160\remotecache.vdf` on exit. That is vanilla Steam behaviour, seen in M1.

## Control channel

Line-delimited JSON on `127.0.0.1:<KMP_CTL_PORT>` (or `ctl_port` in `kmp.toml`; 0 means off). Each request is one object per line and gets one reply line: `{"id": <echo>, "ok": true|false, ...}`. Commands marked main-thread are queued and run on the Unity main thread, drained from the `SteamManager.Update` and `Game.Update` hooks. If the game is not ticking, the reply is an error after `timeout_ms` (default 10000).

| cmd | thread | reply |
|---|---|---|
| `ping` | network | `pong`, `pid`, `version`, `ticks`, `profile` |
| `help` | network | the command table |
| `log` `{msg}` | network | writes a marker line into kmp.log |
| `status` | main | `state` (ProgramDirector), `scene`, `players` (P1/P2 slots, `_activePlayers`), `net` (online, world auth, client present/caught up, host/client), `mp_enabled`, `build` (label, gate, sha256), `profile`, `persistent_data_path`, `ticks`, `audio_volume`, `test_stubs` call counts |
| `mods` | network | mods in load order: `id`, `version`, `state` (on/off/failed/disabled/skipped), `detail`, `deps`, `hooks` (targets the mod has a link on); `hook_targets`, `shared_targets`, `players`; `net` (R7): `role`, `mine` (our handshake list + sha256: mods that are on, the debug mod excluded, and `content` too while no pack entry loaded (it is then on only for its probes, whenever debug is on)), `peers` (host: each client's list; client: the host's, as peer 1) with `same_hash` and `diff` (`only_mine`, `only_theirs`, `versions`), `states` (latest MOD_STATE per mod with age), `counters` (sent/received per kind, `dropped_not_on` for messages to a mod that is off here), `refused` (the last 8 mods refusals, newest first, kept after the session ends: host = joiners it refused, client = the host refusing it, with `only_host`, `only_joiner`, `versions`, `more` and the `message` shown), `policy`. `status.coop.mods` has the same object. |
| `counter.state` | main | villager counter (mod 2): `on`, `role` (solo/host/client), `counts` per kind read now from the `Kingdom` sets (`archers`, `builders`, `farmers`, `knights`, `squires`, `pikemen`, `javelin_throwers`, `berserkers`, `ninjas`, `stable_keepers`, `vagrants`, `peasants`; JSON only: `vagrant_camps`, `hermits`, `dogs`, `cats`; `null` = not readable); on a co-op client the counts are the host's latest (2c: `source` "host", `host_age_ms`; the host sends once a second and at once on a join, `sends` counts them), `shown` (cells that would be drawn), `visible`, `hidden_why` (loading screen, menu/transition game state, a client with no or stale (over 5 s) host counts), `position`, `icons` (source sprite and crop per kind), `drawn` (`age_ms` and cells of the last drawn snapshot), `purses` (coin purse rectangles in game pixels from the top-left) and `row_width` (how wide a row may be), `overlay` (the core overlay state); `probe: true` adds the camera/purse probe |
| `mods` | network | mods in load order: `id`, `version`, `state` (on/off/failed/disabled/skipped), `detail`, `deps`, `hooks` (targets the mod has a link on); `hook_targets`, `shared_targets`, `players` |
| `counter.state` | main | villager counter (mod 2): `on`, `role` (solo/host/client), `counts` per kind read now from the `Kingdom` sets (`archers`, `builders`, `farmers`, `knights`, `squires`, `pikemen`, `javelin_throwers`, `berserkers`, `ninjas`, `stable_keepers`, `vagrants`, `peasants`; JSON only: `vagrant_camps`, `hermits`, `dogs`, `cats`; `null` = not readable), `shown` (cells that would be drawn), `visible`, `hidden_why` (loading screen, menu/transition game state, co-op client), `position`, `icons` (source sprite and crop per kind), `drawn` (`age_ms` and cells of the last drawn snapshot), `purses` (coin purse rectangles in game pixels from the top-left) and `row_width` (how wide a row may be), `overlay` (the core overlay state); `probe: true` adds the camera/purse probe |
| `counter.toggle` `{on?}` | network | shows or hides the villager counter at once, with no focus, menu or draft check (off at start: `counter.state.hidden_why` "waiting for Tab or the pad button"). Use it on the rig instead of a real key press. |
| `counter.pad` `{press?, any_focus?}` | main | the controller button for the counter (`[counter] pad_button`, default View/Back): the Rewired names the read needs (`names`), each local input player's joysticks with hardware name, gamepad template and the button's value now, `pad_toggles` / `tab_toggles` / `ignored` and `would_ignore_now`. `press: true` makes the button read as held for 150 ms, through the same fresh-press and focus/menu/Mods screen/draft checks as a real press (no key injection); `any_focus: true` skips only the focus check, since a rig window is never in front. |
| `offscreen.markers` | main | off-screen player markers: `config` (enabled, distance, dim, near), `visible`, `hidden_why` (disabled, not playable, no local monarch, every player on screen, ...), `view` (world view x/y/half sizes), `seen` (slot, local, x, y, model, off_screen), `drawn` (groups per side: slots, distance, xy, count, hint), `portraits` (slot, sizes, crop, `reach`: how far the monarch's drawing reaches from its x, used by the off-screen test), `misses` (last portrait error per slot, retried once a second), `overlay`. `set {enabled?, distance?, dim?, near?}` overrides the config until restart; `probe: true` adds each monarch's renderers and a render-path check (`clear_check`, an empty draw cleared to opaque red, reads `[255, 0, 0, 255]`, seen live in run-1797076345); `dump: true` also writes `<home>/offscreen-probe/slot{N}-snap.rgba` (header `RGBA w h`) |
| `debug.overlay` | main | test only: core overlay items (owner mod, key, icon or text, corner, game-pixel position and size, built), pixel scale and the purse renderer it copies; `probe: true` adds cameras, game state and why it would hide |
| `players` | main | core players service: `count` (N, 1 solo), `source`, `list` (slot, monarch), `wave_players`, `wave_factors` |
| `quit` | main | replies, then calls `Application.Quit()` on the next tick |
| `call` `{class, method, image?, ns?}` | main | invokes a static zero-argument managed method and returns its value (string, bool or number) |

Later milestones add commands with `ctl::register(Command { name, main_thread, handler, help })`.

M3 co-op commands (registered by `coop.rs` when the seam hooks are installed; details in docs/design/TRANSPORT-SEAM.md):

| cmd | thread | what |
|---|---|---|
| `newgame` `{biome?, change?, skin?}` | main | at biome select: presses select until the campaign runs. On a joiner it passes the skin select (`skin` = right-steps first) and is done when the selector closes, or 3 s after the catch-up when the host offers no skin select (log `newgame done: the host offers this joiner no skin select`; slot 1 of a campaign that already has a P2 look, loaded with the save or picked earlier in the same session): a joiner stays in ProgramDirector `JoiningGame` for its whole session (vanilla) |
| `host` `{port}` | main | kmp-net host on 127.0.0.1:port; the game becomes host without a Steam lobby |
| `join` `{port}` | main | kmp-net client to 127.0.0.1:port; the game joins through its own lobby-entered path |
| `move` `{dx or x, speed?, ms?}` | main | walks the local monarch |
| `net` | network | kmp session, peers, counters, events, hook hits |
| `latehook` `{class?, method?, ms?, suspend?}` | network | mid-game detour install/remove proof |
| `timescale` `{v}` | main | `Time.timeScale` |
| `invoke` `{class, field?, method, args?}` | main | instance call on a singleton (bring-up) |

`status` also reports `coop` (router flags, `join_available`, P1/P2 x, kmp mode).

Two-instance co-op, in order: `launch --count 2`; `cmd 0 {"cmd":"newgame"}` and `cmd 1 {"cmd":"newgame"}`; wait for `newgame done` in both kmp.logs; `cmd 0 {"cmd":"host","port":47300}`; `cmd 1 {"cmd":"join","port":47300}`; wait for "Successfully caught up to host!" in instance 1's Player.log; `cmd 1 {"cmd":"newgame"}` (skin select); `cmd 1 {"cmd":"move","dx":12}`; compare `status` positions on both. Each session writes `capture.tsv`/`capture.bin` into the instance's home folder (docs/design/CAPTURE-NOTES.md).

Three-instance co-op (M4), in order: `launch --count 3`; `newgame` on 0, 1 and 2, and wait for `newgame done` in all three kmp.logs; `cmd 0 host` (at once is fine: a host started before the level is loaded becomes joinable when the opening starts; `status.coop.joinable` logs who closed and opened the game); poll `status` on 0 until `coop.join_available` is true (`host` itself sets it through `Server_OnStart`, so it stays false until then, however long you wait); `cmd 1 join`; wait for "Successfully caught up to host!" in instance 1's Player.log; `cmd 1 newgame` (skin select); wait for `peer 2 slot 1 caught up` in instance 0's kmp.log; `cmd 1 move`; `cmd 2 join` (it is queued and admitted once peer 1 is caught up); wait for the catch-up line in instance 2's Player.log; `cmd 2 newgame`; wait for `slot 2 caught up` in instance 0's kmp.log. Then `status.players` on each instance lists every global slot (`slot`, `x`, `local`/`puppet`); `net.np` on the host has per-peer state and counters (`dispatch_exceptions`, `invariant_fires`, `route_fallback`, `rec_mismatch` must stay 0).

N players (M5), in order: `launch --count N --max-players N` (or more; the cap also sizes the client id windows; without it the loader default 4 refuses a fifth instance); `newgame` on every instance and wait for `newgame done` in each kmp.log; `cmd 0 host`; `cmd 1 join` may follow at once (the host holds a peer while `join_available` is false and admits it when the host is joinable); then for k = 1..N-1: `cmd k join` (k > 1), wait for a new "Successfully caught up to host!" in instance k's Player.log, `cmd k {"cmd":"newgame","skin":k}`, wait for a new `newgame done` in instance k's kmp.log, wait for `slot k caught up` in instance 0's kmp.log. Count lines, do not just grep: every instance already logged `newgame done` once for its own campaign. Joins are serial by design (one joiner at a time; later ones queue).

Checks after the joins: `status.coop.players` on every instance lists every slot with `x`, `coins` (the monarch's wallet) and `model` (MonarchType); `ids {from:700,to:899}` on the host lists only 800/801, 810/811, ... (one id pair per P3+ monarch); `ids` on a client shows its window (`16000..` for slot 1, then equal shares of 16000..32767 by `cap`); `net.np.counters` on the host: `dispatch_exceptions`, `invariant_fires`, `route_fallback`, `rec_mismatch`, `partial_walks`, `id_window_violations` stay 0.

Gameplay drivers (all real input paths, no cheats): coins come from the camp pile near the campfire (ride a client to x -10); `pay` holds the pay key on the client's own monarch (`Player.UpdatePayState`), so standing at the campfire upgrade (x -8 on a fresh campaign) builds the castle; until the castle exists the monarchs cannot leave roughly -83..3. `drop` while riding past a vagrant recruits it (standing still, the monarch picks its own coin up again). Standing next to another monarch, `pay` pays that monarch (`PayablePlayer`): the coins move between wallets.

Leave and rejoin: `cmd k leave` (client): the game's own disconnect, then the kmp session closes 3 s later; the host frees the slot, removes that monarch (and the clients' puppets of it), and a later `newgame` + `join` on the same instance takes the lowest free slot again, including slot 1.

M5 commands:

| Command | Thread | Does |
|---|---|---|
| `leave` | main | client: `NetworkBigBoss.Disconnect`, kmp session closed 3 s later, puppets removed |
| `pay` `{ms?}` | main | holds the local monarch's pay key for `ms` (default 4000) through `Player.UpdatePayState`; released when the selected payable changes |
| `payables` `{class?, n?}` | main | nearest objects of a Payable class to the local monarch (class, x, distance) |
| `ids` `{from?, to?}` | main | registered SemiStatic/Dynamic net ids in a range, the id counters and (client) the id window |
| `throwtest` | main | runs `Int32.Parse("…")` through the scoped dispatch: the FormatException must show in Player.log and `exceptions_relogged` |

M4 commands:

| Command | Thread | Does |
|---|---|---|
| `drop` `{currency?}` | main | the local monarch's `TryDropCurrency` (default coin); reports the wallet before and after |
| `objects` `{class}` | main | `FindObjectsOfType` count and sorted x of an Assembly-CSharp class (world observable, e.g. `DroppableCurrency`) |

## Debug mod (ECOSYSTEM mod 1c)

`debug` (crates/kmp-loader/src/debug.rs) is a mod in the static list with no dependencies, so it also runs solo and with the multiplayer seam off. It is on in isolated launches (rig test profile, second copy) and whenever a control port is set, so a real session started with `ctl_port` has it too (Stephen, 2026-12-12: debug commands are fine in real sessions when they help testing); a normal launch with no port reports it `off`. Who can reach ctl does not change: 127.0.0.1 only, with the per-launch token on HTTP/MCP. The debug mod is not in the handshake mods list, so one peer having it on and another not never refuses a join. It installs no hooks. Commands are in namespace `debug` (`debug.teleport`, ...), flagged in data/commands.json: `cheat` (changes the game outside its rules), `host_only` (changes the shared world: host or solo, a client gets `not_host`; `spawn` (except what has a synced pool) and `grant_steed` (without content packs) also answer `not_supported` once a client is in, and `give` only reaches the local monarch's own wallet), `any_role` (acts on this game's own monarch or only reads: works on a client too: `teleport`, `world`, `events_since`). A world-changing command checks `NetworkBigBoss.HasWorldAuth` itself and answers `code: "not_host"` on a client and `code: "not_in_game"` outside a campaign. Anything the game cannot do answers `code: "not_supported"` with the reason. A number argument sent as another JSON type (`"day":"5"`) answers `bad_args`, never "absent". Line-JSON replies carry `code`, and REST passes it on unchanged (it used to be `failed` for every error).

| Command | Thread | Does |
|---|---|---|
| `teleport` `{x}` | main | moves the local monarch (and its steed) to x: `Transform.set_position` + `Player.TeleportFlash`, the same as the game's own debug teleport. It cancels a running `move`, points the mover at x, and snaps every `MainCamera` back onto the monarch (`SetTarget(GameObject, snap)`; the reply's `cameras_snapped` counts them, and the view moves on the next frame). It works on any role, because it moves this game's own monarch; in a session the host's teleport reached the client (seen live). |
| `give` `{amount, currency?, slot?}` | main | host or solo. Calls `Wallet.AddCurrency`, or `RemoveCurrency` when the amount is negative, on the wallet of `slot` (players service list, default 0). Only the local monarch's slot works: a joined player's wallet is synced from that player's own game, so the host's change never reached it (seen live), and that answers `not_supported`. The currency is `coins` or `gems` (or 0 / 1). Other CurrencyType values (Crown .. Egg) answer `not_supported`: 30 Egg given in a plain campaign made each egg falling from the bag throw a NullReferenceException in `Wallet.DropCurrency` (seen live). Replies with `before`, `after`, `changed` and `clamped`; the wallet caps coins at 1000 (`TotalCapacity`). |
| `set_time` `{day?, time?}` | main | host or solo, forward only. Whole days go through the game's own `DebugTools.OnButtonSkipDay(n)`: 24 h per day, scheduled events cleared, portal spawn queues cleared, `Kingdom.OnDebugSkipDay`. The hour then goes through `Director.AdvanceTime`. `time` on its own and earlier than now means that hour tomorrow. Errors: going backwards (a day before now, or the same day at an earlier hour) gives `not_supported`. This is a limit of the mod: the Director schedules days, waves and seasons ahead (AddCycle) and has no rewind, and `AdvanceTime` with negative hours is used only inside one forward move. Going back needs 1d snapshots, which are not built. There is no season setter: the season follows the day. A paused clock (the opening cinematic, a time stopper) gives `not_supported`. An earlier day roll still running gives `busy`. The Director rolls one day per frame, and a `set_time_done` event follows when the target day is reached. `day` is `Director.CurrentIslandDays`. |
| `spawn` `{name?, dx?}` | main | with no name, lists the game's debug spawn lists (`Resources` `Prefabs/DebugTools/DebugSpawnablePrefabs`, `...Alt`, `...Alt2`; 131 names on build 27314101). With a name (host or solo), calls `DebugTools.SpawnPrefab(prefab, 0, monarch x + dx, true, -1)`; `dx` defaults to 2 and must be in -100..100. In a session (2026-12-12) it takes an instance from the prefab's own synced pool instead, as the game's spawners do, so the clients get it. The release build creates no DebugTools object, so the mod uses a bare instance of the class (no constructor, kept alive by a GC handle). The dump shows that `SpawnPrefab` reads only `_spawnOnCamera` and writes `_lastSpawned` on it. A prefab without a synced pool still gets `not_supported` with a client present: `SpawnPrefab` sends static RPC 1093, and the clients would handle it on their own DebugTools object, which they do not have. |
| `grant_steed` `{type}` | main | host or solo. `type` is a SteedType name (resolved at runtime from the enum) or a number. The command calls `BiomeHolder.curBiomeAssets.GetSteedByType`, refuses the game's fallback to the regular horse (`not_supported`, naming the type offered), then `Object.Instantiate` at the monarch, then `Player.Ride(steed, replace, applyToCampaign)`. It checks that the monarch now rides that type. A host with a client present gets `not_supported`: in that case the client kept showing the old steed (seen live). A steed granted before the join does show on the joining game. |
| `world` | main | `role` (solo/host/client/not_in_game), `world_auth`, `players`, `day`, `reign_days`, `time`, `night`, `season`, `year`, `synced_day` (`ExtractDateTime`), `island` (land, biome), `units` (Kingdom collections), `walls` / `towers` (every scene object with x and level, plus the `kingdom` set count; `towers.count` includes unbuilt level-0 tower sites, and only level 0 has been read live so far), `castle` level, `local` (x, coins, gems, steed type). On a co-op client the reply is that game's own view: `players` counts what its players service sees (1 on a client), and `units` lists only objects the client has (beggars and portals read 0 there); the host's reply is the world's truth. |
| `world` | main | `role` (solo/host/client/not_in_game), `world_auth`, `players`, `day`, `reign_days`, `time`, `night`, `season`, `year`, `synced_day` (`ExtractDateTime`), `island` (land, biome), `units` (Kingdom collections), `walls` / `towers` (every scene object with x and level, plus the `kingdom` set count; `towers.count` includes unbuilt level-0 tower sites, and only level 0 has been read live so far), `castle` level, `local` (x, coins, gems, steed type). |
| `menu` `{action, slot?}` | main | campaign slots. `slots` (default): ProgramDirector state and `SelectedCampaignIndex`, `current_campaign`, `in_challenge`, and per slot the campaign object, `realStartDateTime`, `biomeIndex`, `reign`, `totalGameDays` and coat of arms (pattern/emblem). `load` / `new` / `restart` / `delete` call `SaveSlotsMenu.LoadCampaign` / `StartNewCampaign` / `RestartCampaign` / `DeleteCampaign` on the save-slots menu object (inactive ones included). They act only while the pause menu's campaigns panel waits for a result: open it first with `invoke Managers game TryShowMenu [{i:0},{b:true}]`, then `invoke Menu OnButtonCampaign`. `load` of the current slot just closes the menu. The pause menu does not open during a new campaign's opening (Game state 1, Intro); `invoke Managers game AbortIntro` ends it, after which a new campaign also saves (`TriggerSave`). `save_quit` (`Menu.OnButtonSaveAndQuit`, with the pause menu open) saves and **quits the game**; there is no quit-to-title in this game. |
| `events_since` `{since?, limit?}` | network | ring buffer of 512 events: `seq`, `t_ms`, `kind`, `source` (`game` or `debug`), `data`. The reply also gives `next` (the cursor to pass back), `missed` (events dropped before you read them) and `more`. Game events are polled edges, read every 250 ms: role, day_changed, night_fell / day_broke, season_changed, island_changed, players_changed, steed_changed. Every 2 s it also reads coins, gems, units and buildings. Every debug command that changes something adds its own event. |

Recipe (solo): `launch --count 1 --profile-prefix <yours>`, `newgame`, then walk the monarch through the opening (`move {"x":-5,"ms":40000}`): the clock starts (`world.time` moves) once the monarch walks past about x -45. Until then `set_time` answers `not_supported`. A `teleport` that jumps over that stretch skips the start, so walk first. The game's camera stays on the title view until the player's first real input; `teleport` snaps it onto the monarch, after which `kmp-rig shot` shows the play area.

## Threat director (DIFFICULTY D4/D5/D7/D8)

The `director` mod is off unless kmp.toml says `[mods] director = true`. To turn it on for a rig run without touching anyone's own config, use `kmp-rig launch ... --extra-toml <file>`. The file is appended to every instance's kmp.toml, for example:

```
[mods]
director = true

[director]
opt_in_new = true   # opt in a new campaign at day 1 (tier = 0..5, very_hard = true by default)
```

| Command | Thread | Does |
|---|---|---|
| `director` `{set?:{key:value}, dump_plan?, probe?, force_power?, replan?}` | main | state: `active`/`why_inactive`, settings, campaign (key, tier, seed, rhythm, sidecar path), unlocks, `power_now` (army, defence, pikeman/worker set-vs-live probes), tonight's plan (`dump_plan` for the full line and the builds), counters (`add_applied`, `appended`, `boss_levels`, `rules_add_scaled`). `set` takes `[director]` keys plus `opt_in` (host/solo; a locked tier answers not_supported unless `force_tier`). `probe` lists today's Director wave events and tonight's wave. `force_power` overrides P for the next plan (null clears it); `replan` redoes tonight's plan from the rhythm before it. |
| `wavecalc` `{players?, director:{n?, tier?, power?}}` | main | the director's dry run of tonight's scheduled wave per player count: vanilla per side with the director's product, W_v, T, D, purchases, appends. The campaign's plan is unchanged. |

Logs: `<home>/director.jsonl` (`plan`, `wave`, `outcome` lines; each `wave` line has `planned_vanilla`, `actual_vanilla` and `vanilla_matches_plan`), kmp.log `director:` and `sidecar: campaign` lines, `<home>/sidecar/director/k<id>.json` and the campaign registry `<home>/sidecar/campaigns/p<tag>-s<slot>.json` (`director` state shows it under `identity`).

Campaign ids across launches: the campaign registry is a core service (sidecar.rs, always on, director or not); ctl `campaigns` shows it (tag, current slot and key, slot records, events). Each rig run has its own `KMP_HOME`, so a relaunch starts without the last run's sidecars: launch the relaunch with `kmp-rig launch ... --seed-home <dir>`, which copies `<dir>` (or `<dir>/i<k>` when present) into each instance's home before the game starts, e.g. a folder holding the previous run's `i0/home/sidecar/` as `sidecar/`. Campaign switches, deletes and restarts in one launch: `debug.menu` above. Delete everything (`GlobalSaveData._TryDelete`) is only reached at boot, when the global save is corrupted or the invalid-version prompt is answered with delete; to run it, corrupt `profiles/<prefix>0/Release/global-v35` before a relaunch. Director recipe: solo launch with the extra toml, `newgame`, walk the opening, then `set_time {"time":8}` / `{"time":17.5}` one night at a time. A whole-day `set_time` re-fires the skipped days' waves on the target day (game debug behaviour), so use time-only moves for clean plan-vs-wave evidence.

## MCP and HTTP (ECOSYSTEM mod 1a/1b)

Every ctl command has a namespace, flags, help and an argument schema in `crates/kmp-loader/data/commands.json` (a loader unit test keeps it in step with the code). Full names are `<ns>.<cmd>` (`debug.move`, `multiplayer.host`, `coop-rules.crownloss`); core commands (`ping`, `help`, `log`, `status`, `quit`, `call`) have none. Short names keep working everywhere, so line-JSON requests and rig recipes are unchanged. `help` adds `name` (the full name) to each entry.

**Rig MCP server (stdio).** `kmp-rig mcp` speaks MCP (JSON-RPC 2.0, one message per line) on stdin/stdout. Claude Code: `claude mcp add kmp-rig -- %LOCALAPPDATA%\kingdom-multiplayer\rigbin\kmp-rig.exe mcp` (or the path of a newer build).
- One tool per catalogue command, named `<ns>_<cmd>` (`status`, `debug_move`, `multiplayer_join`, ...). Each takes `instance` (an index, a list, or `"all"`) plus the command's arguments, is checked against the schema, and is sent to that instance's ctl port (from the run's `state.txt`) as a line-JSON request with the short name, so older loader builds answer too. A failed command comes back as a tool error with the loader's reply.
- `ctl {instance, cmd, args?}`: any command by name, for commands this rig build does not list.
- `rig_status`, `rig_launch {count, ..., wait?}` (the `launch` options; returns when the run is ready unless `wait: false`), `rig_kill`, `rig_shot {instance}` (bmp path), `rig_logs {instance, player?, tail?, grep?}`, `rig_problems {instance?, log?, since?, limit?}`: WARN/ERROR/Exception lines of kmp.log and Player.log, deduplicated (timestamps, thread ids and numbers folded), each with `seq` (first line number), `count` and `new`. Pass the returned `since` object back to see only newer occurrences (a cursor past the end of a rotated log reads it from the start). With `wait`, `rig_launch` holds the stdio server until the run is ready; a client with a short tool timeout should pass `wait: false` and poll `rig_status`.
- The raw commands (`call`, `invoke`, `latehook`) are hidden unless started with `--allow-raw`.
- `rig_launch` and `rig_kill` run the rig exe as a child with its output in `<rig>/mcp-<cmd>-<unix>.txt`; the same rig rules apply (rig lock, mirror, muted, isolated saves).

**In-game HTTP (single instance, outside the rig).** The ctl listener also speaks HTTP on the same 127.0.0.1 port (a connection whose first byte is an upper-case letter is HTTP; anything else is line-JSON):
- `GET /v1/commands`: every command with `name`, `cmd`, `ns`, `main_thread`, `flags`, `help`, `schema`.
- `POST /v1/cmd/<name>` (short or full name), body = the arguments object (empty body = `{}`): `{ok, value, error?, code?}`. Arguments are checked against the schema (400 `bad_args`); unknown command 404.
- `POST /mcp`: MCP over streamable HTTP with single JSON responses (no SSE, no sessions; GET gives 405, a notification 202). Tools as above without `instance`; raw commands only with `KMP_MCP_RAW=1` in the game's environment.
- Every request needs `Authorization: Bearer <token>`. The token is random per launch (or `KMP_CTL_TOKEN`, 16+ characters) and written to `<home>/ctl-token.txt` and `<home>/ctl-token-<port>.txt` (two instances outside the rig share a home and the later launch overwrites `ctl-token.txt`, so use the per-port file there; `KMP_HOME`, else `%LOCALAPPDATA%\kingdom-multiplayer`; a rig instance's is `<run>/i<k>/home/ctl-token.txt`). `Host` must be `127.0.0.1:<port>` or `localhost:<port>`, and any request with an `Origin` header is refused (403). Bodies need `Content-Length` (max 64 KB); one request per connection.
- Example: `curl -s -H "Authorization: Bearer <token>" -d "{\"dx\":5}" http://127.0.0.1:47100/v1/cmd/debug.move`. Claude Code: `claude mcp add --transport http kmp http://127.0.0.1:<port>/mcp --header "Authorization: Bearer <token>"`.
- REST and MCP calls are logged in kmp.log as `ctl rest: <name>` / `ctl mcp:<client>: <name>`; calls from `kmp-rig mcp` carry `"src":"rig"` and log as `ctl rig: <name>`. Line-JSON requests without `src` (recipes, drive.py) are not logged (unchanged).
- Flags `cheat`, `host_only` and `test_only` are listed only; nothing enforces them yet, and a `host_only` command sent to a client still runs on that client.

Not yet proven against a live game: the HTTP front inside a running instance, and `rig_launch` / `rig_kill` / `rig_shot` through MCP. The unit tests cover the protocol over loopback with fake ctl servers.

## Second instance

Several instances start without any workaround:
- Unity has no single-instance lock in this build (`boot.config` has no single-instance setting).
- With `SteamAppId` set, `SteamAPI_RestartAppIfNecessary` does not relaunch through Steam.
- Each instance logs in to the same Steam account through the local Steam client.

See STATUS.md, M2 notes, for the measured figures.

## Driver script (tools/rig/drive.py)

`python -I tools/rig/drive.py <cmd>` talks to the instances of the current run (ports 47100+i).
- `join N [--skin-offset K] [--host-loaded]`: newgame on every instance (`--host-loaded`: instance 0 booted a seeded save, so only clients), host on 0 at port 47300, then joins 1..N-1 one at a time, waiting for each catch-up, skin select and "slot k caught up".
- `rejoin`: after `join 3` on a fresh host: i1 leaves, then i2 (the last client), then both join again. Slot 1 is told there is no skin select (its look is in the campaign); slot 2 must get its select again.
- `refusals [K] [--host-loaded]`: a joiner refused K times in one process, then a matching join. Launch `--count 3 --stamp 2:other`: i2 is the mismatched host (port 47301), i0 the matching one; i1's skin select must be done within 30 s of its catch-up. On a fresh host it must be a real select, with `--host-loaded` (a saved campaign with a P2 look) the "no skin select" ending; the other ending fails. For refusals by the same host that then accepts (packs, after the welcome), use `packs 3` on a fresh prefix.
- Profiles keep their save between runs: a `--profile-prefix` used before boots i0 into its saved campaign, where slot 1 gets no skin select. Use a new prefix (or delete `profiles/<prefix>N`) for a fresh host. Before driving or killing a run, check that `rig/current` is the run your own launch printed: a launch fails after 60 s while another agent holds the rig.
- `steeds N`, `grant SLOT TYPE N`: pack steeds in co-op (see "Content packs").
- Joins during a wave: seeded host, `wavespawn` on the host at any point of a join, then compare `ids {"from":1000,"to":2600,"active":true}` on the host and the joiner (`active` lists `id:name` of every network object in the scene; pooled clone numbers in the names differ). `net.np.counters`: `join_gap_msgs`, `packets_resumed`, `messages_lost`. `inject {"slot":1,"hex":"..."}` on the host sends raw messages in one packet, for a message that throws on the joiner.
- Unjoinable host: `status.coop.joinable` (`closed_by`, `log`). A joiner that waits 20 s is refused with the reason.
- `cmd I '<json>'`: one ctl request. `players [N]`: per instance, every slot's x / coins / model / steed type@object. `counts [N]`: Player.log exceptions, "already in pool", "no object with that ID", "Failed to call remote", "Denied incoming", kmp ERROR lines.
- `twopc` / `twopc-play`: two copies per PC on one rig (docs/design/TWO-COPIES-PER-PC.md). Launch with
  `kmp-rig launch --count 4 --max-players 4 --second-copy 1,3 --local-ports 47391,47391,47392,47392 --profile-prefix twopc`.
  - `--second-copy 1,3` starts those instances with `KMP_SECOND_COPY=1` (second-copy mode, its own test profile, auto-join).
  - `--local-ports a,b,c,d` writes each instance's `local_port`: i0 (host) listens on 47391 for i1, and i2 forwards
    i3 from 47392. Without the option every instance gets `local_port = 0` (off).
  - `twopc`: newgame on i0 and i2 (i1 and i3 start their own campaign at the biome select), host on i0, join i2,
    then waits until all three joiners caught up (one at a time: the host's OP_GO turns) and gives each a skin.
  - `twopc-play`, right after (night 1's wave takes idle crowns a few minutes in, and a lost game is unjoinable):
    recruit by i3, i3 leave and auto-rejoin, an any-crown game over (wavespawn, crownloss drop + steal), then
    i2 leaves and the host must drop i3 with it ("closed with its link").
- `kmp-rig launch --profile-prefix gap` gives the run its own profiles (gap0, gap1, ...), so agents running at the same time keep their saves apart. Seed a save by copying it to `profiles/<prefix>0/Release/global-v35` before launch.

Test-only ctl added in the gaps pass: `coins` (every DroppableCurrency: x, fake, policy, dropper), `invoke {class, find: true, method, args}` (`find` = first live object of a non-singleton class; args also take `{"ni": n}` / `{"null": 1}` for `int?`). Example, a boat on the host before the joins: pay the wreck, then `invoke Wharf find CatchupBoat [{null},{ni:30}]`, 30x `PlacePart`, `LaunchBoat`. That boat does not reach clients that are already joined, and its sail never reaches the next island (see STATUS "Gameplay gaps pass").

## Content packs (ECOSYSTEM mod 3c)

- The content mod reads packs from `%KMP_PACKS%` (one folder of packs), then `<mod home>/packs`, then `<dll folder>/kmp-packs`. `kmp-rig` passes its own environment to the game, so for a solo rig run set `KMP_PACKS` to the worktree's `packs` folder in the shell that runs `kmp-rig launch` (in Git Bash: `export KMP_PACKS=<worktree>/packs`). `content.packs` shows the folders searched, the packs and every steed entry with its SteedType, net id, colours, stats, skip reason and the ridden-steed sidecar.
- **Pack steeds in co-op (PACKS.md section 9).** Render the chain gun's sheet first if it should be in the pack. `kmp-rig launch --count 3 --max-players 4 --packs 0:<worktree>/packs/steeds-extra --profile-prefix <yours>` with instance 0 on the seeded campaign (its biome, Greece, shows the warhorse), `drive.py join 3 --host-loaded`, then `drive.py grant <slot> steeds-extra/grey_warhorse 3`: it grants on the host and waits until all three instances show that steed under the same net id. `drive.py steeds 3` prints every instance's steeds per slot and fails when they differ from the host's. Only steeds of `client_required` packs may be granted in a session.
- Recipe (solo, seeded): copy `profiles-seed/rig0-Release-global-v35/global-v35` to `profiles/<prefix>0/Release/global-v35`, launch one instance with `--profile-prefix <prefix>`. The seeded campaign boots into play (a fresh campaign stays in the intro and never saves). Stay inside the walls (x -15..15): at night greed takes the crown of a monarch outside them. Then `debug.grant_steed {"type":"steeds-extra/grey_warhorse"}`, `debug.teleport` (snaps the camera), `kmp-rig shot 0`; save with `debug.invoke {"class":"Managers","field":"game","method":"TriggerSave"}`; the sidecar (`<home>/sidecar/content/k<campaign id>.json`) is written on the next tick after the save file changes (an old `<profile>/kmp/content/ridden.toml` is moved over per slot at first sight). Kill, relaunch with the same prefix (no re-seed) and `--seed-home` holding the run's `sidecar/` to check the reload; relaunch without `KMP_PACKS` to check that the base steed loads.
- Shots are named by the second: wait a second between two `kmp-rig shot` calls, or the second overwrites the first.
- **Host sends packs (PACKS.md section 8).** `kmp-rig launch --count 2 --packs 0:<worktree>/packs/steeds-extra` (do not set `KMP_PACKS`, which every instance shares). Then `drive.py join 2`: the host's `status.coop.packs` lists the offer and the peer `ready`, the joiner's shows `state ready` and the pack with `source downloaded`, the same hash, and its cache folder `<run>/i1/home/session-packs/steeds-extra`; `content.packs` `session_packs` lists its steed entries. Refusals: `content.pack_tamper {"mode":"flip"}` (or `oversize`, `badfile`, `escape`) on the host, then `join`: the host logs `REFUSED joiner ... (only here: steeds-extra pack): ...` with the reason, the joiner gets the mods dialog. A joiner with a pack the host lacks: `--packs 1:...` only.
- `content.probe_steeds`, `content.probe_recolor` (read-only) and `content.recolor_test` (cheat) are the 3c probes (results in research/STEED-PREFABS.md section 9).
- Chain gun (mod 4, solo): render the three sheets (`for a in weapon bullet impact; do python -I tools/art/gen_art.py packs/steeds-extra/src/chaingun_$a.toml; done`), `debug.grant_steed {"type":"steeds-extra/chaingun"}`, `debug.teleport {"x":-40}` (outside the walls, away from the archers). `content.gun {"pull":true,"hold_ms":4000}` presses the ability key through the game's own input step (`Player.UpdateActionState`) and holds it; `content.gun {}` reports phase, heat, rounds, hits, the pool, greed and walls within 10 units with their hit points, and a log of what each round did to its target. Spawn the target a few units ahead (`debug.spawn {"name":"GreedKnight","dx":5.5}`, 80 hit points; `Troll` has 1). The seeded King carries the flaming hammer, which kills greed within about 4.5 units by itself: for proof of the gun's own damage read the hits while the target is further out. At night the wave takes the crown of a monarch at x -40.
- Chain gun in co-op (PACKS.md section 11): render the three sheets, `kmp-rig launch --count 3 --max-players 4 --packs 0:<worktree>/packs/steeds-extra --profile-prefix <yours>` on the seeded campaign, `drive.py join 3 --host-loaded`, `drive.py grant <slot> steeds-extra/chaingun 3` for each slot. Then per rider: everybody to x -40 (`debug.teleport` on each), `debug.spawn {"name":"GreedKnight","dx":-8}` on the host (in a session it takes the greed's own synced pool, so every copy gets it), `move {"dx":-4,"ms":450}` on the rider, half a second later `content.gun {"pull":true,"hold_ms":6000}` there: the monarch must still be walking towards the greed, because a `move` that arrives turns it round. `content.gun` on the host shows the knight's hit points and `others` (each rider's gun as played there, with the rounds made); the `shots` of all copies must agree. With `hit_damage = 4` in a scratch copy of the pack the knight (80) dies in one burst.
- `pay` on a host that booted a saved campaign: the game does not run the pay state there until its first real input, so the command runs it.
- Weapon layer: render the sheet first (`python -I tools/art/gen_art.py packs/steeds-extra/src/chaingun_weapon.toml`; without it the chain gun is skipped), launch with `KMP_PACKS`, `debug.grant_steed {"type":"steeds-extra/chaingun"}`. `content.layer {state?, key?, nudge?}` sets a state (`rest`, `spin_up`, `fire`, `spin_down`, `overheat`), holds one key (`"key": null` lets it run) and nudges the layer by whole px for placement tests; `content.layer_probe` lists every renderer under the ridden steed (sorting, material, queue, z, local px) and the anchor; `content.sprite_colors {names|prefix}` reads the raw texels of loaded game sprites (palette measuring; prefix lists names). Review page: `python -I tools/art/review_sheet.py <spec> --shot <shot.png>:x,y,w,h:label` (written under `%LOCALAPPDATA%/kingdom-multiplayer/art-review/`, never in the repo).

## Steam lobby flow on the rig (M7)

The design is in docs/design/STEAM-SESSION.md. With a test profile, the rig hosts a **real**
friends-only Steam lobby, but the kmp session runs over 127.0.0.1 UDP: the port is written into the
lobby tag `kmp_udp`. A second instance joins that lobby through the same gates a real player passes.

1. `launch --count 2`, then `newgame` on both.
2. `cmd 0 {"cmd":"steamcheck"}`. It loads the ISteamNetworkingMessages API and reports:
   - the session-request callback;
   - the raised send buffer;
   - `layout_self_check (true, true, true)`.
3. `cmd 0 {"cmd":"steamhost","transport":"udp","port":47310}`. This calls the game's own
   `SteamPlatformManager.CreateLobby()`. kmp.log shows `steam: HOST lobby <id> (friends-only,
   cap N, tags ...)`.
4. `cmd 0 {"cmd":"lobby"}` reads the lobby back from Steam:
   - `steam.member_limit` == cap;
   - `steam.tags` holds every key;
   - `steam.owner` == `steam.me`;
   - `platform.activeLobbyID` is the synthetic lobby (`18400007e000001`);
   - `counters.lobbies_created` 1.
5. `cmd 1 {"cmd":"steamjoin","lobby":"<id>","simulate":true}`. This delivers `OnLobbyEntered`
   for the real lobby, as Steam does after a join. The enter gate reads the tags and connects over
   UDP, then the game's vanilla join runs. Wait for "Successfully caught up to host!" in instance
   1's Player.log, then `cmd 1 newgame` (skin select). Without `simulate`, `steamjoin` calls
   `JoinLobbyFromBoot`. One account in its own lobby may or may not get a `LobbyEnter_t` from
   Steam; `lobby` on instance 1 shows which happened.
6. Check that the game's own handshake uses the modded protocol version: the host Player.log line
   "Client joined with correct game protocol version: 1263338249" (PROTO 3; 1263337993 with PROTO 2, 1263337737 with 0.1.0). Isolation test:
   `cmd 1 {"cmd":"protover","v":9}` before the join. The host then logs "Denied incoming join due
   to invalid client protocol version".
7. `cmd 0 {"cmd":"invitetest"}` gives `translated: 18400007e000001 -> <real lobby>`. Invitee 0
   is nobody, and no overlay opens.
8. Refusal: `cmd 1 {"cmd":"steamjoin","lobby":"<id>","simulate":true,"response":4}`. The game
   shows "Can't join: game is full (N/N)" (`last_msg`, counters `enter_refused`).
8a. Mods refusal: launch with `--mods-off 1:counter` (instance 1 runs without the counter). Its
   kmp handshake is refused as `ModsMismatch`: the game's dialog says "Can't join: mods differ.
   Host has: counter." (`lobby.last_msg`), instance 1's `mods.net.refused` names the host's diff,
   and the host's kmp.log has `REFUSED joiner '<name>': mods differ (only here: counter)`. The same
   holds for a plain ctl `join` (the message comes through the same dialog, and the closed session
   is dropped so a later `join` can run). A second copy refused for its mods says so once and stops
   auto-joining (mods cannot change while the game runs).
8b. Version refusal (exact build): launch with `--stamp 1:stampb`. Instance 1's `status.build.loader_full`
   is `<version>-stampb`, the host's `<version>-<first 8 hex of the dll sha256>`. The Steam flow refuses from the
   `kmp_ver` tag before any connection, a plain ctl `join` in the handshake (host kmp.log `handshake rejected conn N
   (<name>): ModVersion h:<host>|c:<joiner>`); both show "Can't join: host runs Crownkit X, you run Y." in the
   game's dialog. A second copy refused for its build says so once and stops auto-joining (code only, not run live).
9. `cmd 0 {"cmd":"steamleave"}` runs the game's `NetworkBigBoss.Disconnect`, which leaves the
   lobby through `LeaveActiveLobby`. Steam's lobby is left and the kmp session is cleared, so a
   second `steamhost` works in the same process. If a client already left, re-host only after the
   game's connection-failed modal has run its disconnect.
10. Before every `cmd`, check that `rig\current` names your own run. Another agent's run can take
   the mutex between your kill and your next launch.

## Real Steam test (two accounts, two PCs) - UNVERIFIED

This is the only test of the real Steam transport and join. Stephen runs it with a friend; no agent
can. Both PCs: install the same release (same `version.dll`), `coop_hooks` left at its default (true since 0.1.0; no line needed) in kmp.toml, same
`max_players` (for example 4). Logs are `%APPDATA%\..\LocalLow\noio\KingdomTwoCrowns\Player.log`
and the mod's `kmp.log`.

1. Host: start a campaign, then use the game's online co-op menu to host. kmp.log shows
   `steam: HOST lobby <id> (friends-only, cap 4, ...)` and
   `kmp session ... over steam`.
2. Host: invite the friend through the game's invite button (or Shift+Tab, then invite). The
   Steam overlay invite must name this game.
3. Friend: accept the invite. Their kmp.log shows `JoinLobby(<id>): lobby data is ours, joining`,
   then `entered lobby ... kmp handshake to owner`. The game joins and catches up ("Successfully
   caught up to host!"). Both pause menus show "Name  2/4".
4. Walk, pay, drop coins: both see each other move.
5. A third account (if there is one) joins the same way: "Name +1  3/4".
6. Friend leaves through the menu. The host's slot frees (`peer ... left`). The host's game must
   keep its session and lobby: no "connection failed" modal on the host, and no `host left lobby`
   in its kmp.log (an `old-API P2P failure ... not passed to the game` line is fine). Then the
   friend joins again through a new invite.
7. Vanilla isolation: the friend sets `coop_hooks = false` (game vanilla) and joins through the
   invite. Their game sits in the lobby until it shows its own connection-failed message. Host
   kmp.log: `old-API P2P session request ... refused` and, after 20 s, `never completed the kmp
   handshake: refused`. The host's game keeps running.
8. The other way round: the host goes vanilla and the friend is modded. The friend's join is
   refused before entering: "Can't join: that game is not running Crownkit".
9. Full: set `max_players = 2` on the host, with two players already in. A third join gets
   "Can't join: game is full (2/2)".

Send both kmp.logs and Player.logs back. The `lobby` command is not available outside test
profiles, so the logs are the evidence.

## Coinfall (mod `coinfall`)

Launch with `--extra-toml` holding `[mods]` `coinfall = true` (the director comes with it), instance 0 on a seeded campaign; then `coinfall {"set":{"opt_in":true}}`. The landing draft opens at once in daylight inside the borders.

| Command | What it does |
|---|---|
| `coinfall` `{set?:{opt_in?, enabled?, opt_in_new?}, fields?}` | state, on a co-op client the host's table: `slot`, `hands` per slot, `vote`, `table` (ACTs sent and answered), hand with seals, Banners and ranks, card power, open screens, what is shown, input; `economy` (felled trees and extra bursts, queued castle coins, harvests, dusk purses), `stash` (coins, capacity, armour, press, caught/spilled/refilled, hits, `last_hit`, `ledger`), `granary`; `fields: true` lists every game field changed with the game's value, ours and what it reads now |
| `draft` `{writs?, slot?, crew?}` | host: a draft now, at any hour, on every player's screen; `writs` puts named writs on the front screen, on slot `slot`'s or on the crew's |
| `act` `{do, k?}` | pick, reroll, banish, gamble or skip on this player's front screen without keys; on the crew's screen in co-op pick and skip are votes. On a client it goes to the host: poll `table.answers` |
| `grant` `{writ, seals?, slot?}` | host: adds seals to the monarch in `slot` or to the kingdom |
| `press` `{dir?, pay?, sprint?, ms?, reopen?, signal?, any_focus?}` | keys held at `Player.UpdateActionState` / `UpdatePayState`, where the game hands the monarch any device's input. `pay` (the co-op driver's) works too. `signal: true` makes the crew signal read as pressed once through the same checks (focus, Mods screen, open draft, 1 s cooldown, play). `reopen: true` makes the reopen key/button read as pressed once (150 ms), through the same edge and checks as a real press (focus, play, Mods screen); `any_focus` skips only the focus check, since a rig window is never in front. While a draft is open it minimizes it, while one is minimized it brings it back |

Pass 2 economy (solo, seeded, morning): `grant` `deep_pockets` (seals 3: a 40-coin stash) and `goldsmiths_press`, then `debug.give {"amount":900}`: `stash.caught` fills to the capacity, and every 12 coins past it becomes a gem (`press.gems_this_island`, 2 an island). `debug.give {"amount":-985}` and wait about 10 s: `stash.refilled` climbs. Trees: `grant twin_rings`, stand at a tree (`payables {class:"WorkableTree"}`), `teleport` there, `pay {ms:2500}`; when a builder fells it, `economy.trees.felled` and `last` show the extra bursts. Ledger: `grant grudge_ledger`, `teleport {x:-40}`, `spawn {name:"GreedKnight",dx:3}`, back inside; the next dawn logs "N coins knocked out since the last dawn, M paid back". Do not stay outside the walls at dusk: the seeded campaign is lost in one night.

Minimize and reopen: `coinfall` gives `draft.put_aside` (minimized), `can_open`, `waiting` (the badge's number), `minimized` (count per cause: sprint, the reopen control, "greed came close", "coins lost"), `last_minimize`, `badge` (shown, count, controls, picture, rect in canvas units), and `reopen` (key, pad, presses, ignored presses and why, the danger `ranges` with `live` when read from a builder, `last_look`: nearest greed, range used, close). Recipe (solo, seeded): `debug.set_time {"time":8}` first (the seed starts near dusk), opt in, `press {dir:1}` twice so the selection is off 0, `press {sprint:true}`, `kmp-rig shot 0`, `move`, `press {reopen:true, any_focus:true}`: same `screens[0].offers`, `sel` 2. Danger: `debug.teleport {"x":-40}`, reopen, `debug.spawn {"name":"GreedKnight","dx":7}`; coins: `debug.give {"amount":-2}` with the draft open.

Relaunch check: copy the run's `i0/home/sidecar` to `<dir>/sidecar` and launch again with `--seed-home <dir>`. A fresh campaign never gets past the opening on the rig (it waits for a real key), so a draft stays closed there.

Co-op writs (COINFALL-COOP-CARDS §11).
- **Setup:** `kmp-rig launch --count 2` on the seeded campaign, then `drive.py join 2 --host-loaded`. On the host: `debug.set_time {"time":8}`, opt in, then `grant` the kingdom writs (`shared_saddlebags`, `hue_and_cry`, `two_crown_siege`, `raise_the_roof`, `lead_rein`, `even_keel`). Grant `rook_post` and `strongbox` with `"slot":1`. Put the landing draft away on both instances with `press {"sprint":true}`, because the signal is dropped while a draft holds input.
- **What `coinfall` shows:**
  - `crew`: signals, ignored ones and why, rears, `last_signal` (what the host made of it), `near_crew`, `answering`, `siege`, `led`, `steered_frames`, `alarms` raised/refused, `rook` (open, max, loaded, coins taken), `pool`, `view` (the host's `CREW`), `x`, the host's `log`;
  - `places`: portals, builds under way, borders;
  - `stash.pooled`, `stash.host_notices` and `stash.seats` (what the host keeps for each seat's armour);
  - `signal` (key and pad).
- **Common Purse:** `debug.give {"amount":250}` on the host. Its overflow fills the pool (`crew.pool.count` up to `cap`), and the client's purse is refilled in one PAY per second up to the draw limit `15 + 5·island` a day; the host's log names each payment.
- **Signal:**
  - `press {"signal":true,"any_focus":true}` on an instance: `crew.rears` goes up there, and the host's `last_signal` says what it did.
- **Rook Post:**
  - The client stands at `teleport {"x":16.3}` (tower 16) with the host far away (`x` 90), then signals.
  - The rook takes up to 10 coins while the client stands, then `view.flights` shows the flight.
  - The host's log ends "N coins reached slot 0".
- **Lead Rein:**
  - Host at 35, client at 34 (no tower within 3 u).
  - Run `debug.move {"dx":25,"speed":1.0}` on the host, wait 0.7 s, then signal on the client.
  - `view.reins` [[0,1]], and on the client `led` true with `steered_frames` climbing.
- **Two-Crown Siege:**
  - Both monarchs go within 15 u of a portal in `places.portals`.
  - The host gets `siege` true, `view.siege` lists both slots, and `fields` has `Knight._portalDamage` set.
  - Do this by day only, and leave before greed come: the run-1797214193 host lost its crown by the portal.
- **Hits:**
  - Run `spawn {"name":"GreedKnight","dx":-8}` next to the client, outside the walls.
  - The client's `stash.host_notices` climbs and its `last_hit` says "host's word"; the host's `alarms.raised` goes up.
  - This ends the campaign if a crown goes, so do it last.

### Vagrant cards (Ragged Riders, Poorhouse, Hand-Me-Downs)

- **Setup:** seeded host plus a client, opt in, `press {"sprint":true}` on both, then `grant {"writ":"ragged_riders","seals":1,"slot":1}`.
- **What `coinfall` shows:** `ragged`: `aboard` per slot, `seals`, `away`, `owed`, `in_the_book`, counters, `saved` (the copy the last game save met), `drawn`.
- **People:** `vagrants` lists them with `camp`, `settler`, `free`, and each monarch with `running` and `hermit`. `{"op":"put","x":133,"n":4,"home":true}` adds camp people, `"settler":true` adds waiting ones, `{"op":"landfall"}` brings all riders ashore as after a crossing (not a real one).
- **Pickup and delivery:** teleport to a camp vagrant, walk over it with `move {"dx":4,"speed":1.2}`, then walk within 4 u of the castle. A drawn card hides the steed in shots: `press` sprint first.
- **Hire:** stand next to one at the castle, `pay {"ms":80}`.
- **Seat:** pay a hermit with `pay {"ms":3000}`. Hermits walk about, so repeat until `hermit` is true.
- **Hits:** `spawn {"name":"GreedKnight","dx":2}` outside the walls, and teleport home after the first hit. It empties the purse and takes the crown within seconds.
- **Reload:** `invoke {"class":"Managers","field":"game","method":"TriggerSave"}`, kill, relaunch with the sidecar as `--seed-home`.

### Royal Angler (fishing)

- **Setup:** seeded host, opt in, put the draft away, `grant {"writ":"royal_angler"}` (a client: `"slot":1`). It works before any `join`.
- **Cast:** stand still for a second, then `press {"signal":true,"any_focus":true}`. The same press puts the rod away.
- **`fish`** (host, test only): per player the fish left, pulls made, the row, and `next` (the next pull's number). `{"slot":1,"row":4,"missing":2,"u":0.01}` makes the next pull a purse of 20. Under 0.05 purse, under 0.09 pike, under 0.17 boot, if the row has opened them. A forced row holds only while a line is out or within 5 s of one.
- **What `coinfall` shows:** `crew.fishing`: `lines` (host), `last` catch, `drawn` (every part on this screen and where); `crew.view.lines` is what the host sent.
- **Riding off:** `press {"dir":1,"ms":400}` is the owner's own direction (the monarch does not move): the rod goes at once and the host hears `LET`. `move` moves the monarch without a key: only the host's 2 u backstop sees it.
- **Hit:** client at x -60, cast, then on the host `spawn {"name":"GreedKnight","dx":...}` 2 u from the client. Teleport home after the first hit. For every other check stay inside the walls by day (x -8): Greed's hit ends a line too, and a monarch without a crown cannot cast.
- **Save and quit:** `call {"class":"Game","method":"ShowMenuIfInGame"}` first, then `menu {"action":"save_quit"}`; the process ends.
- **Shots:** days differ in light. `set_time` to 10 or 11 h and try the next day until the sky is clear.

### Gold cards in the world (Torn Map, Penny Sapling, Beaters)

- **Setup:** seeded host and a client, opt in, `press {"sprint":true}` on both, `grant` `torn_map` and `beaters`, and `penny_sapling` (a client: `"slot":1`). On the seeded island the lawn at x -24 to -29 is open and bright; farther out is forest.
- **What `coinfall` shows:** `gold`: `marks` (the host's whole list; empty on a client), `view` (what this player may know), `lying` (coins that may root, for how long, and what keeps them), `deer` (`paid`, `mark` = "!"), `log`, `drawn`.
- **`mark`** (host, test only): `{"kind":"map","x":-26}` lays today's map with its X marks 1.5 u to each side, `{"kind":"tree","x":-27,"stage":4,"slot":1}` plants that player's tree (6 = a stump), `{"kind":"none"}` clears. A map comes by itself on reign days that divide by 3 (`debug.world` `reign_days`).
- **Torn Map:** the first X belongs to the client to stand on: host to x + 1.5, client to x - 1.5, 2 s. Each on their own X must do nothing.
- **Penny Sapling:** `drop` on the lawn, then `teleport` 3 u away. `debug.coins` on both must lose the coin as the sprout comes. Each `debug.set_time {"time":9}` after 9 h is the next morning. A teleport shorter than 4 u past a tree picks it.
- **Beaters:** one monarch within 5 u of a deer: "!"; the other within 5 u on its far side: 2 coins a side. Two players: 2 deer a day.
- **Greed and trees:** at night `spawn {"name":"GreedKnight","dx":4}`, teleport home, `mark` a tree at its x: a stump within a second.

## Mod manager (core, `manager.rs`)

The **Mods** entry sits under Options in the game's own menu column (`Main Buttons/Buttons`, a clone of the Options button); the screen it opens is built from clones of the same stone button inside the menu's canvas. No real keys on the rig: drive it with ctl `manager`.

| Command | What it does |
|---|---|
| `manager` `{open?, back?, toggle?: key, submit?: entry\|back\|key, cancel?, probe?}` | rows (`key` = `mods.<id>` or `packs.<id>`, name, about, on, held), `status` (the screen's line), `locked` + `lock_reason`, `pending` (rows that differ from this launch), the kmp.toml path and `writes`, `hooks` (3), `presses` (hook hits), the `entry` (active, sibling index, template, rect) and the `screen`. `submit` calls the game's `Button.OnSubmit` on our button (the press path through the hook; key, pad and click all end there), `cancel` the game's `Menu.OnCancel` (Back with the screen up). `toggle` writes without the screen. `probe` dumps the menu tree. |

Recipe (solo, seeded): seed `profiles/<prefix>0/Release/global-v35`, put a `kmp.toml` in a seed folder and launch with `--seed-home <dir> --keep-seed-toml`. `call {"class":"Game","method":"ShowMenuIfInGame"}` shows the game's menu (the same `Menu` at boot and after `move`; at boot the game shows no menu until a key, which the rig cannot press), then `manager {"submit":"entry"}`, `{"submit":"mods.counter"}`, `kmp-rig shot 0`, `{"cancel":true}`. Hash or diff `i0/home/kmp.toml` against the seed: only the switched line may differ. Relaunch with that file as the seed and check `mods` (the mod shows `disabled`) and `mods.net.mine` (it is out of the handshake). `menu {"action":"save_quit"}` quits the game in this build (there is no separate title screen to return to). Co-op lock: two instances with `--mods-off 1:counter`, `host` on 0, `join` on 1 (refused with "Can't join: mods differ"), then `manager {"submit":"entry"}` on 0 shows `locked` with the status line.
