# Two game copies per PC (4 players on 2 PCs)

Goal: Stephen's PC runs the host plus a second copy, and his friend's PC runs two copies. That is
four players, and each PC has ONE Steam account.

## Why the plain paths do not work

- **Steam peers are keyed by Steam id** (`steam.rs`: `by_id: HashMap<u64, ConnId>`). Two copies
  on one account are one Steam id, so the host could not tell them apart.
- **A second copy can't be a lobby member of its own.** Lobby membership belongs to the account.
  A second copy that joins the real lobby and later leaves it takes the account out of the lobby.
  The host's member tracker then disallows that Steam id, and the first copy drops too.
- **UDP stays on 127.0.0.1** (no open ports, no firewall prompts). So it can only connect copies
  on the same PC.

## Design: no open ports, the second copy always talks over loopback

```
PC A                                         PC B
copy A1 (host) <--- Steam (one id: B) ------ copy B1 (client) <--127.0.0.1-- copy B2 (second)
   ^                                           forwards B2 as sub-peer 1
   |127.0.0.1
copy A2 (second)
```

Both features are transport wrappers under the session layer (`kmp-net/src/mux.rs`, `Mux<T, L>`).
`HostSession`, `ClientSession`, coop.rs and nplayer.rs don't change. Every copy, local or forwarded,
runs its own kmp handshake (hello, ping, seq) end to end with the host. It gets a normal peer id and
its own player slot, with its own per-peer context, id window, puppet and steed.

1. **Mixed host.** The host's transport is its primary link (Steam, or UDP on the rig) plus an
   optional local listener on 127.0.0.1:`local_port`.
   - Primary conn ids pass through unchanged, so `steam_id_of(conn)` and the member tracker keep
     working.
   - Local conns appear to the session as `0x4000_0000 + id`.
2. **Forwarding.** Copy B1's transport wraps its link to the host. Once B1 has caught up (its
   own join is done), it opens a local listener on 127.0.0.1:`local_port`. Opening at the welcome
   was tried first: B2 then queued behind B1's and A2's catch-ups, ran past the game's own 20 s
   connect timeout and dropped back to the biome select (run-1797023353). Each local connection becomes a sub-peer `k` (u16,
   allocated in order and never reused on that link). Its raw messages travel up the same Steam
   (or UDP) connection with the same channel and reliability, framed as follows:

   | byte | field |
   |---|---|
   | 0 | `0xF7` (never the envelope version 1, so direct traffic is unchanged) |
   | 1 | op: 1 data, 2 close |
   | 2..4 | sub-peer id (u16 LE) |
   | 4.. | the copy's own kmp message |

   - **Host side:** the wrapper turns sub-peer `k` of conn `c` into a virtual conn
     `0x8000_0000 + n` (`Connected`, `Message`, `Disconnected`). The host session sees an ordinary
     new peer.
   - **Limits:** at most 3 sub-peers per link. A closed sub-peer id is ignored for good.
3. **Teardown.**
   - **Copy B2 leaves:** B1 sends close(k), and the host gets `Disconnected` for that peer only.
   - **The host drops sub-peer k** (kick, timeout, send failure): close(k) goes down, and B1
     closes B2's local connection.
   - **B1's link ends** (B1 leaves, Steam session lost, or the host's session disconnects B1): the
     host's wrapper queues `Disconnected` for every sub-peer of that link, and B1 closes its local
     connections. Nothing lingers until a timeout.
4. **One game join at a time (OP_GO).** The game's own connect (`NetworkBigBoss`
   ConnectionProcess) gives up 20 s after the lobby enter. The host admits one joiner at a time,
   so a joiner that entered while another one was still catching up timed out ("Connection failed
   due to timeout"), and a join that ended mid-admission could leave the host unable to keep its
   clients (run-1797023825, see Limits). Now a client of an N-player session (welcome max > 2)
   waits after the kmp welcome. It enters the game's lobby only when the host sends control op
   `OP_GO` (7), and the host sends it to one waiting peer at a time. A peer waits when it is
   kmp-joined but has not sent its STEAM_CONNECT yet. The host sends `OP_GO` only when no game
   join is in progress or queued and `joinAvailable` is true. A peer that was told and does not
   connect within 30 s loses its turn to the next one. This applies to every N-player join, not only
   second copies. 2-player sessions are unchanged.
5. **Version gate.** `PROTO` is 2 and the mod version is 0.2.0. A 0.1.0 host would read a forward
   frame as a malformed reliable message and kick B1. The hello check refuses mixed versions first.

## Second-copy mode (the copy started by the launcher)

Env `KMP_SECOND_COPY=1` (set by the launcher; the rig sets it with `--second-copy`):

- **Saves:** isolation like a test profile, and fail-closed. `get_persistentDataPath` points to
  `%LOCALAPPDATA%/kingdom-multiplayer/profiles/second` (the rig's own profile name in rig runs),
  and Steam stats, PlayFab and analytics are stubbed. No forced mute, no ctl, no window or fps
  changes. `runInBackground` is on.
- **Steam guard:** the lobby hooks stay installed in a blocking mode.
  - The modded `NetworkProtocolVersion` is still set, or the host's game would refuse the copy.
  - Real `CreateLobby` and `JoinLobby` (including an invite the shared Steam client hands this
    process) are refused with a dialog line.
  - A real `LobbyEnter_t` or `LobbyCreated_t` is swallowed, and the guard never leaves a real lobby.
  - Invites are dropped.
  - A `LeaveLobby` for any real lobby is not sent to Steam (only the synthetic lobby's leave runs).
  - Old-API P2P session requests from non-kmp ids are refused (never accepted for the account).
  - Fail-closed: guard mode is on before the first hook goes live, and a second copy whose guard
    is incomplete (seam not installed, a contract gap, a Steam hook or the protocol set failed)
    terminates before game code runs, like a test profile without its isolation hooks.
- **Auto-join:** while not in a session and once the game runs a campaign or the title menu
  (ProgramDirector RunningGame, then 5 s to settle), it joins 127.0.0.1:`local_port` (its own
  kmp.toml).
  - **At the biome select** (a fresh profile, or the game dropped back there after a failed join),
    it starts a local campaign in its own profile first (the `newgame` presses, at most once every
    30 s).
  - **Retries:** a try refused before the game joined (the first copy is not hosting or joined
    yet, or not caught up) is retried 10 s later.
  - **After a leave** (the game's quit-to-menu or connection failure, or ctl `leave`), it waits
    20 s, then joins again.
  - **A session that ends while in the joined world** (host or relay gone): it leaves the game
    through the game's own disconnect.
  - Close the window to stop.
- **First copy:** while a local copy is connected (host-local or forwarded), it sets
  `Application.runInBackground = true`, so it keeps simulating when the other window has focus.

Config (`kmp.toml`): `local_port = 47390` (0 = off). The first copy listens there while it hosts
or is joined. The second copy joins it there. Log lines: `local copy: host listens on
127.0.0.1:P`, `forward: sub-peer k for local copy (local conn c)`, `forward: sub-peer k of conn c
opened as conn 0x8000000n`, `forward: sub-peer k closed (...)`.

## Launcher

`Start second copy.bat` runs `tools/second-copy.ps1`:

- **Too old:** it also refuses a dll without second-copy mode (no `KMP_SECOND_COPY` in its bytes,
  that is 0.1.0). Started that way, the copy would run on the real saves with the normal lobby flow.
- **Start:** it finds the game folder the way the installer does and refuses if our `version.dll`
  is missing. It then starts `KingdomTwoCrowns.exe` directly with:
  - `SteamAppId`/`SteamGameId` 701160;
  - `KMP_SECOND_COPY=1`;
  - `KMP_HOME=%LOCALAPPDATA%/kingdom-multiplayer/second`;
  - `-screen-fullscreen 0 -screen-width 1280 -screen-height 720`;
  - `-logFile <home>/Player.log`.
- **Its own kmp.toml:** `local_port` is copied from the main kmp.toml, which is only read. ctl
  and mute are off.
- **Registry:** it snapshots the `Screenmanager*` values under `HKCU\Software\noio\KingdomTwoCrowns`
  and restores them when the copy exits, so the main game does not start windowed afterwards.
- **One at a time:** a named mutex allows one second copy.
- **`-DryRun`:** prints the plan as JSON (tests use it).

## Limits and open points

- **A lost game is unjoinable.** After a game over the host's `joinAvailable` stays false
  (`Game.PreExitCampaign` enters an unjoinable segment), so a copy that left cannot rejoin. That is
  vanilla behaviour. On the rig, night 1's wave takes idle crowns a few minutes into a fresh
  campaign, and `twopc-play` has to finish before that.
- **Host after repeated joins that end mid-admission (seen once, before OP_GO).** In
  run-1797023825 a forwarded copy timed out during its admission three times in a row. The third
  time, the host's Pk reuse logged `SetLocalSyncState` NullReferenceException. About 10 s later
  both other clients dropped with the game's "heartbeat timeout", and the host stayed unjoinable.
  OP_GO removes the trigger in the normal flow, but the host's teardown of a peer that leaves
  during its join is still not proven safe (STATUS M5: coded, unit-tested only).

- **Steam lobby member limit:** it counts accounts, not players. `max_players` still caps the kmp
  session, which includes local and forwarded copies.
- **Input:** both windows on one PC share the keyboard focus. Whether Rewired reads a gamepad for
  the unfocused window is untested.
- **PlayerPrefs:** both copies write the same `HKCU` PlayerPrefs. Only the window values are
  restored.
- **A second ISteamNetworkingMessages user on one account:** copy 2 never loads the Messages API.
  Whether Steam still delivers B1's messages correctly with B2 running on the same account can
  only be checked on two PCs.
- **Size limits:** a forwarded message has 4 header bytes. The session keeps them free in every
  message (`wire::FWD_RESERVE`: GAME/BULK payloads up to 524288 - 16 - 4, STATE up to
  1200 - 16 - 4), so whatever the session lets anyone send also fits forwarded, both ways
  (test `session_size_limits_hold_through_forwarding_both_ways`). The mux still counts and drops
  an oversize frame (`dropped_oversize`; a reliable one closes that sub-peer) as a backstop. The
  game's largest message is about 74 KB.
