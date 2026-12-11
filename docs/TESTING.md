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

## Commands

| Command | What it does |
|---|---|
| `kmp-rig launch --count N [--ttl 900] [--base-port 47100] [--fps N] [--min-free-gb 12] [--boot-timeout 180] [--settle 15] [--dll <path\to\version.dll>] [--foreground]` | Starts a detached supervisor, then waits until every instance reaches the menu: the title menu (`RunningGame`) with a saved campaign, or the biome select screen (`ShowingSplash`) with a fresh profile. Prints each instance's status and the resource figures. |
| `kmp-rig status` | Shows the run phase, then for each instance: PID, whether it is alive, the control-channel `status` reply, and RAM, CPU and GPU memory. |
| `kmp-rig cmd <i> '<json>'` | Sends one request line to instance `i` and prints the reply. |
| `kmp-rig logs <i> [--player] [--tail N]` | Shows the tail of the instance's `kmp.log`, or its `Player.log` with `--player`. |
| `kmp-rig shot <i>` | Captures instance `i`'s window with PrintWindow (no focus change, no input) into `<run>\shot-i<i>-<unix>.bmp`. |
| `kmp-rig kill` | Stops the run. The supervisor kills the instances, restores the registry, re-hashes the save trees and prints `isolation.txt`. If the supervisor is already dead, `kill` cleans up itself. |

Agent note: a launch from a tool shell can hold that tool call open until the detached supervisor exits. Start `launch` as a background task, then use `status`, `cmd` and `kill` from other calls.

## What the supervisor guarantees

- **One run at a time.** It holds the named mutex `Global\kingdom-multiplayer-rig` for the whole run.
- **Never touches a game you are playing.** It refuses to start while any `KingdomTwoCrowns.exe` is running.
- **Only the known build.** It checks the `GameAssembly.dll` sha256 against `TARGET.md` and stops on a mismatch. It also checks that `version.dll` is installed.
- **Your loader, not someone else's.** Several agents build different `version.dll`s and the game folder holds one. Pass `--dll <path>`: the supervisor copies it into the game folder only after it holds the rig mutex and has checked that no game runs, verifies the sha256, and writes `dll.txt` (source, sha256, previous sha256) into the run folder. Without `--dll` it records the sha256 of whatever is installed. Never copy a `version.dll` into the game folder by hand while another run may hold the mutex.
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
- **Auto-stop.** The run stops on `kmp-rig kill`, when the TTL runs out (default 900 s), or when every instance has exited.

Run folders are `%LOCALAPPDATA%\kingdom-multiplayer\rig\run-<unix time>\`. Each holds `rig.log`, `state.txt`, `measure.txt`, `before.txt`, `isolation.txt`, `noio-registry.reg`, and `i<k>\` with `Player.log` and `home\logs\kmp.log`. `rig\current` names the latest run.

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
| `quit` | main | replies, then calls `Application.Quit()` on the next tick |
| `call` `{class, method, image?, ns?}` | main | invokes a static zero-argument managed method and returns its value (string, bool or number) |

Later milestones add commands with `ctl::register(Command { name, main_thread, handler, help })`.

M3 co-op commands (registered by `coop.rs` when the seam hooks are installed; details in docs/design/TRANSPORT-SEAM.md):

| cmd | thread | what |
|---|---|---|
| `newgame` `{biome?, change?}` | main | at biome select: presses select until the campaign runs (also passes a joiner's skin select) |
| `host` `{port}` | main | kmp-net host on 127.0.0.1:port; the game becomes host without a Steam lobby |
| `join` `{port}` | main | kmp-net client to 127.0.0.1:port; the game joins through its own lobby-entered path |
| `move` `{dx or x, speed?, ms?}` | main | walks the local monarch |
| `net` | network | kmp session, peers, counters, events, hook hits |
| `latehook` `{class?, method?, ms?, suspend?}` | network | mid-game detour install/remove proof |
| `timescale` `{v}` | main | `Time.timeScale` |
| `invoke` `{class, field?, method, args?}` | main | instance call on a singleton (bring-up) |

`status` also reports `coop` (router flags, `join_available`, P1/P2 x, kmp mode).

Two-instance co-op, in order: `launch --count 2`; `cmd 0 {"cmd":"newgame"}` and `cmd 1 {"cmd":"newgame"}`; wait for `newgame done` in both kmp.logs; `cmd 0 {"cmd":"host","port":47300}`; `cmd 1 {"cmd":"join","port":47300}`; wait for "Successfully caught up to host!" in instance 1's Player.log; `cmd 1 {"cmd":"newgame"}` (skin select); `cmd 1 {"cmd":"move","dx":12}`; compare `status` positions on both. Each session writes `capture.tsv`/`capture.bin` into the instance's home folder (docs/design/CAPTURE-NOTES.md).

Three-instance co-op (M4), in order: `launch --count 3`; `newgame` on 0, 1 and 2, and wait for `newgame done` in all three kmp.logs; give the campaign time after `newgame done` (both passing runs hosted at least 170 s after it: M4 about 170 s, the verifier about 6 min; M4 once saw "Denied incoming join, due to unjoinable activity" in the host Player.log, cause not established); `cmd 0 host`; poll `status` on 0 until `coop.join_available` is true (`host` itself sets it through `Server_OnStart`, so it stays false until then, however long you wait); `cmd 1 join`; wait for "Successfully caught up to host!" in instance 1's Player.log; `cmd 1 newgame` (skin select); wait for `peer 2 slot 1 caught up` in instance 0's kmp.log; `cmd 1 move`; `cmd 2 join` (it is queued and admitted once peer 1 is caught up); wait for the catch-up line in instance 2's Player.log; `cmd 2 newgame`; wait for `slot 2 caught up` in instance 0's kmp.log. Then `status.players` on each instance lists every global slot (`slot`, `x`, `local`/`puppet`); `net.np` on the host has per-peer state and counters (`dispatch_exceptions`, `invariant_fires`, `route_fallback`, `rec_mismatch` must stay 0).

M4 commands:

| Command | Thread | Does |
|---|---|---|
| `drop` `{currency?}` | main | the local monarch's `TryDropCurrency` (default coin); reports the wallet before and after |
| `objects` `{class}` | main | `FindObjectsOfType` count and sorted x of an Assembly-CSharp class (world observable, e.g. `DroppableCurrency`) |

## Second instance

Several instances start without any workaround:
- Unity has no single-instance lock in this build (`boot.config` has no single-instance setting).
- With `SteamAppId` set, `SteamAPI_RestartAppIfNecessary` does not relaunch through Steam.
- Each instance logs in to the same Steam account through the local Steam client.

See STATUS.md, M2 notes, for the measured figures.
