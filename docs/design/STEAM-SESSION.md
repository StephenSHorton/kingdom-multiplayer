# Steam session (M7): our lobby, the Steam transport, vanilla isolation

How a real player hosts and joins with the mod, and how modded and vanilla games keep apart.
Code:
- `crates/kmp-net/src/steam.rs`: transport over ISteamNetworkingMessages.
- `crates/kmp-net/src/steam_lobby.rs`: lobby tags, join gates, member tracker, flat matchmaking.
- `crates/kmp-net/src/any.rs`: picks UDP or Steam at runtime.
- `crates/kmp-loader/src/steam_session.rs`: the game hooks and the ctl drivers.

The rest of the stack (kmp session, the M3 wrapper seam, N-player routing) is unchanged. The game
still sees only the synthetic ids of docs/design/TRANSPORT-SEAM.md. What M7 adds:
- the real Steam lobby around the session;
- a Steam transport under it.

Status: the logic is unit-tested. On the rig, the host side ran live on the real Steam client, and
so did a join through the lobby gates over the swapped transport (STATUS.md, M7 notes). A join between two Steam accounts has never run; it is UNVERIFIED. The steps are in
docs/TESTING.md, "Real Steam test".

## 1. Principle: the game never sees a real Steam id

M3 proved the game's own 2-player code works over synthetic ids:
- `0x0110_0001_7E00_0000 | peer` for players;
- `FAKE_LOBBY` for the lobby.

The Steam flow keeps that. Real Steam ids (the lobby, its members, the owner) live only in
`steam_session.rs` and the transport. After the host's lobby exists, the game's
`SteamPlatformManager.activeLobbyID` is set to `FAKE_LOBBY`. That one write keeps three vanilla
behaviours out of an N-player session:
- **`IsMemberInSteamLobby`** (inside `OnP2PSessionRequested`) walks the members of
  `activeLobbyID`. With the synthetic lobby it sees our kmp peers (coop.rs member hooks). Against
  the real lobby it would refuse every synthetic peer.
- **`OnLobbyChatUpdate`** compares the callback's lobby with `activeLobbyID`. When a member left,
  it ran `CloseP2PSessionWithUser` and `UNetRouter.Disconnect`, which drops the whole session.
  Real-lobby member changes now never match it. Leaves are handled by our transport (`PeerLeft`,
  then nplayer's per-slot teardown).
- **Invites** (`InviteUser` calls `InviteUserToLobby(activeLobbyID, ...)`; `DisplayFriendsOverlay`
  calls `ActivateGameOverlayInviteDialog(activeLobbyID)`) would send the synthetic id to Steam.
  Both Steamworks.NET wrappers are hooked: `FAKE_LOBBY` is translated to the real lobby (host:
  the hosted one; client: the one it is in), and with no real lobby the call is dropped. A
  synthetic invitee never reaches Steam.

## 2. Host flow

The player uses the game's own online menu. `UNetRouter._StartHosting` calls
`SteamPlatformManager.CreateLobby`, and what happens next:

1. `SteamMatchmaking.CreateLobby(ELobbyType, int)` hook: type friends-only, member cap
   `max_players` (kmp.toml; vanilla asks for 2).
2. Steam answers. Our part of `OnLobbyCreated(LobbyCreated_t)` runs BEFORE the game's code. The
   game's code sets `lobbyHost`, `inLobby` and `activeLobbyID`, then runs `UNetRouter.CommonCoreHost`
   (`isHost`, `Server_OnStart`, the menu routine's trigger). A managed exception there would
   unwind past a postfix; the rig saw one. Our part:
   - writes the tags through the flat API (`SetLobbyData` for each, then
     `SetLobbyMemberLimit(cap)`). The game has no `SetLobbyMemberLimit` call of its own, so
     nothing resets it.
   - starts a kmp `HostSession` (cap = `max_players`) over the Steam transport, with a
     `SteamPersona` name;
   - sets `activeLobbyID` to `FAKE_LOBBY` (section 1), right after the game's handler and again
     from the main-thread tick if that handler threw;
   - starts the member tracker.
3. Steam also sends the creator a `LobbyEnter_t` for its own lobby. If it arrives before
   `OnLobbyCreated`, a "creating" flag (set in the CreateLobby hook) passes it through untouched. Vanilla skipped it because
   `activeLobbyID` matched. Our `OnLobbyEntered` prefix skips it for the hosted lobby.
4. From here the host is exactly the M3/M5 host: kmp peers that complete our handshake send
   `STEAM_CONNECT`. The main thread hands each one to the game's own `OnP2PSessionRequested` with
   the peer's synthetic id, and the game runs its vanilla accept, world sync and catch-up path.

Lobby data (all strings):

| key | value |
|---|---|
| `kmp_mod` | `kingdom-multiplayer` (absent from every vanilla lobby: vanilla sets no lobby data at all) |
| `kmp_proto` | kmp-net protocol version (`wire::PROTO`) |
| `kmp_build` | GameAssembly.dll sha256, 64 hex |
| `kmp_ver` | mod version |
| `kmp_gproto` | the game's `NetworkProtocolVersion` as the mod set it |
| `kmp_cap` | player cap (also the Steam member limit) |
| `kmp_mods` | sha256 (64 hex) of the host's handshake mods list; shown only, no join gate (the kmp handshake refuses a different list as ModsMismatch and names the mods) |
| `kmp_udp` | test runs only: 127.0.0.1 UDP port of the swapped transport (section 6) |

The member tracker polls the real lobby's members every 250 ms through the flat API.

| Event | What the tracker does |
|---|---|
| A new member joins the lobby | `allow`: the transport accepts its session and probes it. |
| A member leaves | `disallow`: the transport emits `Disconnected(ClosedByPeer)`, so the kmp session reports `PeerLeft`. |
| A member stays 20 s without completing our handshake | `refuse` (section 5). |

The tracker learns which members completed the handshake from the transport: host peer, then
`conn_of`, then `steam_id_of`.

Leaving: the game's `LeaveActiveLobby` ends in `LeaveLobby(FAKE_LOBBY)`. The coop.rs hook calls
`steam_session::on_fake_lobby_left`. On the host it:
- leaves the real lobby;
- shuts the kmp host down (peers get our close);
- clears the session, so a second host in the same process works.

## 3. Join flow

The player joins in any of these ways; each ends in the game's `JoinLobby`, then
`SteamMatchmaking.JoinLobby`:
- **Steam invite**, accepted in the overlay: `OnLobbyInviteAccepted`, then `HandleInviteJoin`.
- **Friends list "Join game"**.
- **Boot with `+connect_lobby`**: `JoinLobbyFromBoot`.

1. **Pre-join gate** (`SteamMatchmaking.JoinLobby` hook). It requests the lobby data
   (`RequestLobbyData`) and checks the tags before anything is joined:
   - tags ours: join now;
   - `kmp_mod` present but anything else different: refuse with a reason, never join;
   - no data yet: hold. The game's `OnLobbyDataUpdated` for that lobby (hooked, swallowed while
     we wait) decides:
     - our tags: join;
     - data arrived without `kmp_mod`: a vanilla lobby, refused;
     - no callback within 5 s: join, and step 2 decides before any game connection.

   A held join is re-run on the main thread through the game's own `JoinLobbyFromBoot`, which
   comes back through the hook with a one-shot bypass. The game listens for `LobbyEnter_t` as a
   Callback, not as a CallResult on the returned handle, so returning 0 for the held call loses
   nothing. A refusal clears the game's `LobbyProcessing`.

   So a modded client never joins a lobby that is known to be vanilla. The only case that enters
   one is a lobby whose data never arrives; it is left at once in step 2.
2. **Enter gate** (`OnLobbyEntered(LobbyEnter_t)` prefix). This is the authoritative check: a
   member always has the lobby data. It refuses in these cases, leaves the lobby, clears the game's
   `LobbyProcessing` and shows one line:
   - `m_EChatRoomEnterResponse` is not success. Full (4) is the Steam member limit at work:
     "Can't join: game is full (4/4)".
   - The tags do not match. The game's own handler never runs, so no game connection is tried.

   On a match it opens a kmp `ClientSession` over the Steam transport to `GetLobbyOwner(lobby)`.
   The transport accepts only that owner. The game's handler is skipped for now.
3. Our handshake (hello, then welcome or reject) runs over the transport. On a welcome, coop.rs
   enters the **synthetic** lobby (`OnLobbyEntered(FAKE_LOBBY)`), and the game runs its vanilla
   join: `GetLobbyOwner` (synthetic host), `JoinRemoteGame`, `STEAM_CONNECT`, game handshake, world
   sync, catch-up, skin select. This is the M3/M5 path, unchanged.
4. If the kmp session ends before the game entered (Reject: Full, ModVersion, GameBuild,
   NotAccepting; handshake timeout), `steam_session` leaves the real lobby, clears
   `LobbyProcessing`, and shows the reason.
5. Leaving later: `LeaveLobby(FAKE_LOBBY)` also leaves the real lobby. The kmp client closes 3 s
   later, so the game's last messages go out first.

## 4. Steam transport (ISteamNetworkingMessages)

`SteamTransport<A: SteamMessagesApi>`. `SteamApi` is the flat API of the game's already-loaded
`steam_api64.dll` (`GetModuleHandleW`, never a second load). Tests use `steam_fake.rs`, a hub
with Steam's session rules:
- sending to a user accepts that user's session;
- a first message from an unaccepted user raises a request, and its messages wait;
- accept without a pending request fails;
- close is seen as `ClosedByPeer`;
- a send budget gives `LimitExceeded`.

| Item | Value |
|---|---|
| Channels | ours 0..3 map to Steam channel `0x4B4D00 + n`; probes use `0x4B4D40` |
| Reliable | `k_nSteamNetworkingSend_Reliable \| AutoRestartBrokenSession` (one reliable ordered stream per channel; game payloads ride GAME) |
| Unreliable | `Unreliable \| NoNagle`, at most 1200 bytes (limits.rs) |
| Max message | 524288 bytes, Steam's `k_cbMaxSteamNetworkingSocketsMessageSizeSend`, envelope included (limits.rs; the 74 KB world sync and a 512000-byte chunk fit) |
| Send buffer | raised to 8 MB (`SetGlobalConfigValueInt32(SendBufferSize)`); a send that still gets `k_EResultLimitExceeded` is queued per connection (16 MB cap) and flushed in order on the next poll, instead of dropping the peer |
| Liveness | `GetSessionConnectionInfo` every second; ClosedByPeer, ProblemDetectedLocally or Dead each produce `Disconnected` |

**Session requests: members of our lobby only.** We must not run Steam callbacks: the game owns
them, and Steamworks.NET uses manual dispatch. So requests reach the filter three ways; any one is
enough:
1. **Global callback.** `SetGlobalCallback_MessagesSessionRequest` registers a C function that
   only queues the requester's SteamID64. The transport decides on its next poll.
2. **Accept retry.** `AcceptSessionWithUser` is retried each second for allowed peers we have not
   heard from yet. It succeeds once their request is pending.
3. **Probe.** The side that expects a peer (the host for each new lobby member, the client for the
   owner) sends it a 1-byte message on the probe channel. Steam documents that sending to a user
   accepts that user's session.

The filter (`steam::decide`, pure): accept only ids in the allowed set (host: lobby members;
client: the owner), never an id in the refused set, never 0. Messages from anyone else are dropped
and counted (`dropped_unknown`), never surfaced. On top, the kmp session checks every message
(PROTOCOL.md): the sender comes from the connection, and the whitelist, sizes and rates apply.

The callback ordering (path 1) under manual dispatch is UNVERIFIED. Paths 2 and 3 are why the
design does not depend on it.

`SteamNetworkingMessage_t` offsets used: data 0x0, size 0x8, identity 0x10, channel 0xC0,
flags 0xC4. `steamcheck` checks size and data at runtime against `AllocateMessage`, plus the
identity helper round trip.

## 5. Vanilla isolation

| Case | What happens |
|---|---|
| Modded client, vanilla lobby | The pre-join gate refuses it before `JoinLobby`; the player sees "Can't join: that game is not running kingdom-multiplayer". If the lobby data never arrived, the lobby is entered and left at once, before any game connection. |
| Vanilla client, our lobby | Steam lets it into the lobby (no lobby-side filter exists). Its game sends the old-API `STEAM_CONNECT` and raises `P2PSessionRequest_t` on the host. The host's `OnP2PSessionRequested` hook never passes a real id to the game: it calls `CloseP2PSessionWithUser` and counts `vanilla_p2p_refused`. After 20 s without our handshake, the member tracker marks it refused (its Messages sessions are never accepted, and the old-API session is closed again). **Steam lobbies have no kick.** Its own game gives up through its connection-failed path (`HandleConnectionFailure`: the "connection failed" modal, then `CallDisconnect`) and leaves the lobby. It still holds a lobby slot until then. |
| Vanilla and modded games meeting anyway (seam off, stale session) | The game's own handshake refuses them. `NetworkBigBoss.NetworkProtocolVersion` (vanilla 9) is set to `0x4B4D0000 \| PROTO << 8 \| 9` = `0x4B4D0309` (1263338249 with PROTO 3; `0x4B4D0209` = 1263337993 with PROTO 2, and `0x4B4D0109` = 1263337737 with PROTO 1 in 0.1.0) at install, after `il2cpp_runtime_class_init`, so the static constructor cannot put 9 back. `SendClientHandshake` sends this static, and `RecvClientHandshake` compares the client's value with it and rejects a mismatch ("Denied incoming join due to invalid client protocol version"). These are the only two readers in the dump (static offset 0). |
| Old-API failure about a real id | `OnP2PSessionFailed` is hooked. A `P2PSessionConnectFail_t` for a real Steam id never reaches the game while the flow is on. Our players are synthetic ids, so such a failure is about a vanilla game we refused (or Steam itself). The game's handler starts `HandleConnectionFailure`, which disconnects as host, and `LeaveLobby(synthetic)` would then end our lobby and session for every player. That happened live on the rig. Synthetic ids and our own fallback modal (id 0) still reach the game. |
| Old modded vs new modded | `kmp_proto` / `kmp_build` / `kmp_ver` / `kmp_gproto` in the lobby data, then the kmp hello (proto, build hash, mod version), all exact matches. |

Normal launches: the seam, and with it this whole Steam flow and the protocol version change,
installs only with `coop_hooks = true` in kmp.toml (or a test profile). With `coop_hooks = false`
the game is vanilla and plays vanilla co-op with anyone. With `coop_hooks = true` it only meets
modded games.

All-or-nothing:
- Every name the flow uses is `req` in contract.txt. A missing one means no seam at all, so the
  game stays plain vanilla. A seam without the Steam flow would meet vanilla lobbies with the
  vanilla protocol version.
- If a detour itself fails to install, the flow stays off (every hook passes through) and the
  protocol version is not changed.

## 6. Same code, swapped transport (rig tests)

One Steam account cannot join its own lobby over P2P. Test profiles can therefore host a **real**
Steam lobby whose session runs over UDP: `steamhost {transport:"udp", port}`. The game's
`CreateLobby` runs, our hooks tag the lobby with `kmp_udp = port`, and the host session binds
127.0.0.1:port.

A second instance joins that lobby through the same gates (`steamjoin`). Only in a test profile,
`on_entered` takes the UDP port from the tags and opens the `ClientSession` over UDP instead of
Steam. The owner may be the local account here, which a real join refuses. From there everything
is the code a real player runs:
- the lobby gates;
- `start_session`;
- welcome, then the synthetic `OnLobbyEntered`, then the vanilla join;
- the panel and the leave path.

The kmp session and transport generic code are identical: `HostSession<AnyTransport>` /
`ClientSession<AnyTransport>`.

What only the two-account test can show: the Steam transport carrying packets, session-request
acceptance (any of the three paths), `JoinLobby`/`LobbyEnter_t` for a different account,
`LobbyDataUpdate_t` before joining, a full lobby, and a vanilla friend's experience.

## 7. UX

| Where | What |
|---|---|
| The game's remote-user panel (`Menu.SetRemoteUserPanel`, shown in the online pause menu), both sides | "Name +N  k/cap": the first other player's name, how many more, players/cap. Hooked, so every write by the game (connect, lobby-data updates) shows it, and it refreshes when the head count changes. |
| A refused join | One line through the game's generic dialog (`Menu.ShowGenericDialog`, `Start` with Confirm). If that interface cannot be called, the game's own connection-failed modal (`OnP2PSessionFailed`), with the reason in kmp.log. |
| Lobby full | Steam refuses the join at the member limit. The enter gate shows "Can't join: game is full (k/k)". A kmp-level Full reject shows the same. |

No tutorial text anywhere.

## 8. ctl drivers (test profiles)

| cmd | thread | what |
|---|---|---|
| `steamhost {transport?: steam\|udp, port?}` | main | the game's own `SteamPlatformManager.CreateLobby()` (the call `_StartHosting` makes). `udp` only in a test profile. |
| `steamjoin {lobby, simulate?, response?}` | main | `JoinLobbyFromBoot(lobby)` (the boot/invite join). `simulate` delivers `OnLobbyEntered(lobby, response)` as Steam would after a join. |
| `steamleave` | main | the game's own `NetworkBigBoss.Disconnect` (quit to menu). `UNetRouter.Disconnect` calls `LeaveActiveLobby`, and the game's own `CreateLobby`/`JoinLobby` call it first too. |
| `lobby {lobby?}` | main | read-back from Steam: owner, me, member limit, members, every tag. Also the platform fields (`activeLobbyID`), the status line, the counters, the hook hits and the Steam transport stats. |
| `protover {v?}` | main | get or set `NetworkProtocolVersion` (isolation test) |
| `steamcheck` | main | loads the Messages API, then reports the session-request callback, the send buffer and the message-layout self-check. No packet is sent. |
| `invitetest` | main | `InviteUser(0)`: shows the synthetic-to-real lobby translation. Invitee 0 is nobody; the overlay is never opened. |

## 9. Open

- The real two-account join (docs/TESTING.md, "Real Steam test").
- Hosting through the actual menu button was not driven: `steamhost` calls the same
  `CreateLobby`, not the menu's `_StartHosting` routine. That routine sets the router's
  `activeTriggerTarget`, so on the rig `CommonCoreHost` throws after `Server_OnStart` (the
  NullReferenceException is in Player.log). The game's state is still a host.
- The generic-dialog `Start` call resolves by name and parameter count on the concrete Haglet
  class. If a build changes that, the fallback modal is used (`dialog_fallbacks`).
- When a client leaves through the Steam flow, its kmp session closes but its puppets are left to
  the scene reload (nplayer's `clear_client_state` is not reachable from here without editing
  nplayer.rs). The rig `leave` command does both.
- Rich presence ("Join game" in the friends list) is Steam's own for lobby members. Not tested.
- The OnP2PSessionFailed guard has not run in the game (STATUS.md, M7 notes).
- A host that quits to the menu (`Disconnect`) ends the lobby and the session for everyone. That
  is vanilla host behaviour.
