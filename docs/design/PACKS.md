# PACKS: the content pack schema (ECOSYSTEM step 3b)

Status: schema, validator and sheet template built 2026-12-11; read in the game by the `content` mod since 3c (single player) and in co-op sessions since 2026-12-12 (sections 8 and 9). Built from ECOSYSTEM.md §2.4-2.7 and §4 (mods 3-4), SPRITE-STUDIO.md §2.4-2.6 and §8.1, DECISIONS-2026-12-11.md items 19-25, and the dump facts in `research/STEED-PREFABS.md` (step 3a).

Tools:
- `python -I tools/validate_packs.py [PACK_DIR ...] [--strict] [--json]` checks every folder under `packs/` when given none. `--self-test` runs its fixture suite.
- `python -I tools/gen_steed_sheet.py INPUT.toml -o OUT.png` writes an empty frame-sheet template (section 5). `--self-test` runs its checks.

Both are single-file, standard-library Python, safe under `python -I`.

**How these relate to Mint.** SPRITE-STUDIO §5 and §11 plan one Rust implementation (`kmp-mint` S6 critics, S5 spec skeleton, S8 export) and drop the Python names. These two tools are the **schema-level gate** that exists before Mint does. They define and enforce the file shapes, ids, references, timing and fire-rate rule that Mint must read and write. They are not the pixel critics: palette, near-copy hashes, `body_map` coverage, feet row and the 1x size budget need the catalog and stay Mint's job. When Mint's S6/S8 land, they must accept every pack this validator accepts and refuse every fixture in its self-test, or this document changes first.

---

## 1. Layout

Two forms of the same pack:

| Form | Where | Holds |
|---|---|---|
| **Source** (in git) | `packs/<id>/` | `mod.toml`, `content/*.toml`, `src/*.toml` (Mint spec sources, our own art as text). No PNGs (decision 22; `.gitignore` has `packs/**/*.png` and `packs/**/sprites/`) |
| **Exported / installed** | `%LOCALAPPDATA%/kingdom-multiplayer/packs/<id>/` | the same files plus `sprites/*.png`, rendered by `tools/render_packs.py` (with `tools/art/gen_art.py`) when a release is built; Mint's `pack_export` (S8) later |

- **In a release:** every folder under `packs/` goes into the zip. `render_packs.py` copies the text files byte for byte, draws each sheet twice in two processes and refuses a sheet that differs, then runs `validate_packs.py --strict`; `check_release.py` draws every sheet again from the spec inside the zip and refuses a missing, stale or extra PNG. The bytes of a sheet depend on the Pillow build that wrote it, so two PCs may build zips with different pack hashes; every copy of one zip has the same.
- **Installing:** `tools/install.ps1` puts each pack into `<mod home>/packs/<id>/` and records every file with its sha256. An update replaces a pack whole, so no old file is left in it. A pack folder that was there before, or that the player changed, is never written, replaced or deleted.
- Only `mod.toml`, `content/`, `src/`, `sprites/` and an optional `README.md` may sit at the top level.
- `content/` holds one `.toml` file per entry, and the file name equals the entry's `key`.
- `src/` holds only `.toml` specs, each named by its `[asset] id`.
- The validator checks PNGs only when `sprites/` exists. Each must be named `<asset id>.png` after a spec some content entry uses; any other PNG there is an error.

## 2. The TOML subset

Packs are read in game by our own parser (`crates/kmp-loader/src/config.rs`), not a full TOML library, so packs use only what it reads:
- `[section]` headers, dotted names allowed (`[sequence.fire]`); one `key = value` per line; bare keys only;
- double-quoted strings with no backslash escapes; decimal integers (`_` allowed); floats written with a `.` and finite (no `1e3`, `inf`, `nan`, hex or octal); `true` / `false`;
- arrays on one line. In `mod.toml` and `content/` arrays may hold strings only. In `src/` (read by Mint, ours too) they may also hold integers (points, sizes, key ticks).

The validator refuses all of the following: `[[array of tables]]`, inline tables, multi-line strings or arrays, single-quoted strings, dotted keys, and dates.

This departs from SPRITE-STUDIO's sketches, which use `[[emit]]` and inline tables. Here repeated things are named sections (`[emit.muzzle_l]`, `[sequence.fire]`), and motion references are strings (`"clip:bomb_ready@loop"`). Before 3c the loader parser needs one addition for `src/`-derived data it reads at runtime: integer arrays.

## 3. `mod.toml`

Top-level keys, only the ECOSYSTEM §2.7 set, all enforced:

| Key | Type | Rule |
|---|---|---|
| `id` | string | `[a-z][a-z0-9_-]*`, at most 48 characters; equals the pack folder name |
| `name` | string | shown to players |
| `version` | string | `MAJOR.MINOR.PATCH` |
| `api` | int | pack API version; `1` |
| `kind` | string | `"data"` for a pack (code mods are compiled in, ECOSYSTEM 2.1) |
| `multiplayer` | string | `client_required`, `host_only` or `local_only` (there is no `client_only`) |
| `dev` | bool | optional |
| `affects_gameplay` | bool | optional |
| `[dependencies]` | table | optional; `<mod id> = ">=X.Y.Z"` or `"=X.Y.Z"` |
| `provides`, `contract`, `hooks_replace` | | code mods only; refused in a data pack |

Any other key is an error (ECOSYSTEM 2.2 "fewer fields, all enforced").

## 4. Content entries (`content/<key>.toml`)

Every entry starts with:

| `[entry]` | Rule |
|---|---|
| `key` | `[a-z][a-z0-9_]*`; unique in the pack; equals the file name |
| `type` | `steed` or `projectile`. `critter`, `enemy`, `effect` and `building` are refused until mods 5-7 add them |
| `name` | string |

**Ids are never written in a pack.** `SteedType` values, fixed net ids, pool `syncID`s and prefab paths are derived on every peer from the sorted (mod id, content key) list (ECOSYSTEM 2.5.3), `client_required` packs first, so a host's own `host_only` / `local_only` packs never move the ids a session shares. The validator refuses keys such as `steed_type`, `net_id`, `sync_id`, `pool_id`, `prefab_path` anywhere in a pack.

### 4.1 `type = "steed"`

| Table | Key | Rule |
|---|---|---|
| `[base]` | `prefab` | the clone source, whose component set the clone keeps (ECOSYSTEM 2.5.1): a `SteedType` name (STEED-PREFABS §1), or `"probe:spit_ability"` while a live probe still has to pick a prefab that carries `SpitSteedAbility`. The probe value is a warning, and an error under `--strict` (an export must resolve it) |
| `[look]` | `body` | the `SteedType` whose vanilla frames show on screen (decision 19: `P1Warhorse`, recoloured by the game). It may differ from `prefab` only once the runtime frame remap exists; the 3c loader skips such an entry ("frame remap is not built") |
| | `coat_color`, `mane_color`, `coat_color2` | optional body recolour, `"#rrggbb"` in lower case: written into the clone's `Steed` fields of the same name before `Awake`, which hands them to the renderer's channels B, A and C. On the warhorse, `mane_color` (A) paints the caparison and `coat_color` (B) the coat, legs, tail and mane; C shows nothing (STEED-PREFABS §9). Take values from the game's own steed colours (the list in STEED-PREFABS §9) |
| | `recolor_to_coat_of_arms` | optional bool: whether the game paints channel A in the kingdom's coat of arms (the vanilla warhorse: true). Set false to keep `mane_color` |
| | `weapon_layer` | optional; `src/<asset>.toml`, a spec with `kind = "weapon_layer"` |
| | `mount` | with a weapon layer: `rider_offset_anchor` or `passenger`; must match the spec's `[asset] mount` |
| | `weapon_recolour` | with a weapon layer: must be `"off"` until the `_RecolorA/B/C` key rule is decoded (decision 24; 3a could not decode it from code) |
| `[stats]` | float fields | **multipliers** of the base prefab's own value, in (0, 10]: `walk_speed`, `run_speed`, `forest_speed_multiplier`, `walk_stamina_rate`, `run_stamina_rate`, `glide_stamina_rate`, `stand_stamina_rate`, `reserve_stamina`, `rearing_duration`, `rearing_cooldown`, `eat_duration`, `well_fed_duration`, `tired_duration`, `wander_range` (the `Steed` fields of the same name in camelCase, STEED-PREFABS §4) |
| | bool fields | set directly: `can_eat`, `only_eats_at_night`, `attracts_deer` |
| `[power]` | `power_weight` | number >= 0; the steed's `P_steed` term in DIFFICULTY.md §3 |
| `[ability]` | `kind` | optional table; a first-party ability kind, `mounted_gun` only for now |

Multipliers are used because the base values live in prefab data the dump does not hold; a multiplier stays right on whatever base the probe picks.

**`[ability] kind = "mounted_gun"`** (ECOSYSTEM mod 4):

| Key | Rule |
|---|---|
| `weapon` | `chain_gun`, `artillery` or `missile_rack`; fixes the sequences the weapon layer must have (section 6) |
| `projectile` | content key of a `projectile` entry in the same pack |
| `fire_rate` | rounds per second, > 0, at most 60. **Must equal the emit keys per second of the weapon layer's fire sequence** (decision 25), checked as exact fractions: emits x `tick_hz` / `length_ticks` (a float is read by its decimal spelling, so `10.0` equals `10` and `9.99` does not). A rate with no finite decimal form (20/3 per second) can never pass: pick sequence timing whose rate is a terminating decimal. A one-shot fire sequence is not cross-checked (a warning) |
| `range_px` | whole game px (32 per unit), 1..2048 |
| `overheat_after_s`, `cool_s` | chain gun: seconds of continuous fire before overheat, then seconds in overheat before `spin_down`; > 0, at most 600 |
| `reload_s`, `splash_px` | reserved for artillery and missiles; read when those weapons are built |

Spin-up and spin-down time are not numbers here: they are the lengths of the `spin_up` and `spin_down` sequences, so art and behaviour cannot disagree.

### 4.2 `type = "projectile"`

| Table | Key | Rule |
|---|---|---|
| `[base]` | `prefab` | `arrow` (one rotated sprite, 8x4 class) or `fire_arrow` (own 4-key loop) (SPRITES.md §4) |
| `[look]` | `sprite` | `src/<asset>.toml` with `kind = "projectile"` (first sequence = flight loop, drawn facing +x and mirrored, never rotated) |
| | `impact` | optional; `src/<asset>.toml` with `kind = "effect"`, played once where a round lands |
| `[stats]` | `hit_damage` | whole number, 0..1000 |
| | `perfect_damage_multiplier` | whole number >= 0; accepted but without effect: a mounted gun never fires the game's perfect shots |
| | `speed_px` | whole game px per second, 32..2048 (default 512); rounds fly flat, without gravity |
| | `can_bounce` | bool |

## 5. Frame map and sheet template

A **frame map** says how many drawings each state needs and on what canvas:
- for a vanilla body it is a `[frame_map]` file: `canvas = [w, h]`, `pivot = [x, y]` and `[frame_map.rows]` with `state = drawings`. `tools/frame_maps/warhorse.toml` holds the warhorse census numbers (idle 15, walk 8, eat 14, gallop 12, rearing 13 on 64x64, pivot 32,0);
- for our own asset it is the spec itself: one row per `[sequence.<state>]`, one cell per key, canvas and pivot from `[asset]`.

`gen_steed_sheet.py` turns either into an empty template PNG:
- rows in file order; each cell is the canvas size and transparent;
- a 1 px opaque grey gutter around every cell; slots past a row's count are filled with gutter;
- one magenta pixel on each cell's pivot (+y up from the cell's bottom-left).

The size is `cols x (w + 1) + 1` by `rows x (h + 1) + 1`, and the same input gives the same bytes. The template is a guide and is never committed or shipped. In an exported pack, a `sprites/<asset>.png` sheet must have exactly the size its spec's frame map gives; the validator checks that, plus 8-bit RGBA, non-interlaced, and binary alpha (no anti-aliasing).

SPRITE-STUDIO S5 later replaces this template with a spec skeleton from the donor (key times, anchors, targets). The frame-map shape stays the input both read.

## 6. Mint spec sources (`src/<asset>.toml`): the part the validator checks

Mint (S7) owns the full spec: parts, variants, palette, patches, rig and review. The validator checks only what is decidable without art, and lets Mint's own tables (`parts`, `palette`, `targets`, `patches`, `rig`, `body_map`, `review`) through unchecked.

| Table | Key | Rule |
|---|---|---|
| `[asset]` | `id` | equals the file name |
| | `kind` | `weapon_layer`, `projectile`, `effect`, `body`; must match what the entry expects |
| | `ppu` | `32` only (CLAUDE.md pixel scale) |
| | `canvas` | `[w, h]`, positive, at most 256 |
| | `pivot` | `[x, y]` inside the canvas; game px, +x forward, +y up from the bottom-left (SPRITE-STUDIO 2.5) |
| | `mount` | weapon layer: `rider_offset_anchor` or `passenger` |
| | `donor` | name of the vanilla sprite or prefab measured for targets; without it `[references]` is required |
| `[references]` | `scale`, `colour`, `motion` | each a non-empty string array (SPRITE-STUDIO 2.4). Motion entries are `code:<name>[@role]` or `clip:<name>[@role]` |
| `[runtime]` | `recolour` | `"off"` only, until the key rule is decoded (decision 24) |
| any | `filter`, `filter_mode`, `mipmaps` | refused: sprites are always point-filtered with no mipmaps |
| `[sequence.<state>]` | `loop` | bool |
| | `tick_hz` | a game frame rate: 4, 6, 8, 10, 12, 15, 30 or 60 (key intervals are whole multiples of the game's frame times) |
| | `length_ticks` | > 0; the sequence lasts `length_ticks / tick_hz` s |
| | `keys` | whole ticks, starting at 0, strictly increasing, all before `length_ticks` |
| | `emit` | one name per key (`""` = none); each a defined `[emit.<name>]` |
| `[emit.<name>]` | `role` | `muzzle`, `exhaust`, `shell`, `vent`, `flash` |
| | `part`, `at`, `dir` | part name; `at` whole layer px from the part's pivot; `dir` whole numbers, not (0, 0) |

**Per weapon** (SPRITE-STUDIO 2.5), required sequences with loop flags, and the emit role of the fire keys:

| Weapon | Sequences | Fire sequence: role |
|---|---|---|
| `chain_gun` | `rest` L, `spin_up` 1, `fire` L, `spin_down` 1, `overheat` L | `fire`: `muzzle`, alternating between exactly two points (`muzzle_l`, `muzzle_r`) |
| `artillery` | `rest` L, `brace` 1, `fire` 1, `reload` 1 | `fire`: `shell` |
| `missile_rack` | `rest` L, `rack_raise` 1, `launch` 1, `rack_lower` 1, `reload` 1 | `launch`: `exhaust` |

Mod 4 (`gun.rs`) turns the emit point into a world position: the layer object's position plus the point's offset from the pivot, mirrored by the steed's facing, handed to the game's `ArrowAttack.FireArrowInternal(source, position, perfect, force)`. The public entry points could not take it: the dump shows that `ArrowAttack.FireArrow` takes its origin from the `source` GameObject's position plus the asset's `_arrowOriginOffset`, mirrored toward the target, and that `SpitSteedAbility.SpawnSpit(Transform)` spawns at the Transform it is given (the ability's own, from `OnSpitEnd`) plus `_spitOffset` (STEED-PREFABS §5-6). Neither component keeps a fire-origin Transform field; the emit point is passed in as the `source` object or the `SpawnSpit` argument.

## 7. The example pack: `packs/steeds-extra/`

A placeholder, filled in for the chain-gun steed with numbers only and no art:
- `mod.toml`: `client_required`, depends on `content >=0.1.0`.
- `content/grey_warhorse.toml`: steed, the 3c proof: base and body `P1Warhorse`, `coat_color` #979cab (the regular horse's coat), `mane_color` #a11717 (the Norselands reindeer's mane) on the caparison, `recolor_to_coat_of_arms = false`, three stat multipliers, `power_weight = 3`. No art.
- `content/chaingun.toml`: steed; `[base] prefab = "P1Warhorse"` (resolved by the 3c probe: no warhorse carries `SpitSteedAbility`, so mod 4 fires from its own code); `[look] body = "P1Warhorse"` with the weapon layer on the rider anchor, recolour off; speed and stamina multipliers; `power_weight = 8`; `mounted_gun` chain gun, `fire_rate = 10`, `range_px = 192`, overheat after 4 s, cool 2.5 s. All placeholder numbers, not balanced.
- `content/chaingun_bullet.toml`: projectile from `arrow`, `hit_damage = 1`, `speed_px = 512`, impact `src/chaingun_impact.toml`.
- `src/chaingun_weapon.toml`: weapon layer canvas 32x32, pivot (8, 0) (the gun stands 16 px up on the withers; the rider anchor is at the feet), `sorting = "front_rider"`, with `[parts.*]` and `[rig.*]` tables that `tools/art/gen_art.py` draws. References are the hammer and bow gallop items for scale, catapult, bomb and barrel for colour, and ballista, bomb, coin and flicker loops for motion. The five chain-gun sequences: `fire` is 4 keys over 6 ticks at 30 Hz, emitting `muzzle_l` and `muzzle_r` once each, so 2 rounds per 0.2 s = 10 per second, matching `fire_rate`. Emit points are `muzzle_l`, `muzzle_r` and `vent`.
- `src/chaingun_bullet.toml`: projectile 8x4, pivot (4, 2), donor `arrow`: a brass slug with a two-drawing tracer flicker.
- `src/chaingun_impact.toml`: effect 8x8, pivot (4, 4), three drawings at 10 Hz.

`python -I tools/validate_packs.py --strict` passes it with no warnings. The sheets `sprites/chaingun_{weapon,bullet,impact}.png` are generated locally (`python -I tools/art/gen_art.py packs/steeds-extra/src/<asset>.toml` for each, gitignored; decision 22). Without the weapon sheet the loader skips `chaingun`; with it but without the bullet or impact sheet it loads **look only** (`content.packs` `note` says why); with all three it fires (mod 4, `gun.rs`; in co-op section 11). A `mounted_gun` needs `[base] prefab` `P1Warhorse` or `P2Warhorse`: the trigger is the warhorses' own ability. Ids come from the sorted keys, so with the sheet `chaingun` takes SteedType 100 and `grey_warhorse` 101 (the sidecar stores names, not numbers).

## 8. The host sends its packs to joiners (built 2026-12-12)

Stephen 2026-12-12 (ECOSYSTEM §5 Q3): a joiner gets the host's `client_required` packs for the session. Data only, never code. Code: `crates/kmp-loader/src/packfiles.rs` (the file rules and the bundle), `packnet.rs` (the sync), `content.rs` (`read_pack_files`, `offers`, `set_session`).

**One set of rules for packs on disk and packs off the wire** (`packfiles.rs`, applied when the loader reads an installed pack at boot and when a joiner receives one):
- only the section 1 layout: `mod.toml`, `README.md`, `content/<name>.toml`, `src/<name>.toml`, `sprites/<name>.png`; names `[a-z0-9][a-z0-9_-]*` of at most 64 characters and never a Windows device name (`con`, `nul`, `com1`, ...); any other file, folder, link or path (`../`, `\`, a drive) makes the pack invalid, it is not skipped;
- text files UTF-8 without control characters; PNGs 8-bit RGBA, not interlaced, at most 4096 px a side (the header is checked; the pixel critics stay Mint's);
- at most 256 files, 1 MiB per file, 4 MiB per pack; a joiner downloads at most 16 MiB per session;
- `mod.toml`: `id` = folder, `kind = "data"`, `version` MAJOR.MINOR.PATCH and `multiplayer` one of the three values are now enforced by the loader too.

**The bundle and the content hash.** A pack's files, sorted by path, as `"KPK1" | count u16 | (path_len u8 | path | len u32 | bytes)*`. Its sha256 is the pack's content hash, the same on every PC for the same bytes (a CRLF checkout differs from an LF one and is simply downloaded). The loader reads each pack once into memory, parses it from those bytes and keeps the bundle, so what a host offers is exactly what it loaded.

**The sync** (after the kmp WELCOME, before the game join, on the mod channel with the reserved id `core:packs`):
1. The host sends `OFFER` to every joiner: (id, version, hash, size) of each `client_required` pack it runs, also when there are none. `host_only` and `local_only` packs are never offered or compared.
2. The joiner compares with its own installed `client_required` packs. Refused (`FAIL`, then the host kicks with `ModsMismatch`): a pack of its own the host does not run ("You have: steeds-extra pack"), `content` turned off while the host runs packs ("Host has: content"), a pack over 4 MiB or a set over 16 MiB. Same id and hash: its own copy is used. Anything else (missing, other version, other bytes) is requested.
3. The host sends 32 KiB chunks, at most 4 unacknowledged.
4. The joiner refuses more bytes than offered as they arrive, checks the sha256, decodes and checks the bundle under the rules above, writes it to `<mod home>/session-packs/<id>/` (outside every folder the loader reads packs from, never over the player's own packs; the folder is emptied when the next session first stores a pack), reads that folder back under the installed-pack rules, compares the hash again and parses it with the loader's own pack reader. Then `DONE` with (id, hash) of every pack it now runs.
   Before anything is requested, the offer itself is checked: an id that could not name a pack folder (the file-name rule, at most 48 characters), a version that is not MAJOR.MINOR.PATCH, or an id offered twice ends the sync with `FAIL`. A received pack whose `mod.toml` is not `multiplayer = "client_required"` is refused. A joiner whose sync has not ended 135 s after the welcome (after the host's own 120 s) leaves the session.
5. The host compares `DONE` with its offer. Equal: `OK`, and only then does the joiner enter the game's lobby and the host send OP_GO and accept its `STEAM_CONNECT`. Different, a `FAIL`, a malformed message, a second request for a pack it already sent that joiner, or no `DONE` within 120 s: kicked with `ModsMismatch`, the diff naming packs as `<id> pack`; the joiner sees the usual "Can't join: mods differ ..." dialog and the host keeps the refusal in `mods.net.refused`.

`content` itself is no longer in the code-mods list (it is on whenever it is enabled, with or without packs, so a joiner can receive packs); the pack set is the check for it.

**In use for the session.** The received (or matched) packs are parsed, entries whose weapon-layer sheet is missing or bad are skipped exactly as on the host, and they get ids from the host's set (`content.packs` `session_packs`, `status.coop.packs`). Right after `DONE` they become the joiner's active set: base types resolved, weapon layers loaded, hooks installed if they were not yet. Section 9 says how the steeds work; when the session ends the installed packs are the active set again.

**Test knobs.** `kmp-rig launch --packs <i>:<pack folder>` copies a pack into one instance's `home/packs` before it boots. ctl `content.pack_tamper {mode}` (test profile only; for joiners from then on, also in a running host session): `flip` (one byte flipped on the wire), `oversize` (a 5 MiB file added, offer consistent), `badfile` (`evil.dll` added), `escape` (`../evil.toml` added).

## 9. Pack steeds in co-op (built 2026-12-12)

Code: `crates/kmp-loader/src/steeds.rs`, with the active set, templates and hooks in `content.rs`, per-steed weapon layers in `layer.rs`.

- **Who may have one.** Alone: every loaded entry. A host already on a steed of a `host_only` / `local_only` pack keeps it on its own screen; the others see its base (or the game's stand-in where the biome lacks it). In a kmp session: entries of `client_required` packs only, because every peer has those. In the game's own Steam co-op without a kmp session: none, the base steed is used.
- **One table, from the host.** The host publishes per player slot what that monarch rides in its game: the steed's `pack/key` name (or the vanilla type), and its net id. MOD_RELIABLE, id `content`, sent whenever it changes or a peer joins. Numbers of pack types never travel in it.
- **Clients follow it.** A monarch here that rides something else (its own, the host's, or a puppet) gets a new steed made from the pack's template, registered under the host's net id, mounted with the game's own `Player.Ride`. A steed never seen here is made at once; if the host's steed already exists here the mismatch must last 0.4 s first, because then the game's own message may still be on its way. Vanilla steeds are left to the game unless the host changed that slot's steed in this session, or a pack steed shows in its place.
- **Clones.** P3+ on the host (Pk) and puppets on clients start on a copy of their source's steed. That steed is taken away before the mount (the game's dismount throws on it), and a new Pk copied from a P2 on a pack steed starts on the default horse.
- **Steeds nobody rides.** When a player pays for another steed, the pack steed stays in the world as a vanilla one does. The game syncs it itself, also to a late joiner (the name marker makes it the pack steed there). The host lists them too, and a client that lacks one for 4 s makes it. A steed under a monarch nobody plays now (player 2 after leaving) is hidden with it and not listed.
- **Net ids.** 100 + index * 12 + slot of the rider. A steed keeps its id when someone else mounts it; a taken id falls to the first free one of its twelve.
- **Leave and rejoin.** P2's steed stays on the host as in the base game. A P3+ player's pack steed is remembered by player name until the session ends and given back on a rejoin, in any slot.
- **Saves.** The host's sidecar also records player 2's pack steed (P3+ have no campaign record). A change waits for the game's next save, also when player 2 leaves before it. Two players on steeds of one base share that base's single campaign record; the sidecar settles who rode what on the next load.
- **Weapon layer.** Drawn on every player's steed, on every screen. `content.layer` drives the local monarch's; a gun at work drives its rider's, on every screen (section 11).
- **Loading screen.** Riders show their pack steed (its template goes in as the game's override steed) once this game has the host's table, which wins over the campaign's steed type. The weapon layer is not drawn there.
- ctl: `debug.grant_steed {type, slot}` on the host; `content.packs` `co_op` (steeds as shown here, the host's table, swaps, errors).

## 10. Open
- ~~Co-op activation of a session pack~~: built, section 9. Not covered there: P3+ swapping steeds by paying (open for vanilla steeds too), and island travel with more than two players (open for the whole mod).
- ~~Which prefab the chain gun clones~~: resolved by the 3c probe (STEED-PREFABS §9): the warhorse carries `BuffUnitsSteedAbility`, not spit, so the chain gun clones `P1Warhorse` and mod 4 fires from its own code. Cloning a spit steed with warhorse frames would need the frame remap (SPRITE-STUDIO §8).
- ~~**Loader parser.** It needs integer arrays~~: one-line all-integer arrays parse to `Value::Ints` (config.rs); the loader reads weapon-layer specs at runtime (`layer.rs`: kind, ppu, canvas, pivot, mount, sorting, sequences in file order) and the sheet with its own PNG decoder (`png.rs`).
- **Weapon layer gaps:** only ridden steeds get the layer (a roaming mod steed shows none); `content.layer` drives the local monarch's only, and only while the gun rests; `body_map` (per-frame offsets) is not built, so the layer follows the anchor only.
- **The recolour key rule** (`_RecolorA/B/C`): which `Steed` colour paints which body part is known live (STEED-PREFABS §9) and packs use it through `[look] coat_color` and friends. Which texel value selects a channel inside the shader is not decoded, so weapon-layer recolour stays `"off"`.
- **Mint takes over.** When `kmp-mint` S6/S8 exist they implement this schema in Rust; these Python tools then become thin wrappers or are retired, with their self-test fixtures moved into Mint's tests.

## 11. The gun in co-op (built 2026-12-12)

Code: `crates/kmp-loader/src/gun.rs` (`Word`, `Follower`, `tick`), `layer.rs` (`drive`, per steed). Any rider's gun fires, the host's, player 2's or a later one's, and everyone sees it.

**Where damage is made.** On the host, by the host's own rounds. The game does the same for its client's attacks. In the dump:
- `Damageable.ReceiveDamage` and `Arrow.HitObject` return at once without world authority, so nothing a client's own objects touch is ever hurt.
- The steed attacks of a remote rider run on the host's copy of that rider: `SteedAbility.ManualAttack` sends the attack animation (`Steed.PassthroughAnimationSend`), its animation event runs the attack on every copy, and only the host's counts. A spit steed's client sends "spit now" (`SendOnSpitEnd`) and the host makes the spit; `JumpAttackSteedAbility.SendAttack` is the same.

So a client never reports a hit. A hit report would need one message per round, the host would have to believe it, and a round that hit a greed the host had already moved or killed would still count. With host-made rounds the hit test and the damage are one thing, in the one place where the greed is real; it lands once per round that hits, whoever rides. The cost: what a client sees hit and what the host hits can differ by a round at the edge (the two copies of a walking greed are a little apart).

**The words.** The rider's game runs the gun (`Machine`: key, heat, overheat) and reacts to the key in the same frame. It tells the others on MOD_RELIABLE, id `content`, first byte `G` (a steed table starts with its version, 1): 14 bytes `['G', 1, slot, kind, burst u16, ms f64]`.
| Word | When |
|---|---|
| at work, spinning up (kind 0), `ms` into it | the burst begins |
| at work, spinning up or firing (0, 1), `ms` into it | every 500 ms of the burst |
| over (2), or over and overheated (3), after `ms` of fire in all | the burst ends, for any reason |

A client's words go to the host, which fills in the slot from the sender and passes them to every client. A burst of 4 s is about 10 messages of the rider, for 40 rounds.

**The followers.** Every other copy, the host's included, plays the burst with the same phases on its own game clock (`Follower`) and makes the same rounds from the rider's weapon layer there: same emit keys, aimed at the nearest greed ahead as that copy sees it. It starts 100 ms after the first word came, so the last word, on the same road, is there before it gets that far, and it fires for exactly the `ms` the rider did: the same number of rounds on every copy.
- **Joining in mid-burst:** the newcomer picks the burst up at the next word, at the rider's place in it, without playing what it missed.
- **Rider gone, dismounted or on another steed:** the rider's game ends the burst with its last word; the other copies also drop it at once when that slot has no monarch or another steed. Rounds in the air fly on.
- **A lost last word:** a follower stops 1.5 s of fire after the last word it heard, and never fires longer than the gun's own `overheat_after_s`. If the rider is heard again it goes on where it stopped.
- **A long hitch on one copy:** words wait in order; a burst is played out before the next one begins.

**A client's rounds are a picture.** They are the same arrow clones from the same kind of own, unsynced pool (the shot sound comes with them), but the game leaves their hit test to the host. The loader ends them where a contact stopped them or their way meets the box of a living greed or an intact wall, and draws the impact there.

**Nothing reaches the game's network.** The pool has `sync` off, so spawning and despawning send nothing and no net id is taken. One thing had to be held back: with a client in the session the host's `ArrowAttack.FireArrowInternal` and `Arrow.HitObject` also call the arrow's `NetworkSoftSimulator.SendVelocity` / `SendStop`. Our rounds have no network header, so that call would throw, in `HitObject` before the round is marked as hit: it would hurt again at its next contact. Both are hooked: a soft simulator without a header sends nothing (`content.gun` `round_messages_kept_back` counts them).

**Coinfall.** Every round, also one made for another rider, is made with `gun::MAKING_ROUND` set, so `h_arrow` leaves it alone: writs that boost arrows never boost the gun, whoever rides.

**Which guns.** In a session only guns of `client_required` packs fire (every copy has their art and numbers). A host on a steed of its own `host_only` pack keeps the look, and its gun rests. In the game's own Steam co-op without a kmp session no pack steed is used.

ctl `content.gun` on any copy: the local gun as before, plus `others` (per slot: phase, burst, rounds made here), `words_out`, `words_in`.
