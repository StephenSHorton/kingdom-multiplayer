# Build diff: 27257709 -> 27314101

Steam updated Kingdom Two Crowns on 2026-12-11 from buildid 27257709 (game 2.5.2, BuildInfo revision 25953) to **27314101** (game 2.5.3, revision 25987). Both builds were dumped with the same toolchain (research/DUMP.md): old dump `dump-27257709/`, new dump `dump/` (both gitignored). Identifiers only; no game code here.

How it was compared: `python -I research/tools/build_diff.py dump-27257709 dump crates/kmp-loader/data/contract.txt`, plus by-hand checks noted below:
- `cpp2il-diffable-cs` (all 107 assemblies: signatures, field offsets, constant values) compared file by file, with compiler-generated numbering (`d__N`, `b__N`, `DisplayClassN`) masked;
- game method bodies (`cpp2il-isil-annotated`, 3 game assemblies) compared on the disassembly with addresses, RVAs, usym tags and line numbers masked;
- where a body looked changed, the il2cpp.usym function size and source line span were compared (same size and span in both builds = the listing changed, not the code).

## Verdict for the mod

**Nothing the mod touches changed.** The mod keeps working on 27314101 without code changes.

- **Contract:** `tools/check_contract.py` against the new dump: 212 ok, 0 warnings, 0 required missing (also 212/212 against the old dump).
- **Contract classes:** none of the 46 contract classes changed a field offset, a signature or a method body. The one hit, `Game.Awake`, only swaps the version string literals.
  - `build_diff.py` section 3 keys on the class's file name, so nested and namespaced classes were also checked by hand against the full change list below. None of them is in it.
- **NetworkBigBoss.NetworkProtocolVersion:** still **9**. Its `.cctor` stores the same constant in both builds.
- **NetworkMessageCodes:** the file is identical (same 33 codes, same values). The only constants that changed are `BuildInfo`'s and a new private `Troll.InactivityMaxTime`, so the static RPC codes are unchanged too.
- **CRPC registration order:** `BeginRegisteringRPCs` changed in one class only, `Troll`. Its `RegisterRPC` calls are the same, in the same order; only the offsets of the `_xxxRPCIndex` fields they write moved (+8). Function ids, which are assigned in registration order, are the same on both builds.
- **Player, Kingdom, Steed, Boat, wave spawners:** no field offset, signature or body changes in `Player`, `Kingdom`, `Steed`/`SteedSpawn`, `Boat`/`BoatSailPosition`, `EnemyManager`, the wave spawners, `NetworkPostbox`, `UNetRouter`, `SteamNetworkConnection`, `CRPC*`, `PositionSync`, `Pool`, `Wallet`, `DogSpawn`, `ProgramDirector`.
- **Field layouts:** `Troll` is the only class in all 107 assemblies whose instance field offsets moved. It gained `_inactivityTimer` (+0x254), and every field after it moved by 4 or 8 (alignment).
- **Exports:** the same 371 GameAssembly.dll exports by name (il2cpp C API intact).
- **Layout self-check RVAs:** these are for `known_builds.txt` only and are never used to hook.
  - `Player.Start` 0x1DDB610
  - `Player.Update` 0x1DE0610
  - `Game.Update` 0x1AEA7E0

## What actually changed (gameplay, all outside the mod's contract)

| Class | Change |
|---|---|
| `BuildInfo` | version 2.5.2 -> 2.5.3, revision 25953 -> 25987, hash constant changed. `Game.Awake` logs the new strings. |
| `IslandSaveData` | `UpdateSavedWithRevisions` / `ValidateSavedWithRevisions` use the new revision constant. Saves record the newer revision. |
| `Troll` | New inactivity despawn: `ResetInactivityTimer`, `DespawnForInactivity`, const `InactivityMaxTime = 90`, field `_inactivityTimer`. `Update`, the trigger handlers, `OnEnable`/`OnDisable` and the `Behaviour` coroutine changed with it. Compiler-generated coroutine/lambda names renumbered (`<Behaviour>d__113` -> `d__115` and similar; Haglet `Troll+_Behaviour_d__115_Server`). |
| `JavelinThrower` | New `ShouldGoForTool()`. `OnDisable` and a `Behaviour` lambda changed. Coroutine names renumbered (`_Attack_d__168_Server`, `_Shoot_d__164_Server`). |
| `Formations.GetUnits(ItemType, SteedType)` | A `List.Add` became `List.Insert(0, ...)`: one unit type now goes first in the formation list. |
| `SetCliffRightDuatGate.OnChangeState` | Body grew (0x88 -> 0x99 bytes, one more source line). |
| `Menu` (options/upsell panel coroutines), `Map._Open` ctor, `PlayfabAnalytics.SendEvent`, `ControlMapper`, `ScrollHandler.UnityFloatEvent` ctor, `WarriorPeasant.Behaviour`, `WorldEatingSerpentWeakPoint.Awake` | Small UI/analytics/AI changes or line shifts. Not used by the mod. |

What this means for the mod:
- **Troll inactivity despawn (wave scaling, M6).** Trolls are in `rules.rs` `REGULAR_TYPES`. A troll, including one of our scaled extra spawns, now despawns on its own after 90 s of inactivity. The host is the world authority, so the despawn goes out as a normal pool despawn.
  - Check this during the M6 re-proof: the "real spawn 20 -> 22" count must be read at the spawn, not 90 s later.
- **Save revision.** Profiles written on 27257709 carry the old revision. `ValidateSavedWithRevisions` runs on load; rig profiles from earlier runs may boot differently from fresh ones. Not a mod issue.

## Listing artifacts (not game changes)

These method bodies differ in the dump text, but in both builds the il2cpp.usym function has the same size and the same source line span. Cpp2IL ends a method's listing at the next method pointer it knows, and that cut-off moved. They are **not byte-verified**: the old GameAssembly.dll is gone (Steam replaced it).

| Method | Listing change | usym function |
|---|---|---|
| `CliffPortalState.UpdateState` | +198 lines at the end | 0x1A92 bytes, `CliffPortalState.cs` 404-546, in both builds |
| `SetMaskBreathSpawner.SpawnBreath` | +57 lines (`RegisterObject`, `CRPCStamp.Setup`) | 0x644 bytes, lines 58-73, in both builds |
| `UnitSlotSyncer.set_parentHeaderRef` | +617 lines (diffable-cs "Length" 73 -> 2070) | 0x49 bytes, in both builds |
| `WorldInfoMessage..ctor` | -562 lines (padding) | ctor unchanged |

**Finding from the `CliffPortalState` listing (old knowledge corrected).** The cliff-portal traversal code holds a third `Kingdom.GetCrownsLeft` call site, which the old dump's cut listing hid. The path:
- runs only with `HasWorldAuth`;
- in an MP challenge, checks `GetCrownsLeft() <= 1`; outside one, checks `GetNearestPlayerWithCrown`;
- then calls `Game.Lose` and changes the portal state.

RULES.md said "two callers, both in `HandleCrownLoss`"; that is corrected there. The M6 `GetCrownsLeft` postfix (`min(ours, vanilla)`) also feeds this path. It can only make the game lose earlier, which matches the any-crown rule. Not exercised live.

## Re-pin changes made

- `TARGET.md`: 27314101 with both sha256 values; 27257709 kept under History.
- `crates/kmp-loader/data/known_builds.txt`: added `build 27314101` (PE ts 6b1bd178, image size d9b6000, both sha256) and its three `rva` lines; 27257709 kept.
- `kmp-rig` and `tools/rig/run-game.ps1` accept any GameAssembly.dll sha256 listed in `known_builds.txt`, instead of one hard-coded TARGET sha. A future pin is one `build` line plus `rva` lines (and a rebuilt rig).
- Loader policy for unknown builds (README "Game updates"):
  - The contract decides. Every required entry resolves: co-op runs, with a `build gate: UNKNOWN build ... co-op stays ON` warning. Any required entry missing: no seam, no host/join, no self-test tick hooks, so the game runs as vanilla.
  - The hash gate no longer claims "multiplayer disabled" on an unknown build. It never enforced that.
  - host/join refuse to start until the build hash exists, so two different builds can never pair on a placeholder hash.
