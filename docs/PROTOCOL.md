# kmp-net protocol: envelope + handshake

Crate: `crates/kmp-net`. This document covers our own session protocol, which sits underneath the game's replication (RESEARCH.md option C). The game's own message format is out of scope here.

Topology: a star. Clients talk only to the host. The host relays between clients and stamps the origin.

All integers are little endian.

## 1. Transport layer

Every backend implements `transport::Transport`: `connect`, `send(conn, channel, reliability, bytes)`, `disconnect`, and `poll(now_ms) -> Connected | Disconnected(reason) | Message`.

The caller supplies the time (`now_ms`). The loopback hub therefore runs on virtual time.

### Limits (`limits.rs`, enforced by every backend through `limits::check`)

| Limit | Value | Source |
|---|---|---|
| Max reliable message | 524288 bytes | Steam `k_cbMaxSteamNetworkingSocketsMessageSizeSend`, read from the game's Steamworks.NET `Constants` |
| Max unreliable message | 1200 bytes | Ours: one datagram, so Steam never fragments unreliable data |
| Channels | 4 | Ours. ISteamNetworkingMessages has no hard channel count; every backend uses this fixed set |

The cap is on the whole message, envelope included. The game's world-sync chunk (up to 512000 bytes) plus our 16-byte header fits under it. A test covers this on loopback, on UDP, and in the session layer.

### Channels

| # | Name | Reliability | Use |
|---|---|---|---|
| 0 | CONTROL | reliable ordered | Handshake, peer join/leave |
| 1 | GAME | reliable ordered | The game's replication stream |
| 2 | BULK | reliable ordered | Big transfers (world sync chunks) |
| 3 | STATE | unreliable | Heartbeats, positions |

Reliable messages are ordered per channel only. On our transports, a BULK transfer does not hold up CONTROL or GAME.

### Backends

- **loopback** (`loopback.rs`): an in-process hub with fault injection on virtual time.
  - Per link: latency and jitter. Unreliable messages only: loss and duplication.
  - Reordering affects unreliable messages only; reliable messages keep their order per channel.
  - Stalls per link or per endpoint. Unreliable sends during a stall are lost.
  - `cut`: black-holes an endpoint with no events.
- **udp** (`udp.rs`): binds `127.0.0.1` only and refuses non-loopback addresses.
  - Datagram header: `"KM" | ver u8 | type u8 | nonce u32`.
  - Types: CONNECT, ACCEPT, DATA, ACK, UNREL, CLOSE.
  - The nonce is chosen by the connecting side and checked on every packet.
  - Reliable data: a sequence space per channel, 1150-byte fragments with `seq u32 | frag_index u16 | frag_count u16`, and selective acks (`channel u8, seq u32` entries).
  - Resend timeout: starts at 40 ms and backs off up to 1 s. A fragment unacked for 10 s drops the connection.
  - Send window: 64 unacked fragments per channel.
  - Receive side: accepts sequence numbers up to 4096 ahead of the next expected one, and buffers at most 2 x 524288 bytes out of order per channel.
  - Test-only send-loss emulation.
- **steam** (`steam.rs`): UNVERIFIED skeleton.
  - Uses ISteamNetworkingMessages through the flat API of the `steam_api64.dll` the game has already loaded (`GetModuleHandleW`, never a second load).
  - Our channel `n` maps to Steam channel `0x4B4D00 + n`.
  - Reliable sends use `Reliable | AutoRestartBrokenSession`. Unreliable sends use `Unreliable | NoNagle`.
  - It never runs Steam callbacks (they belong to the game). So the host pre-accepts allowed users (lobby members) with `AcceptSessionWithUser`, and relies on "sending to a user accepts their session".
  - Disconnects are detected by polling `GetSessionConnectionInfo`.
  - Unverified pieces: session acceptance without the request callback, and the `SteamNetworkingMessage_t` offsets (data 0x0, size 0x8, identity 0x10, flags 0xC4, taken from the game's Steamworks.NET layout).

## 2. Envelope

Every session message is one transport message:

```
offset size field
0      1    ver      envelope version, currently 1
1      1    kind     message kind (section 4)
2      2    origin   peer id; set by the host on host->client; clients send 0 and the host ignores it
4      8    session  session id from WELCOME; 0 only in HELLO
12     4    seq      per-sender sequence, one counter per (channel, reliability)
16     ...  payload  at most 524288 - 16 bytes
```

- **Sender identity always comes from the connection, never from the payload.** The host reports `HostEvent::Message { from }` using the connection's peer id. When it relays, it writes `origin` itself.
- **seq** on a reliable channel must be exactly the next expected value. On an unreliable channel it must be newer than the last one seen; older or duplicate messages are dropped quietly, because reordering is legal there.
- **Peer ids:** the host is always `1`. Clients get `2, 3, ...` in join order. Ids are never reused within a session.

## 3. Handshake

```
client                                   host
  |-- HELLO (CONTROL, session 0, seq 0) -->|
  |<-- WELCOME (CONTROL, seq 0)  ----------|  or  REJECT, then close after a short linger
  |<-- PEER_JOINED / PEER_LEFT ... --------|  (to everyone else when someone joins or leaves)
```

- **HELLO** payload: `proto u16 | game_build_hash [32] | mod_version str | name str | mods`. `str` = `len u8 | utf8`. Max `MAX_HELLO` = 546 + `MAX_MODLIST` (16417) bytes.
  - `proto`: `wire::PROTO` (currently 3: the mods list in HELLO/WELCOME and the mod channel kinds; 2 was the forward frame of docs/design/TWO-COPIES-PER-PC.md and the OP_GO join turn). Bump it on any wire change.
  - `mods` (PROTO 3): `hash [32] | count u8 | (id str | version str) * count`, at most `MAX_MODS` (32) entries. The sender builds it (kmp-loader: every mod that is on and in the handshake, sorted by id; hash = sha256 over `id \0 version \n` per mod). The host compares the joiner's list with its own by id and version (order and hash do not matter) and **refuses a different list** with REJECT ModsMismatch (Stephen, 2026-12-12; `SessionConfig::refuse_mods_mismatch`, on by default). A mod that is installed but turned off is not in the list, so it counts as missing; the debug mod is never in it. The hash is shown in `mods` / `status` and written to the Steam lobby tag `kmp_mods`.
  - `game_build_hash`: the build gate hash (TARGET.md).
  - `name`: for display only. It is never used for identity.
- **WELCOME** payload: `peer u16 | session u64 | max_peers u16 | count u16 | (peer u16 | name str) * count | host mods` (the host's `mods`, same layout as in HELLO).
  - The list holds everyone already in the session, the host included.
  - The envelope's `session` field must equal the payload's `session`, and it must not be 0.
- **REJECT** payload: `reason u8 | detail str`.
- **Reasons:** 1 Protocol, 2 GameBuild, 3 ModVersion, 4 Full, 5 NotAccepting, 6 Malformed, 7 Kicked, 8 Misbehaving, 9 HandshakeTimeout, 10 ModsMismatch.
  - ModsMismatch detail (`wire::ModsDiff`, at most 255 bytes): `h:<ids>|c:<ids>|v:<id>=<host ver>><joiner ver>,...|n:<left out>`, sections and items optional; `h` = mods only the host runs (the joiner lacks them or has them off), `c` = only the joiner, `v` = both in other versions, `n` = entries that did not fit. Adding reason 10 changed no layout, so `proto` stays 3; a peer built before it reads 10 as Unknown.
  - A REJECT after WELCOME is a kick.
- **The host checks, in this order:**
  1. The frame: HELLO, on CONTROL, reliable, session 0, seq 0, size within the cap.
  2. `proto`, read from the first two payload bytes before the rest is decoded: a peer on another protocol may lay HELLO out differently (PROTO 1 and 2 have no mods list), and it must hear `Protocol`, not `Malformed`. A PROTO 3 client meeting an older host gets that host's `Malformed` (the old host cannot read the longer HELLO); either way nothing is misread.
  3. `game_build_hash`.
  4. `mod_version`, which must match exactly. It is the loader's **full version** `<crate version>-<build id>` (e.g. `0.2.0-3da26f97`; build id = first 8 hex of the loader dll's own sha256), so peers must run the exact same build (Stephen, 2026-12-12): every copy of one release zip or one rig dll matches, any other build does not. The REJECT ModVersion detail is `h:<host version>|c:<joiner version>` (`wire::VersionDiff`), and the joiner sees "Can't join: host runs Crownkit X, you run Y." (at most 88 characters, else without the versions). The Steam lobby tag `kmp_ver` carries the same string, so the Steam flow refuses from the tags with the same line. Only the string's content changed, not the layout, so PROTO stays 3; a peer from before this change sends the bare crate version and is refused as ModVersion (an older host's free-text detail gives the line without versions). Rig runs can give one instance another build id with `kmp-rig launch --stamp <i>:<stamp>` (env `KMP_TEST_BUILD_STAMP`, honoured only with a test profile).
  4a. The mods list (ModsMismatch), before capacity: a joiner with other mods must fix that whether or not there is room.
  5. Whether it is accepting joins (`set_accepting(false)` during transitions).
  6. Capacity: `max_peers` counts the host.
- **Before WELCOME:** anything other than a valid HELLO gets REJECT Malformed. No HELLO within `handshake_timeout_ms` closes the connection.
- **On the client, before WELCOME:**
  - On CONTROL, only WELCOME or REJECT at seq 0 is accepted; anything else closes the connection.
  - Reliable order holds per channel only, so a GAME or BULK message the host sent right after WELCOME can arrive first. The client holds such messages (at most 256 messages and 4 x 524288 bytes; past that it closes) and replays them in arrival order after WELCOME.
  - Unreliable messages that arrive before WELCOME are dropped quietly.

## 4. Kinds and validation

Whitelist (`validate::Rules::default`). Each kind is bound to one channel, one reliability, a direction, a size cap and a rate limit (token buckets for both messages and bytes).

| kind | id | channel | dir | max payload | rate (msgs/s, burst) |
|---|---|---|---|---|---|
| HELLO | 1 | CONTROL | c->h | 546 | handshake only |
| WELCOME | 2 | CONTROL | h->c | 64 KiB | 50, 100 |
| REJECT | 3 | CONTROL | h->c | 512 | 50, 100 |
| PING | 4 | STATE (unrel) | both | 8 (`t_ms u64`) | 50, 100 |
| PONG | 5 | STATE (unrel) | both | 8 (echo) | 50, 100 |
| PEER_JOINED | 6 | CONTROL | h->c | 512 (`peer u16, name str`) | 50, 100 |
| PEER_LEFT | 7 | CONTROL | h->c | 2 (`peer u16`) | 50, 100 |
| GAME | 32 | GAME | both | max | 4000, 8000; 8 MB/s |
| BULK | 33 | BULK | both | max | 500, 1000; 128 MB/s |
| STATE | 34 | STATE (unrel) | both | 1184 | 500, 1000 |
| MOD_RELIABLE | 35 | BULK | both | max | 500, 1000; 16 MB/s |
| MOD_STATE | 36 | STATE (unrel) | h->c | 1180 | 200, 400 |

The loader runs the content-pack sync (docs/design/PACKS.md section 8) on MOD_RELIABLE with the reserved mod id `core:packs`, after WELCOME and before the game join; kmp-net itself carries it like any mod message (no layout change, PROTO stays 3).

- **Mod channel kinds (PROTO 3):** payload `mod id str | body`. The mod id is a string, not ECOSYSTEM 2.5's index into a sorted channel list, because peers with different mod lists may share a session and indices would misroute. `MOD_STATE` is latest-value state from the host; its cap (1180) leaves room for the 16-byte envelope and the 4-byte mux forward header, so a message to a second copy forwarded through another client still fits one datagram. kmp-net delivers both kinds as application messages; the loader (modnet.rs) drops and counts a message for a mod that is not on, and never treats it as a violation.

- Kinds below 32 are session-internal and fixed. Application kinds (32 and up) can be added or tuned with `Rules::set`.
- The defaults are generous on purpose: real rates are unknown until the M3 traffic capture, and a world sync must never trip a limit.
- Rate limits are counted when a message arrives, not when it was sent. After a stall (a receiver that stops polling, or a held link), a sender that stayed within its rate can land a whole backlog in one tick. Size each burst for the longest stall tolerated (up to `timeout_ms`), or a reliable-channel kick follows. Size the M3 numbers with this in mind.

### Failure policy

**A validation failure is never silent.** The host emits `HostEvent::Violation` and the client emits `ClientEvent::Violation`.

- **Reliable channel:** dropping the message would desync the game's replication stream (the PITT lane lesson). So the host kicks the peer at once with REJECT Misbehaving, and a client disconnects.
- **Unreliable channel:** the message is dropped and counts as a strike. At `max_strikes` (default 16) the peer is kicked.
- **Traffic from a non-host connection:** a client drops that connection.

## 5. Liveness

- Both sides send PING every `ping_interval_ms` (default 1000) on STATE. PONG echoes the timestamp, which gives the RTT (`ClientSession::rtt_ms`, `PeerInfo::rtt_ms`).
- Any received traffic resets the timeout. `timeout_ms` defaults to 30000, which is generous because a client loading an island may stall its tick.
- **On a timeout:**
  - The host removes the peer, emits `PeerLeft { reason: Timeout }`, and sends PEER_LEFT to everyone else.
  - A client emits `Disconnected(Timeout)`.
- Heartbeats never go on BULK.

## 6. Host relay helpers

`HostSession::send(target, kind, payload)` sends with origin = host. `HostSession::relay(origin, target, kind, payload)` forwards a peer's message with that peer as origin.

Both return the number of peers the message went to. Every target is attempted. A peer whose reliable send fails in the backend has a broken stream (its seq is spent), so the host drops it and reports `PeerLeft { reason: SendFailed }`; the other targets still get the message.

| Target | Recipients |
|---|---|
| `One(p)` | that joined peer |
| `CaughtUp` | joined peers flagged caught up |
| `CaughtUpExcept(p)` | the same, minus `p` (usual relay of a client's message) |
| `Joined` | every joined peer, caught up or not |
| `JoinedExcept(p)` | the same, minus `p` |

**Peers that are not caught up:** a joined peer starts with `caught_up = false` until the caller sets it with `set_caught_up`.

- `CaughtUp*` targets skip such a peer, and kmp-net buffers nothing for it.
- Covering what it missed is the caller's job. For the game, that is its world sync plus catch-up messages, after which M4 calls `set_caught_up(peer, true)`.

## 7. Tests (`cargo test --package kmp-net` through tools/build.ps1)

- **Unit tests:**
  - limits;
  - loopback ordering under jitter, loss, reordering, stalls, disconnect ordering and a failed connect;
  - UDP reassembly (out of order, duplicate, a stream that starts mid-message, a far-ahead sequence number), and refusing a non-loopback address;
  - envelope and handshake codecs;
  - validator: whitelist, direction, channel, reliability, size, session, sequence, staleness, rate;
  - the Steam loader's error paths (missing module, missing symbol).
- **`tests/multi_peer.rs`** (loopback, virtual time):
  - host + 8 clients under latency 15, jitter 25, 10% unreliable loss and 5% duplication, over 4 seeds;
  - one client is stalled for 1.5 s mid-stream;
  - all-to-all relay checked for completeness, order and origin;
  - a 512000-byte BULK chunk sent to all;
  - a ninth client is rejected as Full;
  - rejects for proto, build, mod version and not-accepting;
  - an origin spoof is ignored;
  - caught-up fan-out;
  - a silent peer times out;
  - a reliable violation kicks, while unreliable violations only add strikes;
  - a connection that never sends HELLO is dropped; garbage before HELLO is rejected.
  - GAME, BULK and STATE sent to a peer in the same tick it joins (20 seeds, jitter 40 ms) never break the join;
  - a fan-out where one peer's backend send fails still reaches the others, and drops that peer.
- **`tests/mods_channel.rs`** (PROTO 3): the same list (any order) joins and both sides see it; a different list is refused as ModsMismatch with the diff (a turned-off mod counts as missing), the host keeps running and admits a matching joiner; with `refuse_mods_mismatch = false` a different list joins; MOD_STATE host -> client only (a client send is NotAllowed) with its size cap; MOD_RELIABLE in order both ways; PROTO 1 and 2 HELLO layouts refused as Protocol.
- **`tests/udp_localhost.rs`** (real sockets on 127.0.0.1, real clock):
  - a full 524288-byte message, a zero-length message, and the size and channel caps, with 5% emulated loss (resends checked);
  - a connect to a dead port fails;
  - host + 3 clients at 3% loss: relay of 40 GAME messages each, a 300 KB BULK from each client, a 512000-byte BULK from the host, and leave propagation.
