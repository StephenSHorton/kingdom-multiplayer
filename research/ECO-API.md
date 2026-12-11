# ECO-API: mod runtime, core API, debug server and packaging for a Kingdom mod ecosystem

Status: research and design options (2026-12-11). No code was changed while writing this.
Scope: turning kingdom-multiplayer from one mod into a host for many mods (multiplayer, content, villager counter, debug controls), the way ww-multiplayer became `wwapi` + mods.
Companion: research/ECO-OWN-SYSTEMS.md (what ww, pitt, Rimkit and sentou-koubou teach). This doc is the runtime and API design. Where the two differ, it says so in place.

Markers:
- **(verified)**: read in this repo's source, docs, or the dump.
- **(inferred)**: a reasonable reading that has not been built or tested yet.
- Game identifiers come from `dump-27257709/ilspy-cs` (the older build's dump, because `dump/` was being regenerated for 27314101). Recheck each one against `dump/` before using it. The contract check (`data/contract.txt`) does this at runtime anyway.

---

## 0. Summary of recommendations

| Question | Recommendation |
|---|---|
| Mod format | **(e) Mixed.** Tier 1 is **data packs** (TOML + PNG sheets), read by a first-party `content` mod. This is the only tier that can promise that a broken mod never crashes the game. Tier 2 is **Rust cdylib code mods** built against a small, versioned, C-ABI vtable that the core exports, with a safe `kmp-sdk` crate on the mod side. WASM and Lua are deferred: the policy is in-house only, and a sandbox is only needed once untrusted third-party code mods exist. |
| Core | `kmp-loader` becomes the **core**: il2cpp access, a hook multiplexer, the main-thread scheduler, events, commands, config, logs, save sidecars, net channels, a content registry and overlay primitives. Multiplayer (`coop` / `nplayer` / `rules`) moves out to be the first mod, compiled in at first. |
| Debug server | Keep the **one command table** (`ctl`). The primary AI path is a **`kmp-rig mcp` stdio server** (a separate process wrapping the rig and ctl, the Rimkit RwMcp pattern from ECO-OWN-SYSTEMS §6.8). Optionally the same 127.0.0.1 listener also serves `POST /v1/cmd/<name>` REST and an in-game streamable-HTTP `/mcp` endpoint for single-instance play outside the rig, with a token, Host check and Origin rejection. Line-JSON stays for the rig. Off by default. Never active in a public session unless the host turns it on. |
| Packaging | `<game>/version.dll` (core) + `%LOCALAPPDATA%/kingdom-multiplayer/mods/<id>/mod.toml` folders. The manifest borrows ww's fields (`id`, `version`, `api`, deps, `multiplayer` = client_required / host_only / local_only, `provides`). The session handshake carries a hash of every client_required mod. A monorepo holds the first-party mods. |

---

## 1. Mod format and runtime options

### 1.1 What constrains the choice (verified unless marked)

- **Stephen's rules:** in-house, with no third-party runtime crates (`kmp-loader` has zero external deps; `Cargo.toml` says so). Rust is preferred. The ecosystem should be public eventually, so other people will write mods.
- **"A broken mod must never crash the game."** Any native code inside `KingdomTwoCrowns.exe` can crash it. A Rust panic is catchable with `catch_unwind`. An access violation, a stack overflow or heap corruption is not catchable in a way anyone could trust. So only a tier whose code we wrote (data packs), or a sandboxed tier (WASM, a script VM), can honestly promise "never crash". Native code mods can promise "a panic disables the mod". The core already does this for its own code: every hook body runs inside `catch_unwind`, and trampolines stay outside it (STATUS M5 review).
- **Workspace `panic = "unwind"`** (root `Cargo.toml`). Hooks are `extern "C-unwind"`. A mod built as a separate DLL has its own panic runtime. A panic **must** be caught on the mod's side of the boundary, because unwinding through a plain `extern "C"` aborts the process. So the SDK shim, not the core, wraps every exported mod entry point in `catch_unwind`.
- **Detours cannot stack.** `detour::relocate` refuses a target that already starts with a `jmp` (`HookError::AlreadyPatched`). So two mods cannot both hook `Player.Update` by calling `detour::install`. The core must own one detour per target and dispatch to a chain of mod callbacks (§2.2).
- **The il2cpp API is reachable only through raw pointers** (`il2cpp::Runtime`: `class`, `method`, `field`, `invoke`, `invoke_ex`, `get_field`, `new_object`, `new_string`, `icall`, GC write barrier `set_ref_field`). Every useful mod needs it. A sandboxed tier would only get what the core chooses to wrap.
- **Co-op sync:** the game replicates through `NetworkPostbox` ids and CRPCs, on top of kmp-net (option C hybrid). Content that the game's replication carries (a new steed type, enemy, critter) has to resolve to the **same ids on every peer** and must be refused at join if a peer lacks it (§1.4, §4.3).
- **The HELLO handshake already compares `mod_version` exactly** (docs/PROTOCOL.md §3). That is where a mods hash goes.

### 1.2 The options

| | (a) Rust cdylib + own C ABI | (b) WASM | (c) Lua / Luau / other script | (d) Data packs | (e) Mixed: (d) + (a) |
|---|---|---|---|---|---|
| What a mod is | `<id>.dll` exporting `kmp_mod_entry(core: *const CoreV1) -> *const ModV1` | `.wasm` module importing `kmp.*` host functions | `.lua` / `.luau` files | `mod.toml` + `content/*.toml` + `sprites/*.png` | both |
| Crash safety | Panics caught in the SDK shim, so the mod becomes FAILED. An AV in mod code kills the game. Raw il2cpp pointers make AVs likely when the game changes. | Real: a trap only kills the instance. The host must still validate every pointer and handle that crosses the boundary. | Real if the VM is ours and memory-safe. A script error becomes FAILED. | **Real.** The `content` mod is first-party code. Bad data gets a validation error, and the pack is skipped. | Data: real. Code: panic-safe only. |
| Power | Everything: new hooks, il2cpp, UI, net | Only what the core wraps | Only what the core wraps | Only what the content schema describes | Full |
| Hot reload | Possible (inferred, §1.5): unload at a frame boundary after removing the mod's hooks. Copy the DLL before loading so cargo can rebuild it. | Easy: drop the instance, instantiate the new one | Easy | **Easy**: re-read files, re-register content, rebuild sprites | Data: easy. Code: possible. |
| In-house policy | Fits: std-only, our own vtable. No `abi_stable` crate; we copy its idea (versioned prefix structs). | **Conflicts.** wasmtime/wasmer are large external deps. Writing our own WASM interpreter (decoder, validator, stack machine for the MVP opcode set, host import table) is real work, runs slowly, and has no JIT. | **Conflicts.** mlua/LuaJIT/Luau are external C/C++. An in-house interpreter for a small Lua subset is a whole language implementation. | Fits | Fits |
| Who can write mods | Rust developers | Anyone with a WASM toolchain (Rust, AssemblyScript, Zig) | Most modders | **Artists and designers**: pixel art + a TOML file | Both audiences |
| Sync safety | The mod declares it and the core enforces it at join. The code can still do anything. | Same, plus easier to keep deterministic | Same | **Strongest.** The core knows exactly what each pack adds, so it can hash it, allocate ids and check join. | |
| Distribution | A DLL per mod. Unsigned native code is an anti-virus and trust problem for a public ecosystem. | A single portable file | Text files | Text + PNG, reviewable by eye | |

### 1.3 Recommendation: (e) mixed, data packs first

1. **Tier 1, data packs (the bulk of the content Stephen listed).** New steeds (including the dual chain-gun steed as a data entry: base steed + sprite sheet + an `ability = "projectile"` entry with numbers), enemy variants, critter types, and later "DLC-scale" bundles. The `content` mod (first-party Rust) reads them, clones vanilla prefabs, swaps sprites, sets tuned fields (`Steed.walkSpeed`, `runSpeed`, `*StaminaRate`, `canEat`, ...; verified field names on `Steed`), and registers the result. The pack holds no code, so a bad pack cannot crash the game, and anyone who can draw pixel art can make one. Behaviour that the schema cannot express (a new attack type) becomes a new **ability kind** inside the `content` mod (first-party code, reviewed), and packs then select it by name. This grows the schema the same way ww grew its features: one reviewed kind at a time.
2. **Tier 2, Rust code mods** for the things data cannot do: multiplayer, the villager counter's UI, debug controls, new systems. Each one is a cdylib built with `kmp-sdk`, which turns the C vtable into a safe Rust API and wraps every callback in `catch_unwind`. Do not promise "never crashes" for this tier. Promise "a panic or a managed exception disables that mod and logs it, and the game keeps running". First-party mods are compiled into the core at first, like ww decision 16, and split into DLLs once the ABI settles (§1.6).
3. **Sandbox tier: later, only if the public ecosystem needs untrusted code mods.** Then weigh it again. One way is an in-house WASM interpreter on top of the same `kmp.*` API that `kmp-sdk` wraps. The interpreter's work is a binary decoder, a validator, an interpreter loop, linear memory with bounds checks, and a host import table that maps to the CoreV1 calls. The other way is an exception to the in-house rule for wasmtime. Data packs + reviewed Rust mods cover everything Stephen asked for, so this is not on the path.

Why this fits Stephen:
- It is Rust everywhere he writes code, and other people can contribute content without touching Rust.
- Crash safety is honest per tier. The most common mod (new content) is in the tier that is actually safe.
- Hot reload is cheapest where people iterate most: art and numbers.
- Sync safety is enforceable. The core sees every content id that a pack adds.
- Distribution of the content tier is text + PNG, which carries no native-code trust problem.

### 1.4 Content ids that agree on every peer and keep vanilla saves loadable

These are open checks, not solved problems. Each needs a dump read before anything is built.
- `PrefabManager.GetPrefabById(int)` and `idPrefabPairs: Dictionary<int, PrefabID>`, with `PrefabID.prefabID` (verified names). Proposal: custom content gets prefab ids from a **reserved range**, assigned **sequentially over the sorted (mod id, content key) list**. The join gate's `mods_hash` (§4.3) already guarantees that every peer has the same content set, so sequential assignment is identical everywhere and, unlike hashing into a range, cannot collide. The range must also stay clear of nplayer's net id windows (ids 700-899 and the per-client windows such as 16000..22705 at cap 6, STATUS M5). Open: the range that vanilla never uses, how `InitializePrefabMasterCopies` fills the dictionary, and whether clones registered after `Start` are found by `GetPrefabById`.
- `SteedType` is an int enum (verified: `INVALID = -1`, `Bear`, ... `SkeletonHorse`, then **`Total`** as the last member). `Total` suggests arrays sized by it, so a custom value above `Total` may index past the end of such an array. Every use of `SteedType.Total` has to be found before custom values are used (open). Open: `NetworkPostbox.SteedTypeToCode(SteedType) -> short` (verified to be called from `SteedSpawn`) may be a table or a switch that returns a default for unknown values. `CampaignSaveData.GetSteedStatus(SteedType)` (verified call) may index an array. Both may need hooks that map custom types through the content registry.
- **Saves:** `IslandSaveData.TrySaveToStream` writes `ObjectData` through `JsonUtility.ToJson` (WORLD-STATE §5). If a custom steed is saved with its custom prefab id, a vanilla game, or the game after the mod is removed, cannot load that island. Proposal: the vanilla save keeps the **base** prefab id (so it loads as the vanilla steed), and a **sidecar file** next to the island file records `{persistent id -> content key}`. When the mod is present, load re-applies the variant. When it is absent, the steed is vanilla. Open: the persistent id is `name-InstanceID` and process-local (WORLD-STATE §4). A sidecar needs a key that survives a reload, such as the object's index in `objects` or its x position + prefab id.
- **Co-op:** a joining client receives the island save stream (WORLD-STATE §6). The sidecar must go with it: send it over the mod's net channel before `LoadWorldFromHostStream`, or embed it in a field the vanilla loader ignores (inferred).

### 1.5 Hot reload (inferred, not proven)

- **Data packs:** re-read the files, diff them against the registry, rebuild the changed sprites, and update the tuned fields on live clones. Objects already spawned keep their prefab until they respawn. A "respawn all of type X" debug command closes the loop.
- **Rust code mods** (optional; until it is proven, the fast path is restarting the instance through the rig, as ECO-OWN-SYSTEMS §6.8 recommends): the core calls `on_unload` at a frame boundary on the main thread. The core removes every hook the mod owns (it owns the detours, §2.2, so the mod's callback is simply unlinked from the chain, and a `detour::remove` only happens when the chain is empty), drops its commands, events, net channels and overlay items, and waits until no mod-owned thread is alive. Only then does it call `FreeLibrary`, and then it loads the new copy. Conditions: the mod must start no threads the core does not track, register no `thread_local!` destructors that run later, and leak no callbacks into il2cpp (delegates, `Action<Steed>` subscriptions). The core loads `mods/<id>/<id>.dll` from a copied file (`cache/<id>-<hash>.dll`), so the original stays writable for cargo. `detour::remove` already leaks the trampoline on purpose (a thread may still be inside it), and the multiplexer keeps the same rule.
- Proving it is work: a test mod that hooks `Player.Update`, gets reloaded 100 times while the rig drives the game, with handle count, memory and hook-hit counts checked afterwards.

### 1.6 The C ABI (own, versioned, no deps)

- `kmp-abi` crate (`#![no_std]`-compatible, `#[repr(C)]` only): `CoreV1 { size: u32, abi_major: u16, abi_minor: u16, fn ptrs... }` and `ModV1 { size, abi, id: StrRef, on_load, on_unload, on_event, ... }`. New functions are **appended**. Callers check `size` before using a field (the `abi_stable` prefix-struct idea, written by hand). A major version bump is a breaking change, and the loader refuses mismatches.
- Only these cross the boundary: integers, floats, `StrRef { ptr, len }`, `Bytes { ptr, len }`, opaque handles (`ModId`, `HookId`, `ObjRef`), and function pointers with `extern "C"` signatures. **No Rust types** (`String`, `Vec`, `Json`, trait objects). Today's `ctl::Handler = fn(&Json) -> Json` cannot be exported as it is. At the ABI, a command becomes `extern "C" fn(ctx, req: Bytes, out: *mut OutBuf) -> i32`, carrying JSON bytes. `kmp-sdk` parses those with the shared `json.rs`, which moves into a `kmp-json` crate so the core, the SDK, the MCP adapters and the rig all use one parser and still have no external deps.
- Memory: each side frees what it allocated. Returned buffers come from a core-provided `alloc` / `free` pair.
- First-party mods are compiled in while the ABI is `0.x`, as `kmp-mod-*` crates linked into the core and registered through the same `ModV1` table built in-process. Every mod is written against the ABI from the start, so moving one out to a DLL is a build change, not a rewrite.

---

## 2. Core API surface

Everything below maps to something `kmp-loader` already has (verified paths), or says it is new.

Open proof for the multiplexer: a managed exception unwinding through a hook frame (`extern "C-unwind"`) is still unexercised live (STATUS open issues). With pre/post chains, an original that throws skips `post`. So the multiplexer must be unwind-transparent: per-call state in Drop guards (the nplayer `enter`/`leave` fix), no `post` work that must run, and a live test with `throwtest`-style exceptions through a multiplexed hook.

| Area | Exists today | Core API for mods |
|---|---|---|
| **il2cpp access** | `il2cpp::Runtime` (`class`, `method`, `methods_named`, `field`, `get_field`, `get_static_field`, `invoke`, `invoke_ex` with exception capture, `call_static`, `new_object`, `new_string`, `read_string`, `unbox`, `type_object`, `nested_class`, `set_ref_field` GC barrier, `icall`, `thread_attached`) | The same calls as `CoreV1` functions, plus **per-mod contract entries**: a mod lists `class/method/argc/field` in `mod.toml`. The core resolves them at load (`contract.rs` already does this for the core), and a missing entry disables only that mod or feature (pitt `ERR_UNAVAILABLE`). Cached handles, so no per-frame name lookups. |
| **Hooks** | `detour::install_into` (atomic 8-byte compare-exchange or suspend-all + RIP check), `remove`, `latehook` (install/remove while the method runs, proven in M3) | **Hook multiplexer.** `hook(target: MethodRef, prio, pre?, post?, replace?) -> HookId`. The core owns one detour per target and calls the chain in priority order. `pre` can skip the original. At most one mod may `replace` a target, and a second one is refused at load (like ww's non-overlapping write sets). Each `HookId` is owned by a mod, so unloading a mod unlinks all of its hooks. Every callback runs inside the SDK's `catch_unwind`. A panic, or a managed exception re-logged through `invoke_ex` + `log_exception`, counts a strike, and N strikes QUARANTINE the mod (pitt / ww). Note: same-assembly direct callers may call out-of-line copies (STATUS M1 caveat), so the multiplexer must be able to hook the `usym`-named copies too. |
| **Main-thread scheduling** | `ctl::drain` from the `SteamManager.Update` / `Game.Update` hooks, `MAX_JOBS_PER_TICK`, job deadlines | `post_main(fn, deadline)`, `every_frame(fn)`, `after_frames(n, fn)`, `after_seconds(t, fn)` (game time or real time). Each job's time is budgeted and logged when it runs over. |
| **Events** | Ad hoc: coop/nplayer counters, `net` events, ProgramDirector state polling in `status` | An event bus with typed events, `seq`, `t_ms` and `source: local / net` (pitt's `begin_apply` / `end_apply` tag for "the host changed it"). Proposed set: `frame`, `program_state` (ProgramDirector), `scene_loaded`, `land_changed` (`CampaignSaveData.currentLand`), `biome`, `day_started` / `night_started`, `season_changed`, `wave_spawned` / `wave_cleared` (EnemyManager), `coin_paid` (Payable + amount + payer slot), `subject_recruited` / `promoted` (Beggar/Peasant to role), `building_built` / `upgraded`, `steed_mounted`, `player_joined` / `left` (kmp-net PEER_JOINED/LEFT), `crown_lost`, `boat_sailed`, `save_written` / `loaded`. Each one is a hook point that has to be verified in the dump. Some are polled edges instead of hooks (ww decision 9) where a hook is risky, and the docs say which. |
| **Commands** | `ctl::register(Command{name, main_thread, handler, help})`, ~30 commands across commands/coop/nplayer/rules | Same table, with **namespacing** (`<mod>.<cmd>`, core commands unprefixed), a **JSON schema for args** (the MCP tool list is generated from it, §3), flags `cheat`, `host_only`, `test_only`, and pitt's result shape `{ok, value, error, code}`. In co-op a command with `replicate` runs on the host, and the client gets its result when the host replies. |
| **Config** | `config.rs`: `kmp.toml` (own parser), env overrides | `mods/<id>/config.toml` with defaults from the manifest, `get(key)`, an `on_change` callback, and a schema so the in-game manager can render the settings. Host-authoritative keys are pushed to clients (like `rules` knobs). |
| **Logging** | `log.rs` (`kmp.log`, rotation), `warn!` | `log(level, msg)` with the mod id prefixed. Optional per-mod file. Rate-limited so a mod that logs every frame cannot fill the disk. |
| **Save sidecars** | No. `testmode` redirects `persistentDataPath` to profiles. | `sidecar_write(scope: global / campaign / island, key, bytes)` and `sidecar_read`, stored next to the vanilla save (`<save dir>/kmp/<mod>/<file>`), written when the game saves (hook on `IslandSaveData.Save` / `CampaignSaveData`), and never inside vanilla files, so removing the mod leaves the save loadable. In co-op the host owns sidecars and sends them to joiners before the world loads (§1.4). |
| **Net channels** | kmp-net: 4 transport channels (CONTROL/GAME/BULK/STATE), app kinds from 32 (`GAME` 32, `BULK` 33, `STATE` 34; the PROTOCOL §4 table lists no kind above 34), validator whitelist in which each kind is bound to one channel, reliability, direction, size cap and rate, tunable with `Rules::set`, host `relay` | The validator binds one kind to one channel and reliability, so a single `MOD` kind does not fit. Instead: **two fixed kinds, `MOD_RELIABLE` (35) on BULK and `MOD_STATE` (36) on STATE (unreliable)**. Mod traffic never rides GAME, because a reliable mod message there would stall the game's replication stream. Payload header: `mod_channel u16` (a sequential index over the sorted (mod, channel) list, agreed through `mods_hash`) + `msg u16`. Mods call `net_register(name, reliable, max_size, rate)`, and the core enforces per-(mod, channel) caps itself on top of the kind's rule. A larger alternative is one kind per registered channel (`Rules::set` at session start), at the cost of using up the u8 kind space. Messages from a mod a peer lacks are refused by the handshake, so they never reach it. Delivery: `send_host`, `send_peer(slot)`, `broadcast`. The host relays through the existing `HostSession::relay`. Reliable violations kick the peer (PROTOCOL §4 policy). |
| **Content registry** | No | `content.register_prefab(key, base_prefab, patch)`, `register_sprite_sheet(key, png, grid, pivots, ppu)`, `register_enum_value(enum, key)` (SteedType, EnemyType), and lookups by key. Sprites come from PNG bytes via `Texture2D` + `ImageConversion.LoadImage` (the `UnityEngine.ImageConversionModule` assembly is present, verified in `assembly_type_counts.tsv`; the exact icall still needs checking) and `Sprite.Create` with point filtering for pixel art. The `content` mod is the main user. Code mods can register content too. |
| **UI overlay** | No | Small primitives: `overlay.text(id, anchor, string, style)`, `overlay.panel`, `overlay.icon(sprite)`, `overlay.remove(id)`, all owned per mod. Built on a Canvas + `UnityEngine.UI` / `TextMeshPro` objects created through il2cpp (both assemblies present, verified; `docs/design/ART.md` is still to be written). The core cannot add new managed MonoBehaviour classes, so IMGUI `OnGUI` would need an existing component's `OnGUI` to hook (inferred). Used by the villager counter, the mod manager and the debug HUD. Every primitive follows the repo's art rule (CLAUDE.md, docs/design/ART.md): the game's pixel scale, point filtering, integer scaling, pixel-snapped positions, the game's pixel font and palette. The core enforces those as defaults, so mods cannot easily get smooth UI. Reuse the game's own UI sprites at runtime where possible. |
| **Identity** | `nplayer` slots, P3+ puppets, synthetic Steam ids | `players()`: slot, local/remote, monarch object, steed, wallet. `local_slot()`. Stable per session (pitt). |
| **World queries** | `objects {class}` (FindObjectsOfType), `payables`, `ids`, `status.players` | Typed helpers: `subjects_by_role()` (Archer, Worker/builder, Farmer, Knight, Pikeman, Ninja, Peasant, Beggar classes all verified in the dump), `buildings()`, `enemies()`, `steeds()`, `wallet(slot)`, `kingdom()`. The villager counter mod is mostly this plus an overlay. Under co-op, clients count from their replicated copies (inferred: villagers are replicated objects on clients, which needs a check). |

API stability: `api = "0.1"`, v0 UNSTABLE banner (ww decision 2). Rules for the minor version: append only within a major.

---

## 3. Debug-controls mod

### 3.1 Prior art (checked)

| Project | Whose | Shape |
|---|---|---|
| `StephenSHorton/STS2MCP` (gh) | **A fork** of Gennadiyev/STS2MCP | An in-game mod serving a localhost REST API (`localhost:15526`), plus a separate Python MCP server (`mcp/server.py`, run with `uv`). `--mode` trims the tool list. The manifest carries `affects_gameplay`. The README warns that external programs can control the game. |
| `StephenSHorton/sbox-mcp` (gh, archived) | His | A .NET stdio MCP server talking over a WebSocket to a bridge addon in the editor. Archived because s&box now ships a **first-party in-process HTTP MCP** (`claude mcp add --transport http sbox http://127.0.0.1:7269/mcp`, with custom tools from attributes): no bridge process. |
| `~/projects/kaizen/crates/mcp` | His, Rust | A hand-written stdio MCP (`kaizen-mcp`). The tool list is `kaizen_core::catalog()`, the same list the UI calls. Supports protocol versions 2024-11-05..2025-11-25. Uses `serde_json`, so under the no-deps rule a kmp version would use the shared `kmp-json` crate instead. |
| `~/projects/blender_mcp` | **Not his** (Blender Lab's) | An add-on with a TCP socket inside Blender + a separate stdio MCP process. Useful only as a pattern. |
| `~/projects/sbox-mcp` local folder | not found | (The archived repo is on GitHub only.) |

Lessons: one catalog that both the UI and MCP use (kaizen). The game serves the API and the MCP layer stays thin (STS2). The newest pattern serves MCP straight from the host app over HTTP with no bridge (s&box first-party). A clear "this lets programs control your game" warning, and a flag in the manifest (STS2).

### 3.2 Recommendation

- **One command table** (§2, namespaced and with schemas). Every transport is a view of it.
- **One listener on 127.0.0.1** (`ctl.rs` already binds only 127.0.0.1, verified). The first bytes of a connection pick the protocol:
  - line-JSON: unchanged, for `kmp-rig` and existing scripts (the rig keeps each instance's port in its state, verified in `kmp-rig/src/state.rs`);
  - `POST /v1/cmd/<name>` with a JSON body, and `GET /v1/commands` (the table with schemas), for curl and other tools;
  - `POST /mcp`: **streamable-HTTP MCP**, answering with single JSON responses only (no SSE stream). `initialize`, `tools/list` (generated from the command table, filtered to the commands whose mod enabled MCP), `tools/call` (runs the command). Claude Code would connect with `claude mcp add --transport http kingdom http://127.0.0.1:<port>/mcp` plus an auth header (inferred: the exact header flag needs checking against the current Claude Code CLI). No bridge process, the s&box model. A minimal HTTP/1.1 parser (request line, headers, Content-Length body, no chunked uploads, `MAX_LINE`-style caps) is small work in std.
- **`kmp-rig mcp`**: a stdio MCP server inside the rig binary for multi-instance runs. Its tools take `instance` and fan out to each instance's port. It adds rig-only tools: `launch`, `kill`, `shot` (PrintWindow, no focus change, verified in `shot.rs`), `logs`. This replaces the hand-run `cmd <i> {...}` recipes in docs/TESTING.md for AI-driven tests.
- **Auth and web safety.** The token is not mainly for other local users. It stops a web page in Stephen's browser from POSTing to `127.0.0.1` (CSRF and DNS rebinding). So: a random token per launch, written to `%KMP_HOME%/ctl.token` (rig) or shown in the debug-mod settings. Required on HTTP and MCP. Reject any request with an `Origin` header. Require `Host` to be `127.0.0.1:<port>` or `localhost:<port>`. The line-JSON path stays token-free only in test profiles (it cannot be reached from a browser, because browsers cannot speak raw line protocols, but a token there too costs little).
- **Off by default.** The listener starts only with `ctl_port`, `KMP_CTL_PORT` or the debug mod enabled. The manifest says `dev = true` and `multiplayer = "local_only"` (the mod runs on every instance, because the rig drives clients with `move`, `pay` and `join`). The world-changing commands carry `host_only` one by one (§3.3), and a client's call goes to the host as an authority command.
- **Co-op rules.** Cheat commands are `host_only` and run on the host through the replicated-command path, so a client cannot spawn waves in someone else's game. In a public session (Steam lobby, M7) the debug mod refuses cheats unless the host has turned on "allow debug in this session". Joiners see that flag in the lobby data before they join. The rig's loopback sessions count as test profiles and are allowed.
- **Audit.** Every command run over HTTP or MCP goes to `kmp.log` with its source (`rig`, `rest`, `mcp:<client name>`), like kaizen's "agent (for person)" log line.

### 3.3 Tool set

Existing = a ctl command today (verified in docs/TESTING.md and source). New = to build. Host-only means it changes shared world state in co-op. Any-peer means it acts on the local player or only reads.

| Tool | Status | Scope | Notes |
|---|---|---|---|
| `status` | existing | any | ProgramDirector state, scene, players, net, build |
| `move` (`dx` / `x`, speed) | existing | any (own monarch) | `Mover.SetGoalNoHaglet` |
| `drop` coin/gem | existing | any | `Player.TryDropCurrency` |
| `pay` (hold ms) | existing | any | the real pay input path |
| `payables` / `objects` / `ids` | existing | any (read) | |
| `timescale` | existing | host-only | `Time.timeScale` |
| `wavespawn` / `wavecalc` | existing (rules) | host-only | `EnemyManager.SpawnWaveImmediate` |
| `newgame` / `host` / `join` / `leave` | existing | any | menu and session driving |
| `invoke` / `call` | existing | host-only, test profile | raw managed calls. Keep them out of MCP by default (too sharp), and allow them with a flag |
| `teleport` (x, land) | new | any own / host for others | set the monarch's (and steed's) x, then resync the camera. Co-op: our own position replicates through PositionSync |
| `give` coins/gems | new | host-only | wallet APIs (`Wallet`) |
| `set_time` (day, hour, season) | new | host-only | `Director` / `KingdomDateTime` / `Season` (verified class names; setters still to find). Replicated through weather and time catch-up (`WeatherCatchupMessage` exists) |
| `spawn` enemy / critter / villager / steed (type, x, n) | new | host-only | `PrefabManager.GetPrefabById` + the game's spawn paths. Content-registry keys work too |
| `grant_steed` (type, slot) | new | host-only | `SteedSpawn` / `CampaignSaveData.GetSteedStatus` path |
| `switch_land` / `biome` | new | host-only | `CampaignSaveData.currentLand`, boat-sail path |
| `snapshot save <name>` / `snapshot load <name>` | new | host-only, test profile | "jump to game states": copy the profile's `Release/` campaign + island files (and sidecars) into `snapshots/<name>/`, and load them by restarting the campaign from those files. The quicker in-process path is `IslandSaveData.TrySaveToStream` -> bytes and `LoadWorldFromHostStream`, the same code the join catch-up already runs (WORLD-STATE §6) (inferred). Snapshots live only in test profiles and never touch real saves (STATUS rule) |
| `screenshot` | new in-game (`kmp-rig shot` exists) | any | rig: PrintWindow (verified, preferred). In-game: no `UnityEngine.ScreenCapture` class shows up in the 27257709 CoreModule dump (only profiler `DebugScreenCapture`), so an in-game grab would read back the camera's render texture (inferred, needs a check) |
| `world` query: people by type, buildings, enemies, steeds, coins | new (partly `objects`) | any (read) | shares the villager-counter helpers (§2 world queries) |
| `subscribe` events | new | any | long-poll `GET /v1/events?after=<seq>`. Not in MCP, which polls `events_since` instead |
| `log` / `help` / `ping` / `quit` | existing | any | |

---

## 4. Packaging and distribution

### 4.1 Layout on disk

```
<game>/version.dll                                  core (kmp-loader), the only file in the game folder
%LOCALAPPDATA%/kingdom-multiplayer/                 KMP_HOME (exists today)
  kmp.toml                                          core config (exists)
  mods.toml                                         enabled list + load order overrides (new)
  mods/<id>/mod.toml                                manifest
  mods/<id>/<id>.dll                                code mods only
  mods/<id>/content/*.toml, sprites/*.png           data packs
  mods/<id>/config.toml                             user settings (written by the manager)
  cache/                                            shadow-copied DLLs, built sprite atlases
  logs/kmp.log                                      (exists)
  profiles/<name>/                                  test profiles (exists)
```

Mods live in KMP_HOME, not the game folder, so "Verify integrity" and game updates never touch them. Only `version.dll` sits next to the exe (that is already the install).

### 4.2 Manifest (`mod.toml`)

The core's reader in `config.rs` handles `key = value`, `[section]`, `#` comments, bool, int, float, string and one-line string arrays only (verified). Inline tables (`dependencies = { a = "^1" }`) and multi-line arrays need parser work, or the manifest uses `[dependencies]` sections instead.

ww's `mod.json` fields, adapted:
- `id` (lowercase, equals the folder name), `name`, `version` (semver), `authors`, `description`
- `api = "^0.1"`: core API range
- `kind = "code" | "data"`
- `[dependencies]` section (`multiplayer = "^1"`), `[optional_dependencies]`
- `load_order` (ties only)
- `multiplayer = "client_required" | "host_only" | "local_only"`: client_required mods enter the session's mods hash. host_only mods run only on the host (difficulty knobs). Debug cheats are not a host_only mod: the debug mod is local_only and marks its cheat commands host_only. local_only mods are UI or read-only (villager counter).
- `provides = ["net"]`: only one mod may provide the session or transport (the multiplayer mod), as in pitt and ww.
- `dev = true`: hidden unless dev mods are on (debug controls)
- `contract = [...]`: the il2cpp entries it needs (§2)
- `hooks_replace = [...]`: targets it replaces, checked for overlap at load
- `game_builds = [...]` (optional): known GameAssembly sha256 values. Anything else is a warning, like the core's build gate.
- `affects_gameplay` (from STS2): shown in the manager and lobby.

### 4.3 Co-op handshake

- The host computes `mods_hash = H(sorted (id, version, content_hash) for every enabled client_required mod)`, where `content_hash` covers a data pack's files. It goes in HELLO next to `mod_version` (PROTOCOL §3; ww decision 13 did the same in the lobby join). A mismatch gets a new reject reason `Mods`, with the list of differences sent back so the client can show "host needs steeds-pack 1.2.0".
- Later: the host offers its client_required **data packs** over BULK for a joiner to download and enable for that session only (safe: data only). Code mods are never pushed.
- In the Steam lobby (M7) the lobby data carries the mod list, so the browser can show it before a join.

### 4.4 In-game mod manager (a first-party `manager` mod, overlay UI)

- Opened from a key at the title menu: lists the installed mods with state (ENABLED, DISABLED, FAILED with the reason, QUARANTINED, UNAVAILABLE for a contract miss), version, `affects_gameplay`, and client_required badges.
- Enable or disable a mod, and edit its config through the schema.
- Data packs and code mods that can be reloaded reload in place. Others say "restart to apply".
- No mod browser or download at first. Installing a mod means dropping a folder into `mods/`, or running the installer.

### 4.5 Installer

- The existing `Install.bat` / `Uninstall.bat` (repo root) install the core and the first-party mods. Uninstall removes `version.dll` and leaves `mods/` and the sidecars, so reinstalling keeps settings, and vanilla saves still load because of the sidecar rule.
- A release zip per mod (`<id>-<version>.zip` holding `<id>/`), plus a "bundle" zip.
- The pitt-style AI disclosure and the overlap checker apply to every first-party mod, and no game code goes in any repo (STATUS decisions).

### 4.6 Monorepo for first-party mods

```
crates/
  kmp-loader/      core: loader, il2cpp, detour + hook multiplexer, ctl, events, content registry (the cdylib stays version.dll)
  kmp-abi/         repr(C) vtables, no deps
  kmp-sdk/         safe Rust API over kmp-abi, catch_unwind shims, mod! macro
  kmp-json/        json.rs moved out (shared by core, sdk, rig, mcp)
  kmp-net/         (exists)
  kmp-rig/         (exists) + `mcp` subcommand
  kmp-fakeclient/  (exists)
mods/
  multiplayer/     coop.rs + nplayer.rs + transport seam, provides = ["net"]
  coop-rules/      rules.rs (any-crown loss, all aboard, dog to host, difficulty), requires multiplayer
  content/         data-pack interpreter, ability kinds
  villager-counter/
  debug/           REST/MCP-exposed cheats + snapshots (dev = true, host_only)
  manager/         in-game mod manager UI
packs/
  steeds-extra/    a data pack: mod.toml + content/*.toml + sprites/*.png (incl. the chain-gun steed)
  critters-extra/
tools/
  validate_manifests.py   checks every mod.toml + pack schema (the local check, no CI per Stephen's rule)
```

`rules` is split from `multiplayer` because Stephen's decisions (any-crown loss and the others) are rules a host may want to change, while the transport is not (ww decision 4 did the same split: `coop` requires `multiplayer`).

---

## 5. What can start now, and what waits

Named work. No dates.

**Can start now. None of it touches the live co-op path the other agents are proving (M5-M8):**
1. Move `json.rs` into `kmp-json`. Add `kmp-abi` + `kmp-sdk` with the vtable and the `catch_unwind` shims. Unit tests only, no game.
2. Hook multiplexer in `detour/` (chains, ownership, a refusal when two mods replace the same target), unit-tested with fake targets the way `relocate` is tested today.
3. Namespacing and arg schemas for the `ctl` table, plus the HTTP/REST/MCP front on the same listener (token, Host, Origin), tested over loopback like `tcp_round_trip_on_loopback`.
4. `kmp-rig mcp` (stdio) wrapping the commands that already exist. It gives AI-driven testing straight away with today's `move` / `pay` / `drop` / `wavespawn` / `newgame` / `host` / `join`.
5. The data-pack schema and validator (`tools/validate_manifests.py`) and the villager counter's world query, which reads only and is local_only.
6. Dump research for the open checks in §1.4: the prefab id range, `SteedTypeToCode`, `GetSteedStatus`, the sprite and animator setup on `Steed` prefabs, and which `Director` / `KingdomDateTime` / `Season` setters exist.

**Waits on the multiplayer milestones:**
- Moving `coop` / `nplayer` / `rules` into `mods/multiplayer` + `mods/coop-rules`: after M6 is re-proven on build 27314101. Doing it in the middle of the proof would mix a refactor with live debugging.
- The `MOD` net kind, the `mods_hash` in HELLO, and the `Mods` reject reason: alongside or after M7 (Steam transport + isolation handshake), because the handshake changes there anyway.
- Content that co-op has to sync (new steeds or enemies in a shared world): after the §1.4 id and save checks, and after M7.
- Public-session debug rules and lobby mod lists: M7.
- Packaging and installer changes: with M8's release zip work.

**Order for content, once the core exists:** villager counter (read only, no sync) -> debug mod (makes every later test faster) -> one data-pack steed that reskins a vanilla steed (proves the prefab clone, sprites, ids, sidecar and co-op join) -> the chain-gun steed (the first new ability kind) -> critters, then enemies.
