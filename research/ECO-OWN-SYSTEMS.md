# Stephen's own mod systems: what to copy for a Kingdom mod ecosystem

Read-only study, 2026-12-11. The question: Stephen wants a mod **ecosystem** for Kingdom Two Crowns, not one multiplayer mod. The wanted mods are new steeds (one with dual-mounted chain guns), new enemies and critters, possibly DLC-sized content, a villager counter by type, and a debug-controls mod that serves an MCP/REST endpoint. He has done this kind of thing before. This page records how his earlier systems are built, what worked, what hurt, and what Kingdom should copy.

[OWN-MODS.md](OWN-MODS.md) already covers these repos from the **multiplayer** angle: transport, handshake, sync model, late join, rig and release. This page covers the **mod-system** angle and refers back to OWN-MODS rather than repeating it.

## Sources and baselines

| Repo | Read at | What it is |
|---|---|---|
| `~/projects/ww-multiplayer-v030` | detached `5458f9d` (2026-11-01). That is older than the v0.7.0 tag, but the mod runtime was finished by then (v0.4.0, Phase E4). | Wind Waker on Dolphin. A Go app plus injected PPC C. Multiplayer was rebuilt as a mod runtime, `wwapi`, with `mods/multiplayer`, `mods/coop` and `mods/example`. |
| `~/projects/pitt-multiplayer` | working tree, the unpushed `mp-0.2.4` work (head `8fd976a`) | Project P.I.T.T. (Godot/GDScript). The PittAPI loader is 1.2.1; PittMultiplayer is 0.2.4. |
| `~/projects/rimworld-mods` | `origin/main` | **Rimkit**: one RimWorld mod holding over 100 feature modules. It also has the `testbridge` module and the `tools/RwMcp` MCP server. |
| `~/projects/Rimworld-Multiplayer` | `rw-1.7` | The MP fork. Used here only for how mods are compared at join. |
| `~/projects/sentou-koubou` | `main` `f33e104` | Slay the Spire 2 content monorepo: characters, content packs and co-op QoL mods. |

Each claim is marked **(code)** when it was checked in source, or **(doc)** when it was read from the repo's own design or status docs. Identifiers only; no code is quoted.

---

## 1. The four systems side by side

| | ww `wwapi` | PittAPI | Rimkit | sentou-koubou |
|---|---|---|---|---|
| **Loading** | Compiled-in Go packages in a static list: `compiledMods()` and `devMods()` in `cmd/ww-multiplayer/mods.go` (code). There is no drop-in loading, because Go's `plugin` package does not work on Windows (doc, `docs/api/02-mods.md`). | Drop-in folders `<game>/mods/<Id>/` with `mod.json`, an entry script and optional script extensions (doc + code, `loader/`). | One package (`horton.rimkit`) with one DLL per module. `ModuleHost.Boot` scans the `Rimkit.*.dll` files for `IRimkitModule` (doc, `docs/ARCHITECTURE.md`). | One folder, one manifest and one DLL/PCK per mod. The game's own loader loads them, and the community library BaseLib supplies the content API (doc, `README.md`, `AGENTS.md`). |
| **Manifest** | Embedded `mod.json`, checked against `wwapi/schema/mod.schema.json` by `tools/validate_manifests` (code). | `mod.json` checked against `loader/schema/mod.schema.json` (code). | The `IRimkitModule` members (`Id`, `EnabledByDefault`, `PortStatus`); there is no file manifest (doc). | `<Mod>.json` with `id`, `version`, `min_game_version`, `dependencies`, `affects_gameplay`, `has_dll`, `has_pck` (code, `mods/trading-post/TradingPost.json`). |
| **Lifecycle** | Collect, filter, resolve, attach, contract check, `Init` in load order, `Run` under a supervisor, then stop in reverse order (doc). | Discover, validate, check versions, build the dependency graph, sort, compile-check, apply extensions in `_init`, then `_mod_init` (doc). | `Initialize` in the Mod constructor, `OnDefsLoaded` after defs, `Shutdown` never called mid-session (doc). | The game's own. |
| **Isolation** | `QUARANTINED`: the mod's context is cancelled and its subscriptions and commands are removed (doc + code `supervisor.go`). | `ErrorGuard` logger attribution and a quarantine threshold. Quarantined extensions stay active until a restart (doc). | Each module starts in its own try/catch. On a throw, its Harmony id `horton.rimkit.{id}` is unpatched (doc). | None of its own. |
| **Multiplayer gate** | `multiplayer: client_required \| host_only \| local_only`. `mods_hash` covers the `client_required` mods (doc + code). | The same field and the same hash, plus the `pittapi_version`, `pitt_version` and `mp_proto` exact-match checks (code, `lobby/lobby_model.gd`). | The MP fork compares mod files at join (doc). Per-module MP categories are in `docs/multiplayer/MODULE_MATRIX.md`. | `affects_gameplay` flag (code). |
| **Debug / AI control** | `wwdev`, a separate unshipped binary: stage-hop, auto-recapture, input, peek/poke (doc, CLAUDE.md). | Dev console with `cmd <name> <json>`, gated by `dev_console` (doc). | The `testbridge` module: a loopback JSON-line socket with a main-thread pump. `tools/RwMcp` is an MCP server over it (code + doc). | None. |

---

## 2. ww: how multiplayer became a mod system

**How it happened** (doc, `docs/api/00-design.md`). Before the change, generic game knowledge (memory, addresses, snapshots, write gates, actor walks, saves) sat under `internal/coop`, and everything else was in a 7,225-line `main.go`. Phases A-E moved it piece by piece. Phase A cleaned up. Phase B added the command registry, the event bus and the mod runtime. Phase C moved the generic game code into `wwapi/`. Phase D turned multiplayer and co-op into mods, added the example mod, the app integration and `mods_hash`, and split the dev tools into `wwdev`. Phase E split the C into core and multiplayer parts and added the contract header. Every PR handled one concern. Moves were `git mv` plus an import rewrite, and the golden and converge tests had to stay byte-identical.

**Mechanics** (doc + code, `wwapi/*.go`, `docs/api/02-mods.md`):
- **Mod interface.** A mod implements `Manifest()`, `Init(*Context)` and `Run(ctx)`. A mod with no long-running work embeds `wwapi.NoRun`. Optional capabilities are found by type assertion: `PublicAPI`, `NetProvider`, `CLI` and `PostPatcher`. `UI` and `NetChannel` were designed but never defined.
- **Context.** Everything a mod registers goes through its `Context`, which is bound to that mod: `Log` (prefixed `[id]`), `Events` (it can emit only `mod.<id>.*`), `Commands` (it can register only `mod.<id>.*`), `Config`, `DataDir`, `Has` / `Mod` (another mod's PublicAPI) and `Features`. Because ownership is tracked this way, quarantine can strip everything the mod registered.
- **Manifest fields.** `id` equals the folder name, and a leading `_` marks a fixture. The other fields are `version` (semver), `api` (a range against `wwapi.Version`), `dependencies` / `optional_dependencies` (ranges), `load_order`, `enabled_by_default`, `dev`, `game_ids`, `multiplayer`, `provides` (only `net`, at most one provider), `needs` (blob Features; a missing one gives `NEEDS_REPATCH`), `writes` (a declared address set) and `c` (reserved). Unknown fields and duplicate keys are refused.
- **Resolver.** It never fails as a whole. Every problem becomes one mod's status (`LOADED`, `DISABLED`, `FAILED`, `QUARANTINED`, `NEEDS_REPATCH`), and a failure passes to the mods that depend on it. The order is topological, then `load_order`, then id. Ranges use npm-style semver from the project's own `wwapi/semver`. The JSON Schema validator is the project's own too, and it refuses any schema keyword it does not implement.
- **Enable and disable.** `config.Mods[id].Enabled` holds the saved setting, and the `--mods=`, `--no-mod=` and `--dev` flags override it for one run. A toggle on the GUI Mods page takes effect at the next start. `mods [--json]` lists the statuses without running anything.
- **Versioning.** There are three version numbers: `wwapi.Version`, the C ABI (the WWMB header plus `BlobHash`), and each mod's wire protocol. `mods_hash` is the SHA-256 of the sorted `id@version` strings of the `client_required` mods that load. It travels in the lobby HELLO and in a caps-bit player hello. A mismatch is refused with both mod lists in plain words, and a hello with no hash (an older build) is still accepted.
- **Test fixtures.** `mods/_fixtures/` holds one folder per failure mode: bad manifest, bad range, api mismatch, missing dependency, cycle, `Init` error, `Run` panic and handler panic. Go tools skip `_` folders, and the wwapi tests import them by path.
- **Example and guide.** `mods/example` is a dev mod. It logs events and registers `mark` / `goto`, and its tests run on `wwapi/fakegame`. `03-writing-a-mod.md` walks through it file by file.
- **C side: the mailbox.** There is one injected blob. Go reaches it through a fixed-address mailbox whose layout is generated from the C header (`tools/gen_mailbox`). A test fails when the generated copy is stale. The blob advertises a Features word that the mods' `needs` are checked against. Overflow C code ships as a REL module loaded by the game's own linker.

**What worked**
- Status-per-mod resolution (never a global failure), the `_fixtures` folder per failure mode, and `mods --json`. These made the runtime testable without the game.
- **One audited write path.** `commands.Registry` sits in front of every game write: a mod's `Game().Mem()` is read-only, and writes are refused while the contract check refuses the build.
- **`mods_hash` refusals that name the mods.** Players see the difference and know what to turn on or off.
- **Dev tooling kept out of the shipped exe.** The research probes, rig commands and state jumps live in `wwdev`, which is never shipped.

**What hurt** (evidence in brackets)
- **The runtime never got a third real mod.** Enemy sync, the biggest feature after the runtime landed, is a package under `mods/enemysync` with no `mod.json` and no `mod.go`. It is not in `compiledMods()`, and `mods/multiplayer/engine/{game,session}.go` import it directly (code). New features went the quick way once the frame existed.
- **The surface a content mod needs was never built.** The app never attaches a `wwapi.Game`, so `Features`, `NEEDS_REPATCH` and `core.player.warp` are inactive in the app. `writes` is a placeholder, `Context.Allow` does not exist, and `UI` and `NetChannel` are undefined (doc, `02-mods.md`). The lifecycle shipped; the content API did not.
- **Polled events only.** Game events are snapshot edges at 10 Hz, so a short toggle can be missed (doc, decision 9).
- **Every C/REL change meant a re-patch plus a save-state recapture** by Stephen's keystroke. That was the project's bottleneck (memory note `ww-multiplayer-handoff-2026-10`). Moving the mailbox address, for example (v0.7.0, lever 4), broke every older blob and save state.
- **Shared low-level channels collide.** `core.player.warp` and co-op's escape warps share `warp_seq`, so the design had to note "refuse it while co-op is on" (doc, D4).
- **`mods_hash` is strict about on/off too.** A player who turns the co-op mod off (not the co-op session option) cannot join a host who has it on (doc).
- **The refactor cost about thirty PRs before any new mod existed** (the A-E checklist). It paid off for testability, not for an ecosystem.

---

## 3. PittAPI (P.I.T.T.)

**Mechanics** (doc `docs/API-DESIGN.md` + README; code `loader/`, `mods/PittMultiplayer/`):
- **Boot.** The installer writes `override.cfg` with one `[autoload]` line. Mod code runs in two phases. In `_init`, before the game's scenes load, the script extensions declared in `mod.json` are applied with `take_over_path`, and they stack. In `_ready`, each mod's entry node gets `_mod_init(api)`.
- **Manifest.** The fields are `id`, `name`, `version`, `api_version`, `entry`, `dependencies`, `optional_dependencies`, `load_order`, `extensions[]`, `game_versions[]`, `multiplayer`, `provides` and `core`. Mods are enabled unless `user://pittapi/mods.cfg [enabled] Id=false` says otherwise, so the game folder is never touched to disable one.
- **Facade context.** `PittAPIContext` gives each mod `log`, `config`, `events`, `commands`, `entities`, `state`, `spawn`, `player`, `hud`, `input`, `saves`, `console` and `net`, plus `has_mod` and `get_mod_api`.
- **Commands are the only way to change state.** A command is registered with options `schema`, `cheat`, `authority_only`, `scope` (`authority` / `local`), `replicate` and `remote` (whether a host accepts it from a client). A result carries `done` and `completed`, and mods must honour them so the same code works when a command is answered remotely. The wire envelope is `{v,id,name,args,mod,origin,t}`.
- **Events and ids.** Events carry JSON-safe payloads with `seq`, `origin` and `source`, and they support wildcards, `last()` and `wait()`. Entity ids are allocated by the authority. Static fixtures get ids hashed from a deterministic key, the same on every peer without negotiation.
- **Contract per feature group** (`loader/core/contract.gd`, `tools/contract_check.py`). Each API feature owns a group of game members. If any member is missing, **only that feature** is disabled (`ERR_UNAVAILABLE`), and the same list is checked offline against the decomp.
- **Save safety (§5).** Mods never write the game's save files. Mod data goes in a **sidecar**, `user://pittapi/saves/<save-key>/<mod_id>.json`. It is written atomically when the save is detected, read on load, and deleted when the slot is deleted. Mod-content keys never go into the game's own save structures, because the game drops unknown keys on load and the next save loses them. The one exception is a registry the game stores only by id and skips when an id is unknown (milestones, namespaced `mod.<id>.<name>`).
- **Cheat-class commands.** They are tagged `cheat`. Used on a real slot, they stamp the sidecar `{"cheated": true}`, and in multiplayer the host decides whether cheats are allowed.
- **HUD (§6.8).** The loader owns a CanvasLayer that works on the menus too. Mods get `toast`, `banner`, `floating_text` and `add_panel(id, control)`, and quarantine removes a mod's panels.
- **Keybinds (§6.9).** Mod actions are named `mod_<id>_<name>` and stored in the loader's own `keybinds.cfg`, never in the game's bindings file, which the game rewrites. Conflicts with game actions and other mods are reported.
- **Per-mod config (§6.10).** `config/<id>.cfg` holds typed keys defined with defaults, ranges and descriptions, and saving is debounced.
- **Lints and checks in `tools/`:** `validate_manifests.py`, `contract_check.py`, `check_game_code_overlap.py` (run before every public commit) and `fx_sink_lint.py`.

**What worked**
- **Multiplayer was built as a seam from day one.** §7 of the design says "no v1 code changes are needed" for the Steam layer: the MP mod installs a `SteamAuthority` and becomes the only `provides: net` mod. The MP mod then shipped on top of the loader. Loader changes did follow (§3.2 L7-L9 of MP2-DESIGN: entity adoption, the reconcile gate, a `reused` flag), but they came as minor API bumps (1.2, then 1.2.1).
- **Sidecar saves plus `safe_fs`.** Every file write goes through `core/safe_fs.gd`, which refuses the game's own save, profile and config names and anything outside `user://pittapi/`. There has been no save-loss story.
- **The session module registry** (MP2 §2.6): `net/session.gd` stopped growing per feature, because each stream registers a module.
- **`fx_sink_lint.py`.** It turns "a gated handler drops client feedback" into a check against the decomp, with an allowlist whose stale entries also fail.

**What hurt**
- **Script extensions can't be undone at runtime.** A quarantined mod's patches stay until a restart; the mod is only auto-disabled for the next boot (doc + README).
- **The multiplayer mod is mostly extensions.** PittMultiplayer's `mod.json` lists about 80 extension files (code), one per game script it gates. Each needed a sink, replay or input gate and a check of what feedback it hid on clients. The 0.2.4 sync-gap sweep still left 9 TODO entries in `fx_sink_lint_allow.txt` (memory note `pitt-mp-0.2.4-perf-sync`).
- **Exact version lockstep.** The lobby is joinable only when `pitt_version`, `pittapi_version`, `mp_proto` and `mods_hash` all match exactly (code). A loader patch bump forces every peer to update.
- **No sandbox.** GDScript can poke game globals directly; "only through commands" is policy plus code review.
- **The design doc stayed marked "not built yet"** after it shipped. The truth moved to the README's "Implementation notes". Keep one status source.

---

## 4. Rimkit (rimworld-mods): one mod, many modules, and an AI test bridge

**Mechanics** (doc `docs/ARCHITECTURE.md`, `docs/multiplayer/*.md`, `tools/RwMcp/README.md`; code `Rimkit/Source/Rimkit.TestBridge/`):
- **One package, many DLLs.** One `About.xml` and one Core (`Rimkit.Core`, the only `Verse.Mod`). Each feature is an `IRimkitModule` (`Id`, `DisplayName`, `EnabledByDefault`, `PortStatus`, `Initialize`, `OnDefsLoaded`, `Shutdown`, `OnSimSettingsChanged`, `DrawSettings`) in its own assembly. A module keeps one handle, `IModuleContext`: `Harmony`, `Log`, `Settings`, `Sync`, `IsEnabled`.
- **Per-module patch owner.** Each module gets the Harmony id `horton.rimkit.{moduleId}`, so a failed start unpatches exactly that module. Upstream ids were remapped onto this scheme so they unpatch too.
- **Required shared services.** Settings, logging, MP mutations (`IMultiplayerSync.Run`), soft mod detection (`SoftMods`), silent def lookup (`DefLookup.NamedOrNull`) and optional DLLs all come from Core. No module ships its own copy.
- **Toggles need a restart.** `disabledModules` is in the settings; a change applies after a restart (`ModuleHost.RestartPending`).
- **Save compatibility.** Types that saves store by name keep their original names, and `SaveTypeAliases` remaps names left over from renames. Module ids "do not rename once shipped".
- **A list of shared hook points.** `ARCHITECTURE.md` keeps a table of vanilla methods patched by two or more modules, and calls out skip-prefixes as the risk.
- **MP classification** (`MODULE_MATRIX.md`). Every module gets categories: *client-only UI/visual*, *settings-affecting-sim*, *player actions need sync* and *tick/Rand/static determinism risk*. The cross-cutting fixes are: settings must match and be synced, every `Sync.Run` call site must be classed as PlayerCommand, SimEffect or LocalOnly, and module toggles must be identical and cannot change during a session. Code that is safe on purpose carries an `[MpSafe("reason")]` attribute, so the `ilscan` static check does not flag it (doc, `MULTI_COLONY.md`; memory note `push-without-ingame-test`: rw-1.7 pushes gate on build, tests and ilscan).
- **`testbridge` module.**
  - Transport: a loopback TCP socket, one JSON line in (`{"cmd","args"}`) and one line out (`{"ok","result"|"error"}`). Socket threads only parse and queue; every game call runs on the main thread from a pump (code, `Bridge.cs`).
  - Arming: the module serves only when the game starts with `-rimkitbridge` (doc).
  - Commands: status, logs and problems, debug actions, load_save, host/join, speed and waiting for ticks, pawn and job queries, designate, perf, rand_trace, hot_reload.
- **`tools/RwMcp`.** A separate MCP server process. It launches a host and a client with their own data folders and bridge ports, and exposes typed tools: `start_session`, `new_game` (seconds instead of minutes), `hot_reload` (method bodies only), `wait_ticks`, `read_log` / `read_problems`, `list_desyncs`, and raw `bridge`. Python scenarios in `scenarios/` drive it.

**What worked**
- **One installable package with per-feature toggles** for everything Stephen plays.
- **A failed module unpatches only itself**, by Harmony owner id.
- **The MODULE_MATRIX categories.** They tell you, module by module, what each needs before it is MP-safe.
- **TestBridge plus RwMcp is the direct precedent for Kingdom's debug-controls mod.** It is the same shape as `kmp-loader`'s `ctl.rs` (loopback line JSON with a main-thread drain), with the MCP layer kept outside the game process.

**What hurt**
- **Settings are not covered by the MP config sync.** Every gameplay module's settings had to be classed sim or client after the fact (doc, MODULE_MATRIX "Cross-cutting items" 1-3).
- **Two settings stores that can't be merged** (`IndependentModSettings` and `ModuleSettingsStore`, which use different XML shapes) (doc).
- **Folding mods in after the fact cost re-implementation.** Every upstream MP-Compat patch keys on the original package id, so none of them activate for Rimkit, and each had to be rewritten inside it (doc). Build sync-safety in from the start instead.
- **Test instances clobbered the player's own log** until RwMcp passed `-NoFileLog` and the bridge re-opened a per-instance log (doc, RwMcp README "Logs").

---

## 5. sentou-koubou: content monorepo

(doc `README.md`, `AGENTS.md`, `tools/README.md`; code: manifests)
- **Layout.** `mods/<mod-id>/` holds a matching id, project, manifest and asset root. The 18 mods range from full character kits to small QoL and MP fixes.
- **Releases are per mod.** Each mod gets its own tag (`whitney/v0.2.0`) and its own zip, made by `tools/release_mod.py`, which bumps the version, builds, zips, tags and creates the GH release. There is no monorepo version.
- **Content comes from generators.** `tools/generate_<char>_kit.py` writes the card classes, merges localization and refreshes the catalog JSON. **Hand-authored files sit on a keep-list and are never overwritten.** Balancing uses a gitignored reference dump of the base game's content.
- **The art pipeline lives in `tools/`.** A visual bible JSON, prompt sets, chroma-key and full-body scripts, and an animation pipeline. A catalog site (`docs/index.html`) renders the content in layers: frame, portrait, then live text.
- **Manifest fields worth copying:** `min_game_version`, `affects_gameplay`, and the dependency on one community content library (BaseLib) rather than each mod using raw patching.

What it shows for Kingdom: a content mod is mostly **data plus art plus a generator**, built on one shared content library. A mod only drops to raw patching when the library can't express what it needs.

---

## 6. Patterns mapped to the mods Stephen wants

### 6.1 Loading model: name the deciding constraint

Each earlier system picked its loading model because of one hard fact about its platform:

| System | Deciding fact |
|---|---|
| ww | Go `plugin` does not work on Windows, so mods are compiled in. |
| PittAPI | GDScript loads from any path, so mods are drop-in folders. |
| Rimkit | The game loads DLLs from one package, so there is one package with one DLL per module. |

For Kingdom the facts are:
- Rust has no stable ABI between separately built DLLs.
- `kmp-loader` is already the single `version.dll` with its own il2cpp bindings.
- Content (new steeds, enemies, critters) is mostly data and pixel art layered onto existing game prefabs and behaviours.

So the choice is between three options. Compiled-in Rust modules, like ww's static list. Module DLLs behind a C ABI the loader defines. Or data-only content packs (manifest + data + sprites) read by one content mod.

The three do not exclude each other. One way to combine them: compiled-in for code mods, and folders for content packs. The constraint to check first is whether a content pack can be pure data with no code. That depends on how Kingdom's prefabs and behaviours can be cloned and re-skinned through il2cpp, which is a question for the ECO game-side research, not this page.

### 6.2 Manifest, resolver, statuses: copy ww nearly as is

Copy these from ww:
- the `mod.json` fields, plus sentou's `min_game_version` in the form of Kingdom's pinned build id;
- the never-fail resolver with per-mod statuses and failure passed on to dependents;
- `_fixtures/` with one folder per failure mode;
- a `mods --json` listing that runs nothing;
- the schema check run by a tool.

Add pitt's `mods.cfg`-style disable file in the mod home (`%LOCALAPPDATA%/kingdom-multiplayer`), so the game folder is never touched. Add Rimkit's "ids never renamed once shipped". Do not ship the `writes` / `Allow` placeholder pattern: either enforce a field or leave it out.

### 6.3 Contract per feature group (pitt), not one global switch

Kingdom's `crates/kmp-loader/data/contract.txt` has one `req` meaning "multiplayer is disabled if missing" (code). In an ecosystem, each mod or feature should own its contract group, so that after a game update only the affected mod reports `FAILED(contract: …)` or `ERR_UNAVAILABLE`, and the villager counter keeps working when a steed hook breaks. `tools/check_contract.py` already plays the part of pitt's offline `contract_check.py`.

### 6.4 Sync safety for content in N-player co-op

The three systems' sync-safety pieces line up:

| Piece | ww | pitt | Rimkit |
|---|---|---|---|
| Per-mod MP class | `client_required` / `host_only` / `local_only` | same | MODULE_MATRIX categories |
| Join gate | `mods_hash` | `mods_hash` + exact versions | MP fork file compare |
| Change path | commands with `Scope Local/Authority` | commands with `scope`, `remote`, `cheat`, `replicate` | `IMultiplayerSync.Run` classed PlayerCommand / SimEffect / LocalOnly |
| Static check | — | `fx_sink_lint.py` | `ilscan` + `[MpSafe]` |

What Kingdom should copy:
- **Every mod declares its MP class.**
  - New steeds, enemies and critters: `client_required`, so they count in `mods_hash`.
  - Villager counter: `local_only`, reads only.
  - Debug controls: `local_only` and `dev`.
  - Its world-changing commands must not run from a client in a session unless they go to the host as authority commands (pitt `remote: false` by default).
- **`mods_hash` in the kmp-net handshake.** Name the mods when a join is refused (ww's message). Decide up front whether a disabled `client_required` mod should block a join. It does in ww; that hurt for co-op.
- **Content mods change the world only through host-authoritative commands.** Spawning a modded enemy or giving a modded steed is a host command. Clients see the result through the game's own replication or through the mod's NetChannel. ww never defined `NetChannel`, so define it in Kingdom before the first content mod needs it.
- **A sync lint early.** Pitt's lesson: each gated or host-only hook hides feedback (sound, particles, UI) on clients unless something re-sends it. Keep the allowlist with reasons, and make stale entries fail.
- **Settings tagged sim or client from the start**, with sim settings set by the host for the session (Rimkit's after-the-fact pain, §4).
- **Module toggles locked during a session** (Rimkit's cross-cutting item 3).

### 6.5 Content and saves (new steeds, enemies, critters, DLC-scale)

This is the main risk for content mods. Pitt's rule:
- Never put mod content keys into the game's save structures, because the game drops unknown keys on load, so the next save loses them.
- Mod state goes in a sidecar per save slot, written atomically after the game's own save succeeds.
- The one exception is a registry the game stores by id and skips when an id is unknown, used with namespaced ids.

For Kingdom, check **before any content mod**:
- what the save writes for a mount, enemy or critter (a prefab id? a type name?);
- what load does with an unknown one: skip, crash, or fall back.

See WORLD-STATE.md for the save format. If load crashes on an unknown id, a content mod must save modded objects as their vanilla base plus a sidecar overlay, so that uninstalling the mod still leaves a loadable save.

Also copy:
- Rimkit's alias table for renamed types.
- ww's lesson that game-lifetime allocations must follow the game's own allocator rules: tail-allocated heap blocks for soft reset. The Kingdom version is any il2cpp object a mod creates that outlives a scene.
- pitt's stamp on cheat-touched saves.

### 6.6 Villager counter (HUD, read-only)

Pitt's HUD facade is the pattern. The loader owns one overlay layer, a mod gets `add_panel(id, …)`, quarantine removes the mod's panels, and the overlay works outside the world scene. The counter itself is a `local_only` mod that only reads state (pitt's state facade, ww's polled snapshot). Where the game emits a signal, use an event instead of polling: ww's 10 Hz polling missed short edges.

### 6.7 Config and keybinds

- Per-mod config file in the mod home, typed keys with defaults (pitt §6.10; ww `config.Mods[id].Settings`).
- Mod keybinds in our own file, never in the game's (Rewired) bindings file (pitt §6.9).
- Enable flags override the saved setting for one run (ww `--mods/--no-mod/--dev`). For Kingdom that means env or `kmp.toml` keys, which `config.rs` already parses.

### 6.8 Debug controls / MCP (direct precedent: Rimkit TestBridge + RwMcp)

**The in-game half already exists.** `ctl.rs` is loopback-only line JSON with a main-thread queue drained from the game's update hooks, and `ctl::register` adds commands (code). That is TestBridge's design.

What to copy:
- **The MCP server is a separate process** (RwMcp), not inside `version.dll`. It wraps `kmp-rig` (launch, kill, screenshots) and `ctl` (commands), exposes typed tools, and keeps raw `bridge(cmd,args)` as an escape hatch.
- **Arm only on an explicit flag or env.**
  - kmp already starts no listener without `KMP_CTL_PORT` or `ctl_port`.
  - RwMcp's `-rimkitbridge` is the same idea.
  - The debug mod should be `dev` (off unless dev mods are shown) and refuse to serve without a test profile, as `testmode.rs` already fails closed.
- **Logs and problems with a sequence number**, and a deduplicated `read_problems` so floods cannot hide the first error (RwMcp).
- **Fast state jumps.**
  - RwMcp's `new_game` re-enters a session in seconds without a restart.
  - ww's `wwdev stage-hop` and `auto-recapture` drive the game to a known state.
  - pitt's test isolation uses a scratch save path with saving locked.
  - The Kingdom version: seeded test profiles (`rig0` already holds a copy of the backup save) plus commands for "load profile X", "teleport monarch", "set day/time", "spawn wave" and "give coins".
- **Cheat tagging.** Commands that change the world are `cheat`. In a session they are host-only, and a save they touch gets a stamp.
- **Dev tools stay out of the player build** (ww `wwdev`). The debug mod is not in the default mod list of a release zip.
- Optional: hot reload. RwMcp swaps method bodies. For a Rust DLL the analogue is restarting the instance through the rig. Name that as the fast path and do not try to build a reload.

### 6.9 Repo, release and content pipeline

- **Content mods as data plus art from generators** (sentou-koubou). Hand-authored files are on a keep-list. The pixel-art pipeline goes under `tools/` with a style bible, and a catalog page shows the content.
- **Per-mod version and tag** (`<mod>/vX.Y.Z`), even when one release zip bundles them.
- **Before any public push:** the game-code overlap check, the AI disclosure, and no game assets (pitt; OWN-MODS §8). This matters more for content mods. The repo's CLAUDE.md art rule applies: reuse or recolour the game's own sprites **at runtime**, never commit or ship the game's art files, and any new pixel art must be our own, drawn at the game's pixel scale and palette.
- **One status source of truth** (STATUS.md). Don't leave design docs saying "not built".

---

## 7. What hurt, in one list

1. **The frame was built and then bypassed.** ww's enemy sync went straight into the multiplayer engine. Make the second and third mods real mods: the villager counter and debug controls are the right first tenants.
2. **Placeholders that never got enforced** (ww `writes`, `Allow`, `Features` with no attached Game). Ship fewer fields, all enforced.
3. **Runtime patches you can't undo** (pitt extensions, Rimkit "restart to toggle"). Quarantine stops handlers and commands, but patches stay until a restart. Say so in the status, and auto-disable for the next boot.
4. **Sync gaps found by players instead of a lint** (pitt 0.2.4). Put the lint in from the first host-only hook.
5. **Settings and toggles not synced** (Rimkit). Tag settings sim or client from the start.
6. **Exact-version lockstep on everything** (pitt). Every peer updates for any bump. Decide which versions must match exactly (protocol, `client_required` mods) and which may differ (loader patch level, `local_only` mods).
7. **Rebuild-and-recapture loops** (ww C/REL). Keep content changes in data and art where possible, so a change doesn't need a rebuild and a fresh test-state capture.
8. **Test instances writing to the player's real files** (RwMcp logs, ww scratch ISO path). kmp's isolation hashing is the right guard. Extend it to any file a mod writes.

## 8. Copy list (short)

1. **ww's manifest, resolver, statuses, `_fixtures` and `mods --json`**, plus pitt's disable file and `safe_fs` rule (writes only under the mod home).
2. **A Context bound to each mod, owning everything it registers:** commands and events under `mod.<id>.*`, log prefix, config, data dir, panels, keybinds.
3. **Commands as the only write path,** with pitt's flags (`scope`, `cheat`, `remote`, `replicate`) and results that may complete later.
4. **Contract groups per mod or feature** in `contract.txt`.
5. **An MP class in every manifest, `mods_hash` in the kmp-net handshake with named refusals, a sync lint with an allowlist, and settings tagged sim or client.**
6. **Pitt's save rule:** a sidecar per slot, nothing unknown in the game's save, cheat stamps.
7. **HUD overlay facade** (pitt) for the villager counter and any mod UI.
8. **Debug controls on `ctl`, with an MCP server outside the game process** (RwMcp shape): armed by flag, tied to a test profile, cheat-gated, and kept out of release builds.
9. **Content mods as data plus pixel art plus generators** with keep-lists (sentou-koubou), one shared content library inside the ecosystem, and per-mod tags.

## 9. Open questions these repos raise for Kingdom (not answered here)

- Can a new steed or enemy be a **data-only clone** of a vanilla prefab with a new sprite set and stats, or does each need code (behaviours, weapon logic for the chain-gun steed)? This decides between §6.1's options.
- **Save behaviour on unknown content:** does load skip it, crash, or fall back? This decides whether content must save as vanilla plus a sidecar (§6.5).
- **Replication of modded objects:** does the game's own replication carry a cloned prefab to clients by itself, or does every content mod need a NetChannel? This decides whether content mods are cheap or each one is pitt-shaped.
- **Which versions must match exactly** between peers: loader, protocol, and each `client_required` mod at an exact or a compatible version (§7 item 6).
