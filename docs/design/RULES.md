# Co-op rules and difficulty (M6)

Code: `crates/kmp-loader/src/rules.rs`. Plan: [N-PLAYER.md](N-PLAYER.md) §3.5, §4 and §5. This file records what was built, the choices made, and what was proven live.

## When the rules act

Every rule is decided **on the host**. It acts only while this instance is a kmp host with at least one caught-up client (a "session"). Before the first client catches up, in solo play and with the seam hooks off (normal launches, `coop_hooks = false`), every hook calls the game unchanged.

Hooks are installed with the M3 seam hooks at `post_init` (before game code runs), are resolved by name, and each has one native body (usym check: `Kingdom.GetCrownsLeft`, `BoatSailPosition.CanPay`, `EnemyManager.AddEnemies`, `EnemyManager.GetEnemies(5)`, `DogSpawn.OnTriggerEnter2D`). A hook that fails to install leaves its rule off and logs an error; the others still work. Every hook body runs in `catch_unwind` and falls back to the game's own answer.

## Config (`kmp.toml`, host side)

```toml
[rules]
any_crown_loss = true
all_aboard = true
extras_host_only = true

[difficulty]
enabled = true
baseline_players = 2
wave_per_extra_player = 0.25
boss_per_extra_player = 0.15
stealer_per_extra_player = 0.0
max_multiplier = 2.0
```

- The config parser now reads floats (`0.25`). A value out of range (per-player factor outside 0..5, `max_multiplier` outside 1..10, `baseline_players` outside 1..64) is ignored with a warning, and the default stays.
- The ctl command `rules {set:{...}}` changes these at runtime (tests).
- Not built, so there is no key for them: spawn interval (`Wave.SpawnDuration` is a shared asset field), coin or income scaling, a separate blood-moon factor. Red-moon waves are built by the same `GetEnemies`, so they get the same per-category factor.

## 1. Lose when any crown is lost

The game decides a crown loss in `Enemy.HandleCrownLoss(Damageable, Crown, IUnitController)`. It runs when a foe carries a crown off. It loses when:
- not in an MP challenge and `Kingdom.GetCrownsLeft() == 0`;
- in an MP challenge and `GetCrownsLeft() <= 1`;
- or P2 is not active and P1 has no crown.

It then picks the outcome (cave loss, `LossReload` with a Greed queen, or `Game.Lose`), and the game broadcasts the loss to clients.

**Clients (gaps pass, proven live):** vanilla `Game.SendLoseToClient` (static RPC 1051, called from `Game+<_Run>d__124.MoveNext`) reaches only one caught-up client, and in some losses is not sent at all. The host sends kmp control op `OP_LOSE` to every caught-up peer together with the game's RPC, or 5 s after `Game.Lose` when the game sent none; each client runs `Game.Recv_ClientsideLose` once (HasLost dedupe). Counters in `rules`: lose_op_sent, lose_op_received, lose_deduped.

`GetCrownsLeft` has two callers in `HandleCrownLoss`. (Correction from the 27314101 re-dump, docs/design/BUILD-DIFF-27314101.md: there is a third call site in the `CliffPortalState` traversal code, an MP-challenge `GetCrownsLeft() <= 1` check followed by `Game.Lose` under `HasWorldAuth`. It exists in both builds; the old dump's listing cut that function short. The postfix therefore also feeds that path; it can only make it lose earlier, which matches the any-crown rule. Not exercised live.) The vanilla body counts only P1 and P2, each through `hasCrown` or `droppedP1Crown`/`droppedP2Crown` not held by a foe.

**Rule (postfix on `GetCrownsLeft`, session only).** Our answer is 0 when **more monarchs lack a crown than dropped crowns lie on the ground**, and the monarch count otherwise.
- Monarchs: host, real P2 (if a client holds slot 1), and every admitted P3+ (host-side Pk).
- A dropped crown counts while it is active, a regular crown (`crownType == Regular`), and not `heldByFoe`.

So:
- a crown lying on the ground keeps its owner in play;
- once a foe holds it, the game's own lose branch fires (0 == 0, and 0 ≤ 1 in a challenge) and its own outcome selection runs.

Why a count and not "whose crown is this": Pk monarchs carry `playerId = 1` (N-PLAYER §3.1), so `Crown.AssignDroppedCrown(1)` stores a Pk's crown in the single `droppedP2Crown` slot and sets the owner as P2. The per-slot side table from §3.1 is therefore not needed for the lose rule. The count is independent of who owns which crown. Every call logs the vanilla and the ruled value, each monarch's crown state, and every crown object (x, type, foe, active, owner).

Still open: picking up a Pk's dropped crown again. That needs the §3.1 side table for `GetDroppedCrown` and is M5 work. The any-crown rule does not need it.

## 2. All aboard to sail

`BoatSailPosition.CanPay(Player)` (a `Payable.CanPay` override, so every vtable call lands in the one body) checks, in order:
1. the base `Payable.CanPay`;
2. a boat at the wharf (`_boat != null`);
3. P1's x distance to the sail point against `playerPayDistance`;
4. P2's distance if P2 is active.

**Rule (postfix, session only).** If vanilla says yes, every monarch (host, P2, P3+) must also be within `playerPayDistance` of the sail point (`x + playerPayPointOffset.x`). The decision is logged on each change, with the distance per slot.

Moving P3+ with the boat to the next island, and placing them there (`CampaignSaveData.ApplyStartPosition`), is not built. That is post-sail Pk placement and per-peer re-sync (M5).

## 3. Dog: host only (steeds stay vanilla)

Stephen's decision, as corrected on 2026-12-11 (STATUS.md, supersedes the first version): only one player, the host, has the dog. Every player gets their own steed exactly like vanilla 2-player mode, special steeds included, for P3+ too.

**Choice:** `extras_host_only = true` (the default) keeps the dog host-only, including for vanilla P2. `false` restores vanilla P2's own dog. P3+ never free a dog. The key keeps its old name; it no longer touches steeds.

**Dog.** The dump shows how a dog is freed:
- `DogSpawn.OnTriggerEnter2D` (host only; it checks `HasWorldAuth`) fires when a thrown coin (`DroppableCurrency`) hits the cage.
- It disables the cage's collider and calls `FreeDog(coin.dropper == playerTwo ? 1 : 0)`.
- It then sends `RecvDogFree` to the client.

Hooking `FreeDog` would leave the collider disabled and the clients out of step. The rule is therefore a **prefix on `OnTriggerEnter2D`**. A coin whose dropper is P2 (with `extras_host_only`) or any P3+ is ignored before the trigger does anything: nothing is freed, nothing is sent, and the cage stays usable for the host.

Without the rule, a P3+ coin would free *P1's* dog: the dropper is not `playerTwo`, so the index is 0.

**Steeds.** No steed rule. The first M6 build had a `SteedSpawn.SpawnSteed` prefix that skipped the P2 special steeds; it was removed at the merge into master after Stephen's correction. Per-player special steeds for P3+ (each P3+ monarch riding its own steed rather than a copy of P2's) are open work for the N-player steed path.

## 4. Difficulty scaling

Vanilla co-op does not scale waves with players: neither `GetEnemies` nor `AddEnemies` reads a player count (N-PLAYER §5).

**Formula** (pure, unit-tested), with N = players including the host (1 + caught-up clients) and `extra = max(0, N - baseline_players)`:

`factor(category) = min(1 + per_extra_player(category) * extra, max_multiplier)`; exactly 1.0 when `extra == 0` or difficulty is off.

| Category | `EnemyType` names | Default per extra player |
|---|---|---|
| regular | TrollWeak, TrollMedium, ToughTroll, Ogre, Squid, Knight, Archer, Lurker | 0.25 |
| boss | Boss, KillerBoss, GauntletBoss, Crusher | 0.15 |
| stealer | Stealer, BossWithStealer | 0.0 (each extra crown is already a new way to lose) |
| other | Object | never scaled |

With the defaults: N=3 gives ×1.25 regular and ×1.15 bosses; N=4 gives ×1.5 and ×1.3; N≥6 reaches the ×2.0 cap.

**Where.** A prefix on `EnemyManager.AddEnemies(EnemyType, AnimationCurve, int day, float multiplier, List<EnemyBlueprint>, ref string)` multiplies `multiplier` (the 5th argument, on the stack) by the category's factor. It is called once per category by `GetEnemies(Wave, int, int, int, bool)`. The `EnemyType` values are resolved by name at install.

`GetEnemies` is wrapped to log every wave it builds. The log line gives the wave name, the day, N, the three factors, each scaled `AddEnemies` call (multiplier in × factor), and the resulting enemy count per type.

The live count is read when each wave is built, so a join or leave takes effect from the next wave. The `Awake`-copied difficulty fields and the save are untouched.

## Test commands (ctl, docs/TESTING.md)

| cmd | what |
|---|---|
| `rules {set?, force_n?}` | Config, session players, wave factors, monarch crowns, crown objects, `has_lost`, ProgramDirector state, counters, last crown/wave/boat decision lines. |
| `wavecalc {players?:[1,3,..], name?}` | Builds one wave with `GetEnemies` for each player count in the same process, without spawning it, and lists the enemies per type. The comparison uses the same world, seed and day. |
| `wavespawn {name?}` | Spawns a wave now (`SpawnWaveImmediate`; `debugWave`, else the named or first regular `Wave` asset). |
| `crownloss {slot, phase}` | Host only. `drop`: that monarch loses its crown (`Player.LoseCrownDebug`). `steal`: **forced** steal. A foe takes the nearest dropped crown (`set_heldByFoe(true)`) and the game's own `Enemy.HandleCrownLoss` runs on a live `Enemy`, so the rule hook decides. |
| `boat {force_boat?}` | For each `BoatSailPosition`: sail x, pay distance, distance per slot, vanilla `CanPay(host)` (rule bypassed) and the ruled one. `force_boat` points `_boat` at a live object for the single synchronous probe and restores it at once (labelled forced). |

## Live results

> **Verifier correction (M5/M6 merge check, 2026-12-11).** `_boat` is typed `Boat` (dump offset 0x150). Both runs below forced it to the `BoatSailPosition` itself, so their vanilla `CanPay` values (false in run 1, true in run 2) come from vanilla reading a BoatSailPosition as a Boat: not evidence about vanilla. The boat results show only the rule's own distance evaluation (the "all-aboard BLOCKED/ok" log lines). `boat force_boat` now points `_boat` at a real `Boat` in the scene or refuses. The crowns hook now returns `min(ours, vanilla)` (`combine_crowns`), so it never answers above vanilla. Neither change has run in the game yet.

### Run 1: `rig/run-1796993959` (3 instances, loader sha256 e3cb0371...)

The run was started with `kmp-rig launch --count 3 --dll`. It used fresh campaigns, `newgame` on all three, `host` on instance 0, then `join` on 1 and 2. `rules` on the host reported `session_players 3`, `client_slots [1,2]` and factors regular 1.25 / boss 1.15 / stealer 1.0.

**Install.** Every hook installed, each at its expected RVA (5 bytes stolen each). The `EnemyType` and `SteedType` names all resolved by name (TrollWeak=0 ... Lurker=14; P2Griffin=18 ... P2Reindeer_Norselands=28). That run still had the steed hook, removed since.

**Difficulty: PROVEN.** `wavecalc` built the `Debug` wave (day 1) in the same process for each player count:

| players | factor regular / boss | enemies | by type |
|---|---|---|---|
| 1 (solo, also the baseline before hosting) | 1.00 / 1.00 | 20 | TrollWeak 10, Archer 5, Squid 1, Boss 1, Stealer 1, Crusher 1, Knight 1 |
| 2 | 1.00 / 1.00 | 20 | same |
| 3 | 1.25 / 1.15 | 22 | TrollWeak 12, rest same |
| 4 | 1.50 / 1.30 | 32 | TrollWeak 15, Archer 10, Squid 2, Knight 2, Boss/Stealer/Crusher 1 |
| 6 | 2.00 / 1.60 | 39 | TrollWeak 20, Archer 10, Boss 2, Crusher 2, Squid 2, Knight 2, Stealer 1 |
| 8 | 2.00 (cap) / 1.90 | 39 | same as 6 |

Small curve values round, so the count does not grow at the factor's rate: Squid 1 × 1.25 stays 1. Stealers are never scaled (the default factor is 1.0).

A real spawn in the 3-player session (`wavespawn`, the same `Debug` wave) logged:

```
wave 'Debug' day 1 ... players 3: factors regular 1.25 boss 1.15 stealer 1.00; scaled [TrollWeak 1.00x1.25, ...] -> 22 enemies
```

The live `Enemy` count went from 4 to 25 on **all three** instances (the same x list within 0.3 units), against 20 planned for 1 player.

The `Debug` wave's own content threw 2 game-caught NREs on the host (`EnemyBlueprint.Instantiate` from `Portal.SpawnEnemy`, and `Boss.SendLevelChange` from `Boss.OnEnable`). These come from debug-wave types this biome has no prefab for, not from the rule: the clients logged 0 exceptions.

**Any-crown loss: host lose path PROVEN natural, but not discriminating.** The spawned wave reached the monarchs at the sail point and greed carried all crowns off.
- The game's own `HandleCrownLoss` called our hook once:
  ```
  GetCrownsLeft vanilla=0 ours=0: monarchs [slot0=none slot1=none slot2=none], grounded 0, crowns [x=80.9 foe=true owner=slot0; x=32.4 foe=true owner=slot1; x=27.3 foe=true owner=slot1]
  ```
  `Game.HasLost` became true on the host, and the host showed the crown-loss sequence.
- This confirms the `playerId = 1` owner collision: slot 2's crown reports P2 as its owner, which is why the rule counts crowns instead of matching owners.
- Vanilla would also have lost here (every crown was gone), so this run does not separate the rule from vanilla. Run 2 does that.
- Clients: `Game.HasLost` stayed false on both and ProgramDirector stayed `JoiningGame` (as in M3/M4). Their screenshots showed a dark scene, not the host's crown-loss sequence. Clients seeing game over is **not proven**: `Recv_ClientsideLose` may not set `HasLost`, and no client-side observable was checked.

**All aboard: hook installed; the gate is not reachable on a fresh island.**
- On the fresh island the sail point is at x 70.4 with pay distance 1.5, and there is no boat (`_boat` null).
- With host and P2 both within 0.09 of the sail point, and `_boat` forced non-null for the probe, vanilla `CanPay(host)` was still **false**. The base `Payable.CanPay` (`PayableManager.CanPay` and friends) refuses before any distance check, so the postfix never acts there.
- With P2 45 units away, vanilla was also false (`is_p2_active` true): vanilla already requires P2.
- Proving the block needs a campaign with a boat at the wharf. The backup seed `profiles-seed/rig0-Release-global-v35` has islands with `Boat` + `BoatSailPosition` (campaign 0, lands 0-8), but hosting a seeded campaign in 3P has no recipe yet.

Isolation (run 1): 0 save-tree changes, registry restored, audio peak 0.0000 over 912 samples, no game process left.

### Run 2: `rig/run-1797001947`, loader sha256 a9facdcd... ON A NEW GAME BUILD (STOP)

Steam auto-updated the game to buildid **27314101** at 08:13:27 (appmanifest `LastUpdated` 1797002007), the same second the rig's sha check passed. The loaded GameAssembly reports sha256 `4ab99cf5...`, not TARGET.md's `f627e827...`, and the RVAs moved (`GetCrownsLeft` +0x1BC3550 became +0x1BC3E70). Every hook still resolved by name and installed. Per the repo rule, live testing STOPPED after this run. The results below are from the new build and need a re-run once TARGET.md is re-pinned.

**All aboard: PROVEN discriminating (new build).**
- Setup: 3P session, sail point x 50.4, pay distance 1.5, `_boat` forced non-null for the probe.
- Host and P2 at the sail point, slot 2 (Pk, a client) 9.7 away: `can_pay_vanilla true`, `rule_eval false`, `can_pay_rule false`. The log showed `all-aboard BLOCKED ... distances [slot0:0.0 slot1:0.1 slot2:9.7]`.
- Slot 2 walked in: `rule_eval true`, `can_pay_rule true`, and `all-aboard ok`.
- `boat_blocked` counter 3. The log fired only on changes (3 lines).

**Any-crown loss: PROVEN discriminating on the host (new build).**
- `crownloss slot 2 drop`: slot 2's crown went to the ground (grounded, `held_by_foe false`). `has_lost` stayed false.
- `crownloss slot 2 steal`: forced `heldByFoe`, then the game's own `Enemy.HandleCrownLoss` (Troll). The hook logged:
  ```
  GetCrownsLeft vanilla=2 ours=0: monarchs [slot0=crown slot1=crown slot2=none], grounded 0
  ```
  Host `Game.HasLost` went false -> true and ProgramDirector state became 256. Vanilla would have answered 2 (no loss).

**Game over on clients: NOT PROVEN, and likely broken.**
- 8 s after the loss, the host's `Game.SendLoseToClient` had run 0 times (log-only hook, `lose_sent 0`).
- Neither client got `Game.Recv_ClientsideLose` (`lose_received 0`). Both kept `HasLost false` and state 512.
- `SendLoseToClient` is gated on `NetworkBigBoss.HasClientCaughtUp && IsClientPresent`, and it may run late (after the lose sequence) or not at all in a kmp session.
- Next step: hook `Game.Lose` on the host and push the lose RPC to every caught-up peer (or call `Recv_ClientsideLose` on clients over the kmp channel).

Isolation (run 2): 0 save-tree changes, registry restored, audio peak 0.0000 over 1422 samples, no game process left.

