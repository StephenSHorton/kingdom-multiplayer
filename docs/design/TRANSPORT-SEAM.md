# Transport seam (M3 decision)

Where our transport (kmp-net) plugs into the game's own co-op, and how a game is hosted and joined
without the Steam lobby UI. Implemented in `crates/kmp-loader/src/coop.rs`. Proven live on
2026-12-11 with `kmp-rig launch --count 2` (see STATUS.md, M3 notes).

## Decision: hook the Steamworks.NET P2P wrappers

The game talks to its peer through `SteamNetworkConnection` (one per remote, batches messages as
`[i16 count][u8 code][payload]...` and flushes once per poll) and a connect routine in
`UNetRouter`. Both reach Steam only through the managed Steamworks.NET wrappers in
`com.rlabrecque.steamworks.net.dll`. A cross-reference scan of the dump showed that every game call
site calls the wrapper's own method (no inlined copies, no shared/folded bodies), so one detour per
wrapper covers both the connection and the connect bootstrap:

| Wrapper | What our hook does while a kmp session is active |
|---|---|
| `SteamNetworking.SendP2PPacket` | packet to a synthetic id -> kmp-net (see below); else the real call |
| `SteamNetworking.IsP2PPacketAvailable` | answers from our inbox for that Steam channel |
| `SteamNetworking.ReadP2PPacket` | copies the next inbox packet, reports the synthetic sender id |
| `SteamNetworking.GetP2PSessionState` | synthetic id -> "connection active" |
| `SteamNetworking.AcceptP2PSessionWithUser` / `CloseP2PSessionWithUser` | synthetic id -> success, never sent to Steam |
| `SteamMatchmaking.GetLobbyOwner` | synthetic lobby -> synthetic host id |
| `SteamMatchmaking.GetNumLobbyMembers` / `GetLobbyMemberByIndex` | synthetic lobby -> host + joined kmp peers |
| `SteamMatchmaking.LeaveLobby` | synthetic lobby -> no-op |

With no session, every hook is a pass-through to the real wrapper. Hooks are installed at
post-init (before game code runs) only with a test profile or `coop_hooks = true` in kmp.toml, so
normal launches stay vanilla. All names are resolved through the il2cpp API and listed in
`data/contract.txt`.

Why not hook `SteamNetworkConnection` itself: the wrapper seam is smaller (plain byte buffers,
no game types), also covers the connect handshake in `UNetRouter`, and leaves the game's batching,
handlers and catch-up logic untouched. M7 replaces the transport under the same seam.

### Packet carriage

- One kmp-net message kind (`GAME`, reliable ordered) per game packet; payload =
  `[u8 steam channel][packet bytes]`. Every vanilla send uses reliable send type and channel 0;
  other values are carried reliable and logged.
- Inbox per process: `(sender id, channel, bytes)`; available/read take the first packet of the
  requested channel. A packet larger than the game's read buffer is dropped and counted
  (`oversize_reads`, never seen).
- A background thread (`kmp-net`) ticks the session every ~1 ms under a mutex; it makes no il2cpp
  calls. Everything that touches the game runs on the main thread from the tick pump.
- Largest packet seen: the world sync, ~74 KB in one packet (limit ~512 KB per kmp-net message).

### Synthetic Steam ids

All rig instances log in to the same Steam account, so the real ids cannot tell peers apart.
Peers get `0x0110_0001_7E00_0000 | peer` (individual account, universe 1; host = peer 1), the lobby
is `0x0184_0000_7E00_0001`. They never reach Steam: every wrapper that would pass one on is hooked.

## Host without the lobby UI (`host {port}`)

The menu's hosting routine creates a Steam lobby, waits for its callback and then runs the
router's common host start. Our `host` command skips the lobby and does the same host start
itself:

1. start a kmp-net host on `127.0.0.1:port` (player cap from `max_players`);
2. set `UNetRouter.isHost` and run `NetworkBigBoss.Server_OnStart` (as the common host start does);
3. mark `SteamPlatformManager` as lobby host / in lobby with the synthetic lobby id.

The game then reports `joinAvailable = true`. When a kmp peer's first game packet is the one-byte
`STEAM_CONNECT`, the network thread queues it as a session request and the main thread calls the
game's own `SteamPlatformManager.OnP2PSessionRequested` for that peer's synthetic id. From there the
game runs its vanilla accept path (lobby membership check through our lobby hooks, accept,
connection creation, `Server_HandleOnConnect`, handshake, world sync, catch-up).

## Join without the lobby UI (`join {port}`)

1. connect a kmp-net client to `127.0.0.1:port`;
2. once the host welcomes us, the main thread calls the game's own
   `SteamPlatformManager.OnLobbyEntered` with a synthetic lobby-enter event.

The game runs its vanilla join path: lobby owner lookup (our hook), `JoinRemoteGame`, connection
process, `STEAM_CONNECT` to the host, `ConnectToUnetServerForSteam`, handshake, world sync, catch-up,
then the joiner's monarch skin select (the same BiomeSelect screen; `newgame` presses select there
too). The joining instance must already be in a running game or the title menu
(`Game.AcceptsMultiplayerInvites`), so `newgame` runs on both instances first.

## Test drivers (ctl, main thread unless noted)

| cmd | what |
|---|---|
| `newgame {biome?, change?}` | presses select on BiomeSelect (`MoveScreenVertical(-1)`, the call its input routine makes) every 1.5 s until the campaign runs; also passes the joiner's skin select |
| `host {port}` / `join {port}` | as above |
| `move {dx\|x, speed?, ms?}` | walks the local monarch (`playerOne` on host, `playerTwo` on a client) with `Mover.SetGoalNoHaglet`, re-applied every 250 ms until reached |
| `net` (network thread) | kmp session mode, peers (caught-up mirrored from `host_hasClientCaughtUp`), packet counters, events, hook hit counts, capture line count |
| `latehook {class?, method?, ms?, suspend?}` (network thread) | installs a counting pass-through hook on a running per-frame method from the ctl thread, waits, removes it; reports the write mode |
| `timescale {v}` | `Time.timeScale` for tests |
| `invoke {class, field?, method, args?}` | instance call on a singleton or one of its fields (bring-up) |

`status` gains a `coop` object: router flags, `join_available`, `positions.p1_x/p2_x`, kmp mode,
client state, peer count, violations.

## Mid-game detours (STATUS open issue, fixed)

`detour::write_code` now writes a patch either as one aligned 8-byte compare-exchange (when the
first instruction alone is replaced and the 5 bytes sit inside one aligned word: no thread can see
a torn instruction) or with every other thread suspended and none standing strictly inside the
patched bytes (retry otherwise). No allocation or logging happens while threads are suspended.
`remove` uses the same path. Proven live with `latehook` (both modes) and by the unit test
`install_while_other_threads_run_it`.

## Known limits (M3)

- 2 players only (the game's own cap); M4/M5 extend it.
- The joiner's ProgramDirector state stays `JoiningGame` after its skin select although both
  monarchs are in the world and synced; not investigated yet.
- kmp-net carries game packets only; no kmp-level keepalive beyond kmp-net's own.

## M7: real Steam lobby around the seam

The game still sees only the synthetic ids above. The real Steam lobby (tags, cap, invites), the ISteamNetworkingMessages transport and vanilla isolation sit outside the seam: docs/design/STEAM-SESSION.md. `Sess` is now over `kmp_net::any::AnyTransport` (UDP for `host`/`join`, Steam for real players).
