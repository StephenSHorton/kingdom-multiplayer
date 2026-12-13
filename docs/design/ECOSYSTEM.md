# ECOSYSTEM: from one multiplayer mod to a Kingdom mod kit (Crownkit)

Status: design, 2026-12-11. The ecosystem is named **Crownkit** (Stephen, 2026-12-12); the repo and the `kmp-` crates keep their names. Much of it is built since; STATUS.md says what. It is based on research/ECO-OWN-SYSTEMS.md (what ww, pitt, Rimkit and sentou-koubou teach), research/ECO-CONTENT.md (what the game allows for content) and research/ECO-API.md (runtime and API options). Where those three disagree, this doc picks one answer and says so. STATUS.md stays the one source for what is built and proven.

---

## Plain English (for Stephen)

**What it becomes.** `version.dll` turns into a small **core** that loads mods: it knows the game (il2cpp, hooks, the command channel, saves, net) and hands that to mods through one API. Multiplayer becomes one mod among several. Content (steeds, critters, Greed) is mostly **content packs**: a folder with a TOML file and PNG sprite sheets, no code. Anything a pack cannot describe (a chain gun) is added once as a reviewed "ability kind" in the first-party content mod, and then any pack can use it by name.

**Should we start now?** Yes, partly. Some of it touches nothing the co-op work is proving, so it can start right away:
- the MCP debug server outside the game (`kmp-rig mcp`), over the commands that already exist;
- the hook multiplexer and command namespacing, unit-tested only;
- the content-pack schema and validator;
- dump research for the content id and save questions;
- the villager counter's read side (single player / host).

What waits: moving `coop` / `nplayer` / `rules` into a multiplayer mod waits until the current release candidate lands. I read "release candidate" as **the M5/M6 re-proof on build 27314101** (3+ instances, recruit from slot >= 2, any-crown loss, boat, scaled waves). STATUS.md does not use that term. The mods hash in the handshake and the mod net channel ride along with M7, because the handshake changes there anyway. Content that has to sync in co-op waits for both.

**What the game lets us do, honestly.**
- New content is a **runtime clone of an existing prefab with new sprites and numbers**. Unity AssetBundles are stripped from this build, so there is no editor pipeline.
- New art **rides a vanilla animation's frame count and timing**: we swap each frame's sprite. We cannot add new animation clips or add frames.
- New behaviour (chain guns, a new Greed AI) is native Rust code driving the game's own pieces (arrow firing, scanners, damage). The game cannot gain new C# classes.
- Saves always hold vanilla values. Removing a mod leaves a save that loads, with modded steeds turned back into their base steed.

**"Engineers" in the villager counter.** The game has no engineer class. `Worker` is the builder, and the same unit crews ballistas and catapults. The counter can show "builders" and, if we find the field, how many are on siege engines. Peasants (jobless villagers) have no list of their own, so they are counted from all characters.

**Name.** I propose **Crownkit** for the whole thing: the core, the SDK and the first-party mods. The crate prefix stays `kmp-`, to avoid a rename across a working repo; read it as "Kingdom mod platform". The repo name `kingdom-multiplayer` stays (decided 2026-12-12, section 5).

---

## 1. Ecosystem shape

```
version.dll  = Crownkit core (crates/kmp-loader)
  il2cpp access, hook multiplexer, main-thread scheduler, event bus,
  command table (ctl) + its views (line-JSON, REST, MCP), config, log,
  save sidecars, net channels, content registry, overlay primitives,
  players service (player count N: 1 solo, the session count in co-op;
    the per-category wave factor Nf_c(N) from [difficulty]),
  mod resolver (manifest, statuses, contract groups, mods hash)

first-party mods (compiled into the core for now, each a kmp-mod-* crate
written against the mod interface):
  multiplayer   transport, session, N-player (provides = net)
  coop-rules    any-crown loss, all aboard, dog to host; applies the core Nf_c to vanilla
                waves when the director is off (needs multiplayer)
  debug         cheats, snapshots, state jumps (dev, never in a release bundle)
  counter       villager counter (overlay)
  content       reads content packs, owns ability kinds
  director      threat director (DIFFICULTY.md): night plans, new Greed kinds, tiers;
                runs solo too; reads N and Nf_c from the core players service
  coinfall      the draft-a-card mode (AUGMENTS.md); needs director
  manager       in-game mod list (later)

content packs (data only, drop-in folders):
  mods/<id>/mod.toml + content/*.toml + sprites/*.png
```

- **Mods are separate units.** Each has an id, a manifest, a contract group, a status, its own commands, events, config, log prefix, overlay items and net channels, all owned through a per-mod context so a failing mod can be stripped (ww Context, Rimkit owner ids).
- **Multiplayer is one mod** with `provides = ["net"]`. Only one mod may provide net.
- **Content packs are data.** The `content` mod interprets them. A broken pack fails validation and is skipped; it cannot crash the game.

---

## 2. Decisions, with recommendations

### 2.1 Mod runtime: compiled-in Rust mods + data packs. No DLL split yet.
- **Tier 1, content packs** (TOML + PNG), read by the first-party `content` mod. This covers steeds, critters, Greed variants and DLC-scale bundles.
- **Tier 2, Rust code mods**, compiled into `version.dll` as `kmp-mod-*` crates and registered in a static list, as ww did. Every one is written against the same mod interface (manifest, `on_load`, `on_unload`, context), so it can later become a separate DLL without a rewrite.
- **Deferred: `kmp-abi` (C vtable), mod DLLs and hot reload of code.** None of the mods in section 4 (mods 1-7, the director and Coinfall) needs them. Build them when a mod has to ship outside the core, which in practice means the public ecosystem and third-party code mods. The fast path for code changes stays "rebuild and restart the instance through the rig".
- **Deferred further: a sandbox (WASM or script).** It only matters for untrusted third-party code. It conflicts with the in-house rule (wasmtime, mlua) or means writing an interpreter. Data packs + reviewed Rust cover everything asked for.
- Crash promise, per tier: packs never crash the game. A code mod that panics or raises a managed exception is disabled and logged, and the game runs on (QUARANTINED after N strikes). An access violation in native code can still kill the game. Say that honestly in the docs.

### 2.2 API style: one context per mod, commands as the only write path
- **Context bound to the mod** (ww/pitt): `log`, `config`, `events`, `commands`, `net`, `overlay`, `content`, `sidecar`, `world` queries, `players`. Everything registered through it is owned by the mod.
- **`players` is a core service, usable solo.** `players.count()` is the player count N: 1 in single player, and in a session the caught-up player count, which the multiplayer mod feeds in when it is loaded (it `provides = ["net"]` and registers itself as the count source). `players.list()` gives each slot's monarch. A `players.count_changed` event fires on join or leave. The service also owns the **player-count wave factor**: `players.wave_factor(category)` = `Nf_c(N)` = `min(1 + rate_c·(N−2), max_multiplier)` from the `[difficulty]` config (RULES §4; regular 0.25, boss 0.15, stealer 0, cap 2.0), 1.0 at N = 1 or when `[difficulty].enabled = false`. Today's `rules.rs` maths moves here unchanged. `coop-rules` applies it to vanilla waves when the director is off; the director applies it inside its capped count product when it is on (DIFFICULTY §7), and adds its own curve `e_N` on top. So any mod that scales with headcount works the same solo (N = 1) and needs no dependency on `multiplayer` or `coop-rules`.
- **Hook multiplexer in the core.** `detour::relocate` refuses a target that is already patched, so mods never call `detour::install` themselves. The core owns one detour per target and runs a priority chain (`pre` / `post` / at most one `replace`, a second `replace` refused at load). The multiplexer keeps per-call state in Drop guards so a managed exception unwinding through it is safe; that still needs a live `throwtest`-style proof.
- **Commands are the only way to change the world.** The existing `ctl` table gains namespacing (`<mod>.<cmd>`, core commands unprefixed), an argument schema, flags `cheat`, `host_only`, `test_only`, and pitt's result shape `{ok, value, error, code}`. In co-op a `host_only` command from a client goes to the host and returns the host's answer.
- **Events** on a bus with `seq`, `t_ms` and `source` (local / net). Hook-driven where the dump gives a clean hook point; polled edges otherwise, and each event's doc says which.
- **Contract groups per mod** in `contract.txt`: a missing entry disables only the mod (or feature) that needs it, not the whole core.
- **Fewer fields, all enforced.** No placeholder manifest fields (ww's `writes`/`Allow` lesson).
- **Manifest vocabulary (one set, used everywhere):** `multiplayer = "client_required" | "host_only" | "local_only"`. There is no `client_only`. The debug mod is `local_only` + `dev = true`; its world-changing commands are individually `host_only`.

### 2.3 Debug server: MCP outside the game first, REST/MCP in-game second, one command table
- **One command table, many views.** Line-JSON stays for the rig and scripts.
- **First: `kmp-rig mcp`**, a stdio MCP server inside the rig binary (Rimkit RwMcp shape). Its tools take `instance` and fan out to each instance's ctl port. It adds rig-only tools: `launch`, `kill`, `shot` (PrintWindow, no focus change), `logs`, `problems` (deduplicated, with sequence numbers). It works with today's commands (`move`, `pay`, `drop`, `wavespawn`, `newgame`, `host`, `join`, `status`) and touches no game code.
- **Second: the same 127.0.0.1 listener also speaks HTTP.** `GET /v1/commands`, `POST /v1/cmd/<name>`, and `POST /mcp` (streamable-HTTP MCP, single JSON responses, no SSE) for single-instance play outside the rig. The protocol is picked from a connection's first bytes. The MCP tool list is generated from the command schemas.
- **Safety.** Off unless `ctl_port` / `KMP_CTL_PORT` or the debug mod is on. A random token per launch is required on HTTP and MCP. Requests that carry an `Origin` header are refused, and `Host` must be `127.0.0.1:<port>` or `localhost:<port>` (blocks browser CSRF and DNS rebinding). Every call is logged with its source (`rig`, `rest`, `mcp:<client>`). Raw `invoke` / `call` stay off the MCP tool list unless a flag allows them.
- **Co-op.** Cheats are `host_only`. In a public session (M7 Steam lobby) the host must turn on "allow debug" for the session, and joiners see it in the lobby data. Loopback rig sessions count as test profiles.

### 2.4 Content pipeline: runtime clone + reskin, not AssetBundles
- The managed `UnityEngine.AssetBundle` class is stripped; `LoadFromFile` / `LoadAsset` are gone (both dumps). Rebuilding it means a managed wrapper around native icalls plus the matching 6000.3.8f1 editor. Not on the path.
- **Pipeline:** `Object.Instantiate(basePrefab)` once into a hidden template (`SetActive(false)`, `DontDestroyOnLoad`, `hideFlags`). PNG → `Texture2D` + `ImageConversion.LoadImage`, `filterMode = Point`, `Sprite.Create` with the **pivot and pixels-per-unit copied from the vanilla sprite** it replaces. A **per-frame sprite remap** runs after the Animator and before render (a `LateUpdate` hook such as `MainCamera.LateUpdate`). Stats are written to serialized fields on the template. Keep the renderer's shared material so the recolour, ambient, red-moon and outline effects still apply.
- **Art rules** (CLAUDE.md): game pixel scale, point filtering, game palette, frame-by-frame on the vanilla clip timing. `docs/design/ART.md` (pixel scale, recolour key convention) is unwritten; whoever takes the first reskin live writes it. Sprites drawn by us only; the game's art is reused at runtime and never committed.
- **Tooling:** a pack validator (`tools/validate_packs.py`: schema, PNG sizes versus base frames, palette check) and a frame-sheet template generator that writes an empty grid per base steed, sized from the live frame list.

### 2.5 Sync-safety rule for content in co-op
1. **Same components, data-only edits.** A content clone keeps its base prefab's component set and order. Never add or remove `IRPCable` components; CRPC function ids are list indices from `CRPCHeader.RegisterComponents`.
2. **One mods hash, in HELLO.** `mods_hash = sha256(sorted (mod id, version, content hash, id assignments))` over every `client_required` mod. It goes in kmp-net HELLO next to `proto`, `game_build_hash` and `mod_version`, and in the Steam lobby data (`kmp_mods`). A mismatch is refused before any game byte flows, with a new reject reason `Mods` that lists the differences by name. `local_only` mods are not in it. (Built 2026-12-12 as `ModsMismatch` over (id, version) of every mod that is on except debug; content hash and id assignments are not in it yet, and there is no `local_only` class yet.)
3. **One id allocation rule for all four id spaces.** Every peer builds ids from the sorted (mod id, content key) list, in order, so the hash guarantees they match:
   - `SteedType` values: a mod range above `Total` (for example 100+);
   - fixed net ids for steeds: **one per player slot per steed type**, from a mod block **below 700** (candidate 100-699, must be probed free). 800-899 is N-player's P3+ block, and 700-799 is reserved as its extension (N-PLAYER.md §2.2), so content never takes 700-899;
   - pool `syncID`s: a block that no biome's `BiomeObjectPools` uses (read live per biome first);
   - pool name keys / prefab paths: `kmp:<mod>/<key>`.
4. **Custom steeds plug into the N-player steed id scheme.** `nplayer.rs` already hooks `NetworkPostbox.SteedTypeToCode` and remaps P2's default horse for slot >= 2 (`sigma`). Special steeds for P3+ are still open there (N-PLAYER.md §3.5). The content mod's `SteedTypeToCode` handler and that per-slot remap must be one mechanism in the multiplexer chain, not two hooks fighting.
5. **Host authority.** Damage, kills, spawns and firing run on the host. Clients see results through the game's own replication (pool spawns, soft-sim velocity) or a mod net channel.
6. **Mod net channels:** two fixed app kinds, `MOD_RELIABLE` (35) on BULK and `MOD_STATE` (36) on STATE. Built (R7) with a `mod id str` header instead of the planned `mod_channel u16` index (chosen while mismatched lists were still allowed; since 2026-12-12 they are refused, so an index would now agree, but the string header stays). Mod traffic never rides GAME.
7. **Settings tagged `sim` or `client`.** Sim settings come from the host for the session. Mod toggles are locked during a session.
8. **A sync lint from the first host-only hook** (pitt `fx_sink_lint`): each host-only or gated hook is listed with what client feedback it hides, and stale allowlist entries fail.

### 2.6 Save safety
- **Saves only ever hold vanilla values.** Modded objects save as their base prefab path and base `SteedType`; campaign arrays (`steedStatuses[46]`) are never extended, because `VerifyStatusArrayLengths` truncates them.
- **Identity via a name marker, not an unstable key.** A `Steed.RetrieveData` postfix (and the same for pooled content) rewrites the saved type to the base and adds a marker to `ObjectData.name`. On load, a prefix on `IslandSaveData.TryCreateOrFind` sees the marker and redirects to the mod template or pool, and `Steed.ApplyData` restores the mod type. This replaces ECO-API's sidecar keyed by `uniqueID`, which is process-local. Join sync uses the same JSON, so clients convert the same way before the first CRPC.
- **Sidecar for mod state that is not per object** (custom steed unlocks/status, cheat stamp, the director's and Coinfall's campaign state): candidate folder `<save dir>/kmp/<mod>/...`; whether it moves out of Steam-cloud-synced `Release/` to `%LOCALAPPDATA%/kingdom-multiplayer/` is open (AUGMENTS §7 Q6). It is written after the game's own save succeeds, atomic, never inside vanilla files. Prefixes on `CampaignSaveData.GetSteedStatus` / `SetSteedStatus` / `GetSteedUnlocked` / `SetSteedUsed` / `IsValidSteedType` serve mod types from it. In co-op the host owns sidecars and sends them over `MOD_RELIABLE` before `LoadWorldFromHostStream`.
- **All mod file writes go through one safe-write path** that refuses anything outside the mod home and the `kmp/` sidecar folder (pitt `safe_fs`). The rig's isolation hashing covers it.
- **Mod removed:** steeds load as their base steed (the saved net id from the mod block is unused by vanilla; probe that it behaves), critters as their base critter, enemies mostly despawn on load (`Enemy.despawnOnLoad`).

### 2.7 Packaging
- `<game>/version.dll` only. Mods and packs in `%LOCALAPPDATA%/kingdom-multiplayer/mods/<id>/`, enable list in `mods.toml` there. Game updates and "Verify integrity" never touch them.
- Manifest `mod.toml` with `[section]` tables (the own parser has no inline tables): `id`, `name`, `version`, `api`, `kind` (code/data), `[dependencies]`, `multiplayer`, `provides`, `dev`, `affects_gameplay`, `contract`, `hooks_replace`.
- Resolver copied from ww: never fails as a whole; each mod gets a status (LOADED, DISABLED, FAILED, QUARANTINED, UNAVAILABLE for a contract miss), failures pass to dependents, `_fixtures/` holds one folder per failure mode, `mods --json` lists without running.
- Per-mod versions and tags (`<mod>/vX.Y.Z`), one bundle zip; the debug mod is never in the bundle.

---

## 3. Restructuring the current repo

**Rule: each move is pulled by a named mod, never done ahead of one** (ww spent many PRs on the frame before a second mod existed, and then bypassed it). **Order: after the release candidate lands** (M5/M6 re-proof on 27314101). Moving `coop` / `nplayer` / `rules` in the middle of that proof would mix a refactor with live debugging.

### Target layout
```
crates/
  kmp-loader/        core (cdylib = version.dll): il2cpp, detour + multiplexer, ctl, events,
                     resolver, content registry, overlay, sidecar, net-channel glue
  kmp-json/          json.rs moved out; shared by core, rig, MCP
  kmp-net/           unchanged (+ Mods reject reason, MOD kinds 35/36)
  kmp-rig/           unchanged (+ `mcp` subcommand)
  kmp-fakeclient/    unchanged
mods/
  multiplayer/       kmp-mod-multiplayer: coop.rs, nplayer.rs, transport seam
  coop-rules/        kmp-mod-coop-rules: rules.rs
  debug/             kmp-mod-debug
  counter/           kmp-mod-counter
  content/           kmp-mod-content: pack interpreter + ability kinds
  director/          kmp-mod-director: threat director (DIFFICULTY.md)
  coinfall/          kmp-mod-coinfall: draft mode + cards/*.toml (AUGMENTS.md)
packs/
  steeds-extra/      mod.toml, content/*.toml, sprites/*.png (our own art)
tools/
  validate_packs.py, check_contract.py (per group), gen_steed_sheet.py
```
`kmp-abi` / `kmp-sdk` are not created until mod DLLs are wanted (2.1).

### Steps, each forced by a mod
| Step | Forced by | What moves | Safety net |
|---|---|---|---|
| R1 `kmp-json` crate | `kmp-rig mcp` (mod 1) | `json.rs` out of kmp-loader | existing unit tests, byte-identical outputs |
| R2 ctl namespacing + schemas + HTTP front | debug mod (1) | `ctl.rs` grows; existing command names keep working as aliases | `tcp_round_trip_on_loopback` style tests; rig recipes unchanged |
| R3 hook multiplexer (**built**, STATUS "Core R3/R4/R4a") | first second hook on one target (counter overlay tick or content remap) | `detour/` gains chains; coop/nplayer hooks re-registered through it | relocate-style unit tests with fake targets; then one rig re-run of the M5 recipe |
| R4 mod interface + resolver + static mod list (**built**: `mods.rs`, `mods` ctl, `[mods]`) | counter (mod 2), the first non-multiplayer mod | `lib.rs` init becomes "resolve, then `on_load` in order" | `_fixtures/`, `mods --json` |
| R4a players service (**built**: `players.rs`, `players` ctl; the skip when the director applies waits for the director) | the director (DIFFICULTY D5), the first mod that scales with N outside a session | core `players` in the mod context: `count()` (1 solo), `list()`, `count_changed`, `wave_factor(category)`; the `[difficulty]` factor maths moves out of `rules.rs` into it unchanged; the multiplayer code registers as the count source; `rules.rs` calls `wave_factor` and skips its multiply when the director applies the product | unit tests: N = 1 with no source, N follows a fake source, `wave_factor` matches today's `rules.rs` tests; the M5 rig recipe's wave counts unchanged |
| R4b save sidecar service | the first mod with campaign state: content 3c (steed unlocks), the director (DIFFICULTY D7) or Coinfall (AUGMENTS C8) | core `sidecar` (`sidecar.rs`): files in `%LOCALAPPDATA%/kingdom-multiplayer/sidecar/<mod>/` (DECISIONS item 6), atomic write once after every game save that succeeded (`SaveAsync`'s end and the `Save` coroutine of a lost crown and Save and Quit, 12-12), host-owned in co-op. **Per-campaign key (built 12-12):** `k<id>`, a random id per campaign kept in a registry per save slot (`sidecar/campaigns/p<save-folder tag>-s<slot>.json`), minted at `GlobalSaveData.CreateNewCampaign` or at first sight, checked against the campaign's start day and biome; nothing goes into the game's save. **Delete with the campaign (built):** `TryDeleteCampaignAsync` (save-slots menu) or a `CreateNewCampaign` into the slot deletes every mod's files of that campaign; a delete shifts later campaigns down one slot (`List.RemoveAt`) and their records move with them. **Always-on core (12-12):** the registry hooks are placed at `post_init` for every launch (pass-through), and a core tick adopts the campaign in play at first sight, director or not; delete everything (`_TryDelete`), the boot-time `_TryDeleteCampaign` and challenge deletes are covered (iterator `MoveNext`, first step); the content mod's ridden steeds live under `k<id>` too | save, quit, reload in a test profile; vanilla save hashes unchanged |
| R5 multiplayer as a mod | after the release candidate; needed before mods hash work | `git mv` coop.rs/nplayer.rs → `mods/multiplayer`, rules.rs → `mods/coop-rules`; imports rewritten, no logic edits in the same commit | the full multi-instance rig recipe from docs/TESTING.md must pass identically before and after |
| R6 contract groups | R5 | `contract.txt` split into `core`, `multiplayer`, `coop-rules`, ... groups | `check_contract.py` per group: 212/212 still |
| R7 mods hash + MOD kinds + Mods reject (**built 2026-12-12**: kmp-net PROTO 3 carries each peer's mods list + sha256 in HELLO/WELCOME; **a different list is refused** as `ModsMismatch` (reason 10) with the differences by name (Stephen 2026-12-12), shown to the refused player in the game's dialog; lobby tag `kmp_mods` written (no gate); `MOD_RELIABLE` 35 / `MOD_STATE` 36 carry the mod id as a string, not a channel index, because lists may differ; loader API in modnet.rs) | content in co-op (mod 3 co-op proof), M7 handshake | kmp-net HELLO, PROTOCOL.md §3/§4 | kmp-net unit tests, fakeclient walk |

Not touched by any step: the transport, the N-player routing logic, the rig's isolation guarantees.

---

## 4. First-party mods in order

Legend: **[now]** can start before the release candidate lands; **[after RC]** waits for the M5/M6 re-proof; **[M7]** waits for the M7 handshake. "Parallel" lists what can run alongside other work.

### Mod 1: debug-controls + MCP
It speeds up testing for everything after it.
- **1a [now] `kmp-rig mcp`** (stdio). MCP `initialize` / `tools/list` / `tools/call` over `kmp-json`. Tools wrap the existing ctl commands per instance, plus rig `launch`, `kill`, `shot`, `logs`, `problems`. Proves: an AI drives multi-instance runs without hand-written recipes. Needs R1.
- **1b [now] ctl namespacing, schemas, flags, the HTTP/REST/MCP front** on the same listener, with the token, Host check and Origin refusal. Proves: one command table serves line-JSON, REST and MCP. Needs R2. Unit-tested over loopback.
- **1c [after RC] new commands** (**built** as the `debug` mod in `crates/kmp-loader/src/debug.rs`, STATUS "Debug mod 1c"; `switch_land` not built) as `kmp-mod-debug`: `teleport`, `give`, `set_time` (find the `Director` / `KingdomDateTime` / `Season` setters), `spawn` (template: `DebugTools.SpawnPrefab` / `SendDebugSpawn`, which already spawns a named prefab on both sides under one net id), `grant_steed`, `switch_land`, `world` query, `events_since`.
- **1d [after RC] snapshots** ("jump to game states"): `snapshot save/load <name>` copies a test profile's `Release/` files + sidecars; the faster in-process path is `IslandSaveData.TrySaveToStream` → bytes → `LoadWorldFromHostStream` (the join catch-up code path). Test profiles only, never real saves.
- Parallel: 1a and 1b with each other and with all dump research.

### Mod 2: villager counter
**Status (2026-12-12): 2a + 2b built** (`counter.rs`, `overlay.rs`, `counter.state`, `debug.overlay`, `[counter]` in kmp.toml), proven live solo and as host in a 3-instance run; see STATUS.md. Differences from the plan below: the overlay is sprites on the `InterfaceCamera` next to the purse (no TMP/`LocalizedText` clone: the game font's glyph API is stripped, so digits are our own 3x5 pixel digits in the game's text colours); `overlay.panel` is not built (the counter needs no panel). **2c built (2026-12-12):** the host sends its counts on `MOD_STATE` (R7 mod channel) once a second and at once on a join; clients draw the same counter from them (`counter.state` role client, source host). Knight, squire, pikeman and javelin thrower icons are the first frame of their stand clip, and every icon is capped at 25 px from the feet (ART.md).
The smallest UI mod; it proves events, the overlay and a mod that is not multiplayer.
- **2a [now] world query.** Host / single player: `Count` of each `Kingdom` collection (`Archers`, `Workers`, `Farmers`, `Knights`, `Pikemen`, `JavelinThrowers`, `Berserkers`, `Beggars`, `_stableKeepers`, ...), once per second or on events. Peasants = `_characters` entries with a `Peasant` component. Probe whether `Stats` friendly counters are live counts or lifetime totals.
- **2b [after RC, needs R3/R4] overlay primitive.** Defined here, reused by the off-screen player markers idea (ideas/OFFSCREEN-PLAYERS.md) and the mod manager: **clone one of the game's own HUD text objects** (`LocalizedText` / TMP) and set its text (`TMP_Text.set_text`), plus icons as `Sprite` objects from PNG or reused vanilla unit sprites. This gives the game's pixel font, scale and colour (driven by the game's `Blender` lighting states, `BlenderControlledUIColor`) by construction. Clone a text object that already renders the game's pixel font; if a TMP font asset turns out to be a smoothed SDF font, it is not used. Text sits at integer sizes on the pixel grid, and the 1:1 shot must show no smoothing. Icons load with `filterMode = Point`, no mipmaps, and the vanilla pixels-per-unit. `overlay.panel` is built only from the game's own UI sprite parts (recoloured or 9-sliced on whole pixels), never a plain or rounded rectangle. No IMGUI (no `OnGUI` in the game, system look), no swap-chain overlay, and no fades, blur or drop shadows. API: `overlay.text`, `overlay.icon`, `overlay.panel`, `overlay.remove`, owned per mod. Proves the overlay and art rules on screen (rig `shot`, 1:1 check).
- **2c [M7] client counts.** Client `Kingdom` sets are not trusted (the host pushes only archer, javelin, knight and boat counts). The host broadcasts one small counts message on `MOD_STATE`; clients display it. Until then the counter is host / single player only.
- Manifest: `local_only` in single player; the co-op broadcast is part of the same mod and needs the multiplayer mod as an optional dependency.
- Parallel: 2a now, alongside mod 1.

### Mod 3: a reskinned steed (first content-pack proof)
A vanilla steed with our own sprites and tuned numbers, no new behaviour.
- **3a [now] dump research:** which steed prefabs carry which sprites (frame list, `pixelsPerUnit`, pivots, `additionalSpriteRenderers`, rider visuals per `MonarchType`); `SteedTypeToCode` / `GetSteedStatus` / `GetSteedByType` callers; every use of `SteedType.Total`; the recolour key convention of `_RecolorA/B/C` (needs a live read). **Done (static part):** `research/STEED-PREFABS.md`; the recolour key and the spit-carrying prefab stay live probes.
- **3b [now] pack schema + validator + sheet generator** (TOML + PNG, base steed, stats, frame map). **Done:** `docs/design/PACKS.md`, `tools/validate_packs.py`, `tools/gen_steed_sheet.py`, example `packs/steeds-extra/` (schema-level gate until Mint S6/S8).
- **3c [after RC, needs R3/R4] `kmp-mod-content`, single player:** template clone, PNG load, per-frame remap in a `LateUpdate` hook, stats, a mod `SteedType`, registration in `BiomeSpecificAssets.objectSteedTypePairs` (through its `biomeSteeds` list, which `InitializeSteedTypePairs` rebuilds the dictionary from, STEED-PREFABS §3), placement through `SteedSpawn` or `grant_steed`. Save marker + `TryCreateOrFind` redirect; sidecar for unlock/status. Write `docs/design/ART.md` from the first live measurement. Proves: clone, sprites, art rules, ids, save round trip, mod-removed save loads as the base steed.
- **3d [M7, needs R5-R7] co-op proof:** mods hash in HELLO, sidecar sent before world load, the per-slot steed net ids (one per slot, from the 100-699 block, probed free) merged with nplayer's `SteedTypeToCode` remap, every player able to ride it including P3+. Proves content is sync-safe with N players.
- Parallel: 3a and 3b now; 3c alongside mod 2b once R3/R4 exist.

### Mod 4: the chain-gun steed (new behaviour: projectiles)
**Status (2026-12-12): built, alone and in co-op** (`crates/kmp-loader/src/gun.rs`, STATUS "Chain-gun steed fires" and "The chain gun fires in co-op", PACKS.md section 11). Differences from the plan below: the base is the warhorse, so the trigger is `BuffUnitsSteedAbility.OnRiderActionStateChanged` (the gun replaces the unit buff on that steed only); rounds go through `ArrowAttack.FireArrowInternal` on a runtime clone of the game's attack asset, which takes the spawn position directly; the bullet pool is unsynced (made by the game's `PoolManager.CreatePoolFor`), in co-op too: the rider's game sends its gun's phases, every copy makes the rounds itself, and only the host's hurt. Still planned: artillery, missile rack.
The pack picks a **first-party ability kind**, `mounted_gun`, written in Rust inside `kmp-mod-content`. The pack itself holds only art and numbers (fire rate, damage, range, spin-up, overheat).
- Base: a steed with `SpitSteedAbility` (manual attack, public `ChangeSpitPrefab`), kept on the clone so its RPC set is unchanged. Which prefab carries it is a live probe (`GetComponentsInChildren`).
- Firing: on the **host**, the ability trigger (`ManualAttack` / `OnRiderActionStateChanged`) starts a burst loop: `Scanner` finds Greed, `ArrowAttack.FireArrow` fires a reskinned bullet `Arrow` from its own synced pool (`kmp:` key, mod `syncID`). Damage stays on `Damageable`. Clients see bullets as pool spawns + soft-sim velocity, like archer arrows. Bullets spawn at the pack's **named emit points** (SPRITE-STUDIO §2.6): the fire sequence's keys alternate `muzzle_l` and `muzzle_r`, each a whole-pixel point on the weapon layer per key, mirrored on X-flip; the artillery shell leaves from `shell`, the missile from the current rack variant's `exhaust`. How `ArrowAttack.FireArrow` takes its spawn origin is a live probe; fallback: move the ability's fire-origin Transform to the point before each shot.
- Weapon layer: the gun is our own child renderer (SPRITE-STUDIO S12) under the steed's `Rider Offset Anchor` (or `Passenger`), playing the pack's weapon sequences on its own clock and placed per body sprite by the pack's `body_map`. It renders with the steed body's material, sorting layer and an order between the rider's item layers, with recolour off until the 3a key rule is decoded (SPRITE-STUDIO §8.1), so it takes the same biome light as the horse.
- Weapon-state sync: the `mounted_gun` state (the per-weapon sequence ids in SPRITE-STUDIO §2.5: `rest`, `spin_up`, `fire`, `spin_down`, `overheat` for the chain gun; `brace`, `reload` for artillery; `rack_raise`, `launch`, `rack_lower`, `reload` for the missile) is host-owned. The host sends each change for the steed's slot on `MOD_RELIABLE` as (state id, start tick); every client plays the weapon layer from that locally, so all peers show the same state. A tick shared by host and clients is unverified here; fallback: each client starts the state on receipt. Bullets stay host-spawned pool objects; the muzzle flash is cosmetic and plays on each peer from the state's fire keys.
- Client rider fire: the path from a client rider's action state to the host ability is unresolved in the game (WORLD-STATE §10), so a client sends "fire" for its slot on `MOD_RELIABLE` and the host runs the loop.
- Balance: ideas/STEEDS.md ties steeds to the difficulty power budget in `docs/design/DIFFICULTY.md` (`P_steed`, from the pack's `power_weight`). Spin-up and overheat are the planned brakes.
- Order: **[after RC]** single player after 3c; **[M7]** co-op after 3d. Proves: a new ability kind, a mod pool, host-authoritative projectiles.
- Parallel: the bullet, muzzle-flash and gun-mount art can be drawn while 3c is built.

### Mod 5: a new critter
- Pack: clone a `Critter` prefab, reskin, tune (`walkSpeed`, `recolor`, `_yieldCurrencyType`). Register: its own synced pool (mod `syncID`, `kmp:` key, `Persistent.path` set to the key before `Pool.Init`), plus a prefab and weight appended to `BiomeSpecificAssets.*CritterTypes`. Re-applied after every `PoolManager.InitPools` (biome change).
- Needs: the live `syncID` survey per biome; 3c's pipeline; save marker for pooled content. Co-op needs R7.
- Proves: pooled content, biome/season spawn tables, the pooled save path. **[after RC]**, parallel with mod 4 once 3c exists.

### Mod 6: a new Greed enemy kind
- `EnemyType`, `Wave` curves and `EnemyManager.GetPrefab` are closed sets. Recommended: a **host-side mod spawner** that runs after `EnemyManager.SpawnWave` and spawns modded enemies from a modded synced pool, leaving vanilla wave maths untouched. A variant (new art + stats on a base kind) is a pack; new attack behaviour is a new ability-like kind in `kmp-mod-content`.
- Ties in: AUGMENTS-REQUIREMENTS.md wants new enemy types as tools for difficulty pressure, combined with `rules.rs` player-count scaling. The spawner has no budget of its own: the threat director in `docs/design/DIFFICULTY.md` buys these kinds (Route B, §5.1) from its night plan, which already counts the `rules.rs` factor once. Own-look kinds ride the base kind's frame counts and the game's palette (CLAUDE.md).
- Needs: mod 5's pooled pipeline; the `director` mod (DIFFICULTY.md) to buy the kinds. The director runs in solo play too, so it does not depend on `coop-rules` or `multiplayer`: it reads N and `Nf_c` from the core `players` service (R4a), adds its own headcount curve `e_N`, and only shares the `AddEnemies` / `GetEnemies` targets with `coop-rules` through the hook multiplexer (R3). **[after RC]** single player; **[M7]** co-op. Proves: host-side spawning, combat, scaling hooks.

### Director and Coinfall (gameplay mods, designed elsewhere)
- **`director`** (DIFFICULTY.md, build steps D1-D15): host-side threat director. Pure planning (D2) and the offline sim (`tools/sim/director_sim.py`, DIFFICULTY-SIM.md) are **[now]**. Hook glue needs R3 (it shares `AddEnemies` / `GetEnemies` with `coop-rules`) and **[after RC]**; its own-look kinds come through mod 6; its forecast uses the 2b overlay; co-op replication is **[M7]**. Needs R4a for N and R4b for its sidecar. Dependencies: none required (`multiplayer` and `coop-rules` are not needed; in a session it shares hook targets with `coop-rules` through R3).
- **`coinfall`** (AUGMENTS.md, build steps C0-C12): the draft mode. Card schema, validator and draft engine are **[now]**; it hands each writ's weight to `director` (a required dependency), uses the 2b overlay, R4b for its sidecar, and **[M7]** for co-op picks.

### Mod 7: DLC-scale pack format
- One pack holding many entries (steeds, critters, enemies, later buildings), with dependencies on other packs, a content hash over all files, per-entry ability kinds, localisation strings, and a catalog page generated from the pack (sentou-koubou).
- Optional: the host offers its `client_required` **data packs** to a joiner over BULK for that session (data only, never code).
- Needs: mods 3-6 to settle the schema. Proves: the schema scales and installs as one unit.

### Dependency summary
```
now:   1a, 1b, 2a, 3a, 3b, dump research,
       director D1-D4 (pure planning + sim), coinfall C0-C2   (all parallel)
after RC: R3, R4, R4a, R4b, R5, R6 → 1c, 1d, 2b, 3c → 4, 5 (4 and 5 parallel) → 6
       director D5-D8 after R3 + R4a (+R4b for D7); coinfall C3-C8 after director D5 and 2b; 6 buys kinds for the director
M7:    R7 → 2c, 3d → co-op proofs of 4, 5, 6, director D11, coinfall C9 → 7
```
Why debug comes before the counter (ECO-API put the counter first): the MCP half needs no new game hooks and makes every later live proof (counter overlay, reskin, chain gun) cheaper to run and check.

---

## 5. Questions for Stephen (all answered 2026-12-12, see DECISIONS-2026-12-12.md)

1. **Name.** "Crownkit" for the ecosystem, with the `kmp-` crate prefix kept? Rename the repo, or keep `kingdom-multiplayer`? **Answered 2026-12-12: Crownkit; the repo keeps its name.** Crates keep `kmp-`; user-facing text (dialogs, docs, status) says Crownkit; the lobby tag value, the `%LOCALAPPDATA%` folder and the zip name keep `kingdom-multiplayer`.
2. **Disabled client_required mods at join.** If a player has the steed pack installed but turned off and the host has it on, refuse the join (ww's rule, which hurt co-op), or let the host's set win for the session? **Answered 2026-12-12: refuse.** A mod turned off counts as missing; built in R7. Which mods count is a per-mod property (`Mod::in_handshake`): `debug` never, `content` only once a pack loaded. The presentation-only `counter` and `offscreen` count for now; whether they should is asked separately (excluding them is one line each).
3. **Host pushes data packs to joiners.** Allow a joiner to download the host's content packs for that session (data only, never code), or require everyone to install the same packs by hand? **Answered 2026-12-12: the host sends its data packs to joiners.** Not built yet (content is single player only today).
4. **Debug in public sessions.** Allow the host to turn on cheats in a public Steam lobby (flagged in the lobby list), or restrict debug to private and test sessions entirely? **Answered 2026-12-12: allowed when it helps test a real session** (the debug mod is on whenever a ctl port is set; ctl stays 127.0.0.1 + token).
5. **Who draws the art.** You, generated art cleaned up to the game's pixel scale, or a mix? This decides whether `tools/` gets a generator pipeline with a style bible (sentou-koubou) or just the sheet template. **Answered 2026-12-12: generated by us at the game's pixel scale, and Stephen checks it.** So `tools/` gets the generator pipeline (Mint, SPRITE-STUDIO.md).
6. **Exact-match versions.** Must peers match the core's patch version exactly (pitt's lockstep), or only `proto` + the mods hash, letting core patch levels and `local_only` mods differ? **Answered 2026-12-12: the exact same version.** Built: the handshake and the `kmp_ver` lobby tag carry the full loader version `<crate version>-<build id>` (first 8 hex of the dll's own sha256) and the host refuses any other: "Can't join: host runs Crownkit X, you run Y." (PROTOCOL.md, HELLO step 4).
