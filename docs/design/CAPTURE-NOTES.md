# Capture notes (M3): vanilla 2-player traffic over our transport

Observed live on 2026-12-11 (rig run `run-1796984616`, fresh campaign on the first land, host
instance 0, joiner instance 1, ~60 s of play including one join, two monarch walks). Message
names from research/NETCODE.md. Only codes, sizes and framing here: no game code.

## Where the capture is

Each instance with an active kmp session writes into its `KMP_HOME` (in the rig:
`<run>\i<k>\home\`):

- `capture.tsv`: one line per packet (`kind=pkt`: time ms, dir in/out, kmp peer, Steam channel,
  length, message count, first message code, hex of the first 1024 bytes) and one line per
  outgoing message (`kind=msg`: code and length taken from the connection's batch size before and
  after `SteamNetworkConnection.Send`; `batch-flushed` marks a message that started a new batch).
- `capture.bin`: every packet in full: `[u64 t_ms][u8 out][u64 steam id][u8 channel][u32 len][bytes]`.

## Framing (confirmed)

- A packet is one flushed batch: `[i16 LE message count][message]...`, each message
  `[u8 code][payload]`. Messages per packet: 1 (262 packets), 2 (63), 3 (12), 5, 9.
- All traffic used Steam channel 0 and the reliable send type.
- The session opens with the joiner's bare one-byte packet `14` (STEAM_CONNECT, no count prefix),
  answered by the host with a normal batch holding STEAM_CONNECT.
- WORLD_SYNC_TRANSMISSION (85) went out as a single ~74 KB message in one packet; its payload is a
  gzip stream (starts `1f 8b 08`).

## Message codes seen

Length = message size including the code byte.

| Code | Name | Sender | Count | Length (min/avg/max) |
|---|---|---|---|---|
| 20 | STEAM_CONNECT | host | 1 | 1 |
| 30 | HEARTBEAT | both | ~1/s each | 5 |
| 31 | HEARTBEAT_ACK | both | ~1/s each | 5 |
| 40 | INITIAL_CONNECT_CLIENT_HANDSHAKE | joiner | 1 | 9 |
| 41 | INITIAL_CONNECT_CLIENT_HANDSHAKE_ACK | host | 1 | 1 |
| 42 | INITIAL_CONNECT_CATCHUP_REQUEST | joiner | 1 | 1 |
| 43 | INITIAL_CONNECT_PLAYER_MODEL | host | 6 | 67 |
| 44 | INITIAL_CONNECT_EMBLEM | host | 2 | 57 |
| 45 | INITIAL_CRPC_CATCHUP_COMPLETE | host | 1 | 1 |
| 46 | INITIAL_CONNECT_CLIENT_READY | joiner | 1 | 1 |
| 50 | NOTIFY_CURRENT_BIOME | host | 1 | 15 |
| 60 | ALLOW_PLAYER_REROLL | host | 1 | 5 |
| 62 | SELECT_PLAYER_SKIN | joiner | 2 | 6 |
| 70 | STATIC_ROOT_RPC | both | host 15, joiner 3 | 6/44/203 (host), 9/14/25 (joiner) |
| 80 | WORLD_DATE_UPDATE | host | 1 | 9 |
| 83 | WORLD_ISLAND_DATE_UPDATE | host | 1 | 22 |
| 84 | WORLD_SYNC_TRANSMISSION_REQUEST | joiner | 1 | 1 |
| 85 | WORLD_SYNC_TRANSMISSION | host | 1 | 74402 |
| 87 | WORLD_SYNC_REIGN_INFO | host | 1 | 4469 |
| 100 | WORLD_DYNAMIC_CRPC | both | host 276, joiner 42 | 8-14 |
| 110 | WORLD_POOL_CATCHUP | host | 51 | 5/222/7257 |
| 111 | WORLD_POOL_SPAWN | host | 9 | 12 |
| 112 | WORLD_POOL_DESPAWN | host | 1 | 3 |
| 120 | CHALLENGE_RANK_UP | host | 1 | 9 |

Not seen in this run: 21, 22, 51, 61, 81, 82, 86, 90, 130.

## Order of a join (non-periodic messages)

- Joiner: 40 (handshake), 70, 84 (world sync request), 42 (catch-up request), 70, 62, 62 (skin
  select), 46 (client ready), 70.
- Host: 20, 41 (handshake ack), 43 x2, 50 (biome), 70, 85 (world sync), 70, then 110 x51 (pool
  catch-up), 43/44 (player models, emblems), 45 (catch-up complete), 60, 80, 83, 87, 111, 112, 120.
- The joiner logs "Successfully received world sync data from host" and then "Successfully caught
  up to host!"; the host logs "Catchup Complete!" and sets `host_hasClientCaughtUp`.

## Volume

- Whole join + ~60 s: host -> joiner ~95 KB in 340 packets (78% of it the world sync), joiner ->
  host ~1 KB in 120 packets.
- Steady state is heartbeats plus WORLD_DYNAMIC_CRPC (positions and similar, 8-14 bytes each).
  Walking one monarch produced a few dozen code-100 messages.

## For M4/M5

- Code 100 carries per-object dynamic state from either side; the joiner's own monarch movement
  goes joiner -> host as code 100 (P2 position moved on the host to within 0.02 units).
- Catch-up is per connection: 42 starts it, 110/43/44 fill it, 45 ends it, 46 marks the client
  ready. A third peer needs the same sequence per peer (M4: per-peer catch-up flags).
