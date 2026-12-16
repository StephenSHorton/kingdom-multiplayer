# AUGMENTS: Coinfall, a draft-a-card mode for Kingdom Two Crowns

Status: first playable slice in the game, solo (2026-12-12, §3.13, STATUS.md); design, 2026-12-11; content pass 2026-12-12; seals pass 2026-12-12 (writs kept for the whole reign, §2.5); spill pass 2026-12-12 (unbounded power: Spill and Might, §2.5). C1 and C2 are built (no game hooks): `crates/kmp-coinfall` holds the writ schema, validator and draft engine, `mods/coinfall/cards/` 100 writs (91 launch, 9 later; §3.10; seals §3.12), and `coinfall-sim` prints offer distributions and the power curve per island. The engine's choices where this doc is silent are listed at the top of `crates/kmp-coinfall/src/engine.rs`; the decisions taken since are in §2.9.

Sources:
- `research/AUG-MECHANICS.md` (genre mechanics, and the list of Riot things we must not copy);
- `research/AUG-HOOKS.md` (hook points, build 27314101);
- `docs/design/AUGMENTS-REQUIREMENTS.md` (Stephen: the mode must stay hard, with tiered difficulty, new enemies, and scaling combined with `rules.rs`);
- `docs/design/ECOSYSTEM.md` (core loader, mod API, content packs, MCP);
- three card-pool proposals ("Banner & Edict", "Coinfall", "Writs of the Realm"), merged here.

Hook labels (CONFIRMED / INFERRED) and offsets are as AUG-HOOKS gives them.

**Originality.** We take only the genre's mechanics: draft 1 of N, rarity tiers, rerolls, banish, tag thresholds, curse-then-blessing trades and slot caps. The mod's name, card names, tier names, text, numbers, cadence and art are all our own. AUG-MECHANICS §11 lists what we avoid. This doc does not use:
- a free once-per-card reroll;
- the "first two screens can't both be low" rule;
- 2/3/4 set thresholds;
- the Silver/Gold/Prismatic tier trio;
- level-based cadence;
- any Riot name.

---

## 1. Pitch and name

**Plain English.** Every dawn after the kingdom earns it, each monarch is offered three royal **writs**: cards that bend Kingdom's rules, kept for the whole reign. Drawing a writ you already hold can seal it again and make it stronger, so a kingdom keeps growing island after island. Examples: archers that loose burning arrows under a blood moon, fields that burst at the start of autumn, vagrants who turn up already holding a tool, a steed whose power comes back twice as fast. You take one, and the crew also chooses one writ for the whole kingdom.

Writs carry **Banners** (Yew, Sheaf, Bastion, Saddle, Bounty, Camp). Hold enough of one Banner and an old god wakes for it. A run builds into an archer realm, a farm empire, a wall fortress or a portal-hunting raid.

Greed watches every writ you take. Each pick makes the nights harder, on top of the player-count scaling, and every writ shows on its face how much harder (its **Tithe**). One system decides all of this: the threat director in [DIFFICULTY.md](DIFFICULTY.md). Some writs, the **Greedmarks**, are deals: take the curse now and get a stronger reward later. The aim is to feel that you are just keeping up, never to feel safe.

**Name candidates (all ours):**

| Name | Card noun | Why | Note |
|---|---|---|---|
| **Coinfall** (recommended) | writ | Short. It says what Kingdom is: coins falling from your purse. It also works as the mode toggle ("play with Coinfall"). | Prior use not checked (§7 Q1) |
| Writs of the Realm | writ | Clear and royal. | Long for a mode name |
| The Crown's Whim | whim | Playful, and fits the chaos cards. | Weaker on the build-around identity |

**Vocabulary used in the rest of this doc:**
- **Writ**: a card.
- **Seal**: one more copy of a held writ (§2.5). A **sealed** writ stacks up to its last seal; a **standing** writ takes seals for ever, each worth less than the one before.
- **Tiers**: **Copper** (common), **Gem** (rare) and **Crown** (top tier, offered only when its gate is met). **Greedmark** is a trade-off card, offered as an optional extra card on a screen.
- **Banners**: the archetype tags. **Crew** is the co-op tag, **Meta** marks draft-rule writs, and **Night** marks blood-moon cards.
- **Greed's Tithe** (Tithe for short): the threat a writ adds, printed on its face as pips. It is the writ's weight in the threat director's power measure (DIFFICULTY §3.4), shown, not a second charge.
- **Difficulty step**: one rung of the ladder **Dusk, Nightfall, Gloam, Blackwater, Hollow Moon, Last Light** (DIFFICULTY §6, which calls them tiers; config `[director] tier`). In this doc "tier" alone always means a writ's Copper/Gem/Crown tier.

---

## 2. Draft rules

### 2.1 When drafts happen
Drafts open only at **dawn**: after the host's `Kingdom.OnDayStart`, right after the day banner (`InterfaceOverlay.StartDayCounterShow`). They never open at night or during a blood moon. The triggers are:

| Trigger | Hook | Label |
|---|---|---|
| **Landing**: the first dawn on each island (the opening pick, which sets a direction) | `Game.SetCurrentLand`; on island 1, the first `OnDayStart` | CONFIRMED signature |
| **Blood moon survived** (the dawn after one) | `EnemyManager.OnRedMoonStart` sets a flag; the next `OnDayStart` consumes it | CONFIRMED subscribable |
| **Portal destroyed** (the next dawn) | post on `Portal.Crumble` | CONFIRMED signature; callers to check |
| **First dawn of winter** (help before the squeeze) | `Director.OnSeasonChange` | CONFIRMED |
| **Drought guard**: 5 dawns pass on an island with no draft | `Director.CurrentIslandDays` | CONFIRMED getter |

- Owed drafts **queue**. Only one draft opens per dawn; the rest wait for the next dawn.
- A draft stays open all day. At dusk an unpicked screen closes and its pick carries to the next dawn. It is never lost.
- This gives roughly 5-7 drafts per island (the DIFFICULTY-SIM crew model, drought guard included), depending on how aggressively the crew plays (portals and blood moons speed up drafts).

### 2.2 What one draft gives
- **Personal screen**: 3 writs per player, drawn from cards with P (personal) or A (area) scope.
- **Crew screen**: 3 writs of K (kingdom) scope, one screen for the whole crew. Section 2.6 says who picks.
- **Solo**: you get both screens and make both picks.
- **Skip** is always offered on a screen. It pays 3 coins, spawned at your feet by the host's `CurrencyManagerExt.SpawnCurrency` (1 coin from Blackwater, nothing at Last Light; §2.7).
- **Greedmark**: 20% of screens show one Greedmark as an optional 4th card (35% from Blackwater). Never on the opening pick.

**How a screen is built.** Two cards are **pulled**: weighted ×2 toward Banners the player (personal screen) or the kingdom (crew screen) already holds. One card is **wild**: from a Banner not yet held, or a bridge writ you qualify for. A build forms without locking anyone in.

### 2.3 Tier odds that shift over a run
The tier is rolled **per screen**, and the crew shares one tier roll per draft, so everyone reacts to "a Crown screen!" together. The numbers below are our own starting shape for tuning.

| | Island 1 | Island 2 | Island 3+ |
|---|---|---|---|
| Opening pick | Copper | Copper 70 / Gem 30 | Copper 50 / Gem 50 |
| Later drafts | Copper 70 / Gem 30 | Copper 55 / Gem 45 | Copper 40 / Gem 60 |
| Crown screen chance (only when at least 1 Crown writ has its gate met for that screen) | 10% | 15% | 20% |

- **Sequence guard**: each island draws its tier order from a small hand-made set of sequences instead of independent rolls. Every sequence has a Gem screen within its first 3 drafts.
- **Pity**: +10% Gem chance for each Copper screen in a row. It resets when a Gem screen appears, and on landing: every island starts with no pity (§2.9). There is no pity at Last Light.
- **Gates**: a Crown writ shows only when its printed gate is met (a Banner count, a statue activated, a hermit housed, a portal destroyed). Unmet gates are shown greyed in the Banner tracker, so players can chase them.
- **Bonus Crown screens** come only from quests and Greedmarks. They waive gates once, so they draw from the whole Crown pool.
- **Filling a Crown screen.** A Crown screen always shows 3 cards.
  - Its cards are drawn from the **eligible** Crown writs: gate met (or waived on a bonus screen), not already held in this reign, not excluded (§2.5). A Crown screen draws from every Crown writ whatever its scope; a K or All Crown picked on a player's own Crown screen joins the kingdom.
  - If more than 3 are eligible, the usual pulled/wild rule picks 3. If fewer than 3 are, each empty slot becomes a Gem writ from the same pool rules.
  - **Simultaneous Crown screens** (Many-Crowned Toll gives every player one at once) may show the same Crown to two players. The no-duplicate rule holds: the host confirms the first pick it receives, and any other screen showing that writ redraws that slot (another eligible Crown, else a Gem) before its owner can pick it.
  - The launch set has **7 Crown writs**: Tithe Barn, Oath of Spear and Shield, Bowyer's Charter, Royal Muster, and since the content pass Ashen Vigil, Siegebreaker's Charter and the personal Royal Stable (§3.10). Six are kingdom or all scope, so even a crew Crown screen is 3 Crowns on the first payouts of the launch Greedmarks. The Gem fill is for gated screens with one or two gates met, and for late screens once the crew holds most Crowns (for example Many-Crowned Toll at 4+ players).

### 2.4 Rerolls and banish
- **Reroll**: swap any one card on your screen. Each player gets **1 free reroll per draft** to use on any card. After that, rerolls cost coins: 2, then 3, then 5 (each +1 from Blackwater). The price resets at the next dawn.
- **Gem gamble**: pay 1 gem to reroll the **whole screen one tier up**. If a Crown screen is not allowed yet (no gates met), it rolls Gem plus one Greedmark instead.
- **Banish**: pay 1 gem to remove a card from your pool for the reign (on the crew screen, from the kingdom pool). It is how players steer a build. A standing writ cannot be banished (§2.5).

### 2.5 Keeping writs, seals, caps and exclusions
**Writs are kept for the whole reign** (Stephen, 2026-12-12: "keep adding cards permanently, infinite scaling across the entire game play"). There is no hand cap and nothing retires. Every pick stays until the reign ends, on every island.

**Seals: how a writ stacks.** A crew-wide no-duplicates pool drains about one writ per player per draft, and it would run dry by island 3-4. Endless play needs writs that can be drawn again. Each writ prints one of three stacking rules (`seals` in its TOML, §5.3):

| Rule | Card face | What drawing it again does | Leaves the pool |
|---|---|---|---|
| **Unique** (default) | no mark | cannot be drawn again: no duplicates for the whole crew (Borrowed Writ stays the one exception) | once taken |
| **Sealed**, `seals = N` (2-12) | N empty seal marks | adds a seal to the holder's copy. With `s` seals the writ gives `s` times its printed effect: additions add, multipliers compound | at its last seal, or earlier once its cap groups are full |
| **Standing**, `seals = "endless"` | a seal mark with no number | adds a seal with no limit. Seal `k` adds `fade^(k-1)` of the printed effect to the writ's fields (`fade` 0.3-0.9, default 0.6), so the field effect climbs toward `1 / (1 - fade)` times the printed one; the rest of every seal spills into the writ's Banner Might (below), so each seal is still one full printed effect | never |

- **Who holds the copy.** Personal and area writs are each monarch's own: two players can both hold Short Rein and seal it separately. Kingdom and all-scope writs have one copy, the kingdom's. Unique writs stay crew-wide.
  - This answers §7 Q19: there is no full hand any more, and sealed personal writs no longer drain the pool faster at higher player counts.
- **Banner counts and thresholds count distinct writs, not seals.** A Fletcher's Due with 2 seals is one Yew writ. Otherwise a single standing writ would hold every threshold.
- **What can be sealed.** Only numbers grow:
  - field adds and multipliers, each of which must name a cap group (below);
  - coin generators (`payout` writs: coins for nothing), with amount and cap times the seals, at most 12 coins a day or night and 30 an island per monarch at the top seal. Coin cards you play for (the `crew` verb's Royal Angler, Torn Map, Penny Sapling and Beaters, pass 2's coin writs) are not under this limit; they are held to the income shares of [COINFALL-GOLD-CARDS.md](COINFALL-GOLD-CARDS.md) (amended 2026-12-15);
  - promote caps, at most 6 at the top seal;
  - free rerolls, at most 2 from one writ in total.
- **What never stacks:**
  - switches (`field_set`, deities, screen size, blessed fields, bonus screens);
  - gem generators (gems stay scarce);
  - Crowns (they are the capstones);
  - Greedmarks, which repeat by their own rule (below).
- **Greedmarks repeat once per island.** Their reward is one-shot and their weight is 0 (§2.9), so taking one again is safe. Each Greedmark may be taken at most once per island, and it returns on the next island. Greed's deals never run out over an endless reign.
- **Never a dead seal.** The engine offers a sealed writ's seal only while its last seal is not reached and at least one of its cap groups still has room for the holder. A standing writ's seal is always offered (Spill and Might, below). A group's total is the kingdom's writs plus, for a personal group, that monarch's own. A kingdom or all-scope seal on a personal group (Smooth Roads on steed stamina) stays live while any one monarch's total still has room.
- **Spill and Might: power with no ceiling** (Stephen, 2026-12-12: "infinite scaling across the entire game play"; §7 Q20 answered, spill pass). Every field a writ writes stops at a cap group, and the real game stops speeds, cooldowns, chances and unit counts too, so fields alone saturate: under the old fade a pick added 0.02 of a writ by island 30 while its bill stayed. The rule now:
  - **Every seal of a writ is worth one printed effect.** Its fields take what they can: a standing seal's `fade^(k-1)` share, and for any writ only what its cap groups still let through. **The rest spills into the writ's Banner Might**, held by the same holder (the kingdom for kingdom and all-scope writs, each monarch for their own personal and area writs; a bridge writ shares it between its Banners).
  - **Might** is counted in power points: the spilled share times the writ's weight (a Copper seal that spills whole adds 3, a Gem 6). It is a pure function of the seals held (`Reign::might`), so the sidecar (§5.5) and CONFIRM (§5.4) carry nothing new.
  - **Banner ranks past Full.** Every 6 Might (`rank_might`) is one rank of that Banner, with no last rank. Ranks do not need the Banner to be Full; the tracker shows them after Raised and Full. Each rank is one step of the Banner's **uncapped bonus** (§3.11), on an axis the game does not cap and Greed's growing waves keep useful: arrow damage, wall hit points, knight damage. Where a Banner's own bonus meets a real game cap (a full purse at 1000 coins, no vagrant left to recruit), that rank's step goes to the **Crown's Edge** instead: every archer's, knight's and pikeman's damage. The Edge has no cap.
  - **The bill follows.** Each seal books the writ's full weight (§2.7), so threat grows in step with power for the whole reign.
  - Hard and soft caps: speeds, cooldown floors, chances, unit counts and the 1000-coin purse are the game's own limits (hard); damage, wall hit points and yields bounds in `CAP_GROUPS` are balance guesses (soft). Rank bonuses use only soft axes, and whole steps where the field is an integer (damage), as a chance for the fraction.
- **Never an empty screen** (by rule, not by pool size):
  - a standing writ is always offerable: when its cap groups are full, its seals spill whole into Might (the old rule that its groups may never bind is gone);
  - a standing writ has no exclusions, no Loud tag, no multiplayer-only flag, and cannot be banished; no other writ may exclude it (pack check);
  - the drafted set holds, per tier, at least 4 Copper and 4 Gem standing writs for the personal screens (Wide Table makes them 4 wide) and 3 Copper and 3 Gem for the crew screen (`standing_supply_issues`), so a late Gem screen still shows Gems.
  - So once the unique and sealed pool is spent, every slot still fills with its own tier, and a Crown screen's Gem fill fills too. The launch set has 11 standing personal writs (6 Copper, 5 Gem) and 13 standing kingdom writs (9 Copper, 4 Gem).
- **Kingdom writs have no slot cap.** Their full Tithe counts instead (section 2.7), every seal included.
- **Banner thresholds: 3 = Raised, 5 = Full, then a rank per 6 Might** (Spill and Might, above).
  - Your count is the kingdom writs of that Banner plus your own personal ones.
  - Kingdom-wide threshold bonuses use the kingdom count plus the personal count of the player who holds most of that Banner. Two players holding 2 each do not make 4.
  - Kingdom writs come at one per draft whatever the crew size, so more players do not reach thresholds faster.
- **Blessing bonuses** answer `Activated` through a postfix on `CampaignSaveData.GetDeityStatus` (CONFIRMED readers). The vanilla save is never written. Knight and Pike blessings also call `Kingdom.ActivateStatueBuffForCollection`. Every blessing has a **fallback** for when that statue is already active, so a bonus is never dead.
- **Hard caps from all sources (cap groups).** They sit where the game would break or stop being Kingdom. Each is a bound on the total of every writ, at every seal, for one holder. The full list is `CAP_GROUPS` in `crates/kmp-coinfall/src/card.rs`.
  - archer cooldown reduction: 35%;
  - archer `perfectArrowProbability`: 0.6 from all sources (#5, #48, #66);
  - vagrant camp `spawnInterval`: at least ×0.5 of vanilla from all sources (#36, #67, Camp Raised);
  - wall bonus HP from writs: +60%;
  - unit counts (seals pass): camp size +4, farm plots +3, pikemen per wall +2, knight charge followers +4, knight archers +2, knight damage +3;
  - coin yields: field yield +2, blessed field extra coins +2;
  - kingdom rates, speeds and ranges: archer, worker and vagrant speeds at most ×1.6-1.75, tower range ×1.7, catapult crank ×1.7, ballista reload ×0.45, knight awareness ×1.7, portal damage ×3.0, farm and forage time ×0.55, house spawn cooldown ×0.45, worker work speed ×1.7, wall repair ×2.25;
  - a monarch's steed, purse and item of power: stamina rates ×0.25 (standing still ×0.1), steed power cooldown ×0.25 and cost ×0.2, durations at most ×3-4, purse delays ×0.35, item cooldown ×0.4, reserve chance +0.5;
  - the purse: cap group `wallet_capacity` keeps `Wallet.TotalCapacity` within the 1000 coins the game clamps to (Deep Pockets, +200, stays unique);
  - every coin or gem generator has a per-day, per-night or per-island cap, and that cap is **divided by the player count, rounded up**, where the writ is kingdom-wide.
  - A switch (`field_set`) on a capped field overrides it and is not counted in the group (Ashen Vigil's `fleeRange` 0, Herald's Spurs' stamina cost 0).
- **Exclusions**: the pairs in the table below are never offered together, and the first holds the slot.

| Writ | Excluded with |
|---|---|
| Red Sky Embers (#4) | Ashen Vigil (#9) |
| Stand Together (#50) | any other crown-loss canceller |
| Herald's Spurs (#30) | Fresh Legs (#31) |

- **Readability**: at most 3 writs tagged **Loud** in the kingdom at once. A held Loud writ may still gain seals. Effects fire on events (dawn, hit, recruit, blood moon), not as always-on auras. Each Loud trigger gets one pixel-art flash and one sound.

### 2.6 Co-op: who picks what
- **Personal writs** affect my monarch, my steed, my wallet, or an area around me. Each player picks their own, **simultaneously**, on their own screen. The tier is the same for everyone.
- **Kingdom writs**, recommended rule: a **coin vote with a rotating tie-break.**
  - Each monarch votes by holding pay on an offer. Voting costs 1 coin, which is lost.
  - Ties go to the **Crown Holder**, a slot that rotates one step each draft.
  - If nobody has voted by dusk, the Crown Holder's highlighted card wins. If there is none, the first card wins.
  - A config switch can make the host decide alone (`coinfall.crew_pick = "vote" | "host" | "rotate"`). Not built.
  - What was built, and what happens when somebody does not vote, leaves or is away: §5.4. The "highlighted card" is not sent, so with no vote the first card wins.
- **The host rolls every offer** with its own seeded RNG (never `UnityEngine.Random`), validates each pick and confirms it to all peers. Clients send only "slot X picked offer k".
- **Late join**: a joining player gets the reign's pick list as they catch up, and personal screens from the next draft on. A returning player also gets back the hand and the unpicked screens they left with (§5.4).
- **Solo**: one player makes both picks. Writs marked multiplayer-only are not offered in solo. Every other writ states its solo behaviour in the table.

### 2.7 Difficulty: the threat director owns it
This is how the mode meets Stephen's requirement: it must stay hard, with tiered difficulty, new enemies, and scaling combined with `rules.rs`. **Coinfall has no difficulty maths of its own.** The threat director in [DIFFICULTY.md](DIFFICULTY.md) is the single owner of threat: it plans each night at dawn from a power measure, the schedule and the difficulty step. Coinfall only feeds it each writ's weight and its Greedmark events. Where this section and DIFFICULTY disagree, DIFFICULTY wins.

**One hook owner.** Coinfall registers nothing on `EnemyManager.AddEnemies`. The player factor is applied there once: by `coop-rules` when the director is off, and inside the director's capped product when it is on (DIFFICULTY §2, §7). There is no Coinfall factor, contributor or blueprint append.

**Each writ's weight is its Tithe.** Every writ carries a `power_weight` in the director's power points (DIFFICULTY §3.4). The director adds it to `P_card`, and that is the only way a writ raises threat.

| Source | `power_weight` (default) |
|---|---|
| Copper writ | 3 |
| Gem writ | 6 |
| Crown writ | 10 |
| Writs printed "Tithe +5" (Ashen Vigil #9, Tithe Barn #14, Slow Mend #42) | tier default + 5 |
| Each Raised Banner (kingdom count, §2.5) | +4, on the kingdom; the Saddle Banner counts per player, so its threshold is booked as that player's personal weight |
| Each Full Banner | +8 (replaces that Banner's Raised +4, so 8 in all) |
| Greedmark writ | 0: its curse is a director event (below) |

- **Count once.** The weight covers only the part of a writ's effect the director can't already see in units, walls and steeds (DIFFICULTY §3.3). A writ that hands out archers is not weighted for them.
- **Kingdom and personal.** Kingdom writs count in full. Personal writs count for their holder, clipped by the carry guard (1.5× the crew's mean personal weight). Headcount is handled once, by the director's `e_N`, so there is no crew-average division.
- **Timing.** A writ works the moment it is picked. It enters the power measure at the next dawn, smoothed (`P_lag`, EMA α 0.5), so the reward is felt before the bill arrives. Writs never leave the measure (nothing retires, §2.5).
- **Seals.** Every seal carries the writ's full weight: every seal is one printed effect, in its fields or as Might (§2.5). A Copper standing writ books 3 on every seal. (Until the spill pass a standing seal booked a fading weight, at least 1, for an effect that faded to nothing.)
- **Endless play and the director (2026-12-12, spill pass).** With writs kept, sealed and spilling for ever, power and the bill both grow for the whole reign. `coinfall-sim` (Dusk, whole pack, 200 reigns of 30 islands; "field" is what fields really carry after fade and cap groups, "Might" the spill):

  | island | 1 | 3 | 5 | 8 | 12 | 15 | 20 | 25 | 30 |
  |---|---|---|---|---|---|---|---|---|---|
  | power per pick, any crew (field + Might) | 1.00 | 1.00 | 1.00 | 1.00 | 1.00 | 1.00 | 1.00 | 1.00 | 1.00 |
  | of it field, 1 player | 0.98 | 0.91 | 0.75 | 0.46 | 0.28 | 0.22 | 0.18 | 0.16 | 0.14 |
  | of it field, 4 players | 0.99 | 0.81 | 0.59 | 0.38 | 0.25 | 0.22 | 0.17 | 0.14 | 0.10 |
  | weight per pick, 1 player (was) | 4.9 (4.9) | 6.1 (5.8) | 5.4 (3.9) | 5.2 (2.3) | 5.1 (1.9) | 5.2 (1.7) | 5.2 (1.2) | 5.2 (1.1) | 5.1 (1.0) |
  | `P_card`, 1 / 4 players | 68 / 176 | 231 / 529 | 367 / 824 | 543 / 1249 | 769 / 1814 | 938 / 2238 | 1221 / 2944 | 1505 / 3648 | 1787 / 4351 |
  | Might, 1 / 4 players | 1 / 2 | 10 / 45 | 36 / 159 | 122 / 430 | 291 / 886 | 436 / 1254 | 686 / 1882 | 942 / 2522 | 1202 / 3175 |

  - Before the spill pass the effect a pick added fell to 0.46 of a writ by island 12 and 0.01 by island 30 (after cap groups, solo), while each pick still booked at least 1 weight. Now a pick is always one printed effect, and its weight stays at the tier's (about 5 a pick, Crowns and Gems included).
  - Power is linear in picks with no ceiling; the bill is too. The director's `E_ref` is refit to this curve (DIFFICULTY-SIM "long reigns"): over 30 islands the Dusk reference crew of 1-4 sits at 1.2-1.57 on normal nights and below 1.96 on Surges, never past the knee.
  - **What is measured and what is not.** Field + Might = 1.00 per pick holds by definition (Might is the share the fields cannot carry). The measured part is the field share: it falls to 0.10-0.14 of a pick by island 30, so late power lives in Might, and Might only becomes real power once the rank bonuses (§3.11) are hooked into the game. Until then a late pick is mostly bill: the full-weight seal rule must not go live before the rank bonuses do.
  - Coinfall adds no factor of its own.

**What the card face shows.** Tithe pips = `round_half_up(k_now × power_weight / 1.5)`: the part of its weight the director passes through to threat right now, shown before the pick. `k_now` is the slope of the director's rubber band where the crew stood at the last dawn (DIFFICULTY §3.3-3.4): `k_up[step]` in the normal band, less below expectation or past the knee. In the band at Dusk that is Copper 1, Gem 2, Crown 3 (a Tithe +5 Crown shows 5). At Last Light it is 2, 3 and 5. Next to the pips sits the silhouette of the enemy kind the writ's Banner makes likelier: the first kind eligible tonight for its first tag, in DIFFICULTY §3.5 table order (below). Greedmarks show their event glyph (a Surge mark) instead of pips.

**Banners steer what Greed sends.** A writ's Banner sets its default `threat_tags`, and the director counter-weights its purchases toward the kinds that beat the crew's strongest axis, at no more than ×1.75 weight per kind. The Banner → tag → kind map lives in DIFFICULTY §3.4 and §3.5 (for example Yew → archer, tower → Shieldbearer, Splitter, Hookflyer; Bastion → wall → Sapper, Slinger). It replaces the old "counter-enemies against Full Banners" rule and runs at every step; a kind is weighted only once it is eligible on that step and night.

Until the content pipeline delivers own-look kinds, these are Route A kinds: vanilla Greed with changed numbers and behaviour and a palette recolour (DIFFICULTY §5.1).

**Greedmarks are director events.** A Greedmark's price is a change to the director's night plan, never a raw extra wave. Where the proposals called the game's own `Director.ScheduleWaveToday` (the vanilla wave scheduler, not the threat director), the threat director now forces a **Surge** night instead (DIFFICULTY §4.1): telegraphed on the omen banner, spending the bank like any Surge, and counted once in its stress and log.

| Greedmark | Director event |
|---|---|
| Greed's Wager (#61) | Tonight becomes a forced Surge. The pick re-plans tonight once and re-sends the forecast (drafts close at dusk, so this always happens by day). |
| Many-Crowned Toll (#62) | From tonight (the pick re-plans tonight once, as above) to the end of the island, `m_night` is ×1.15 on every night, whatever the crew size. Headcount already enters through the extra Crown writs each player takes, so the curse itself never scales with N. |
| Mystery Purse (#63) | Tonight and tomorrow night are forced Surges. |
| Marked Gem (#52) | When the same monarch holds the gem at 2 dawns in a row, that night is a forced Surge. |

A forced Surge overrides a Quiet night (the crew chose it) and does not move the regular Surge timer.

**Stealers are never scaled by player count or by the director.** At every step, stealers keep their `rules.rs` per-extra-player rate of 0 (multiplier ×1.0 at any crew size), no director purchase targets crowns, and crown carriers are never made elite or upgraded (DIFFICULTY §3.5). Under the any-crown-loss rule, every extra stealer is an extra way to lose the run.

**One ladder.** The difficulty step is chosen with the Coinfall toggle when the campaign is created and is locked for that campaign (§2.8; DIFFICULTY §6). Each step adds one rule; the draft rules ride inside two of them:

| Step | Its one new rule | What it changes in the draft |
|---|---|---|
| Dusk (default) | base: Very Hard dials, director on | none |
| Nightfall | slope | none |
| Gloam | quality (two-modifier elites) | none |
| Blackwater | economy squeeze | rerolls +1 coin each; skip pays 1 coin; Greedmarks on 35% of screens |
| Hollow Moon | behaviour | none |
| Last Light | endgame | no pity counter; skip pays nothing |

Higher steps also print more Tithe pips per writ, because `k_up` rises.

**One cap story** (DIFFICULTY §7 holds the maths):
- Headcount: counted once. The player-count factor `Nf` (today in `rules.rs`, moving to a core service, ECOSYSTEM R4a) scales vanilla bodies in `AddEnemies` (capped by `max_multiplier` 2.0). The director uses one headcount curve, `e_N`, on both its target and its expected power, so crew size cancels out of pressure; it only tops up past the vanilla wave.
- Writs: their threat enters through `follow`, which slows to a quarter past the step's knee `ceil` (1.35 to 1.5), so a card never becomes free. It is not under the headcount cap, so a 6-player crew still feels its draft pressure.
- Whole product: `cap_total` (3.0) caps the whole multiplier on vanilla counts, the Very Hard dial included (Very Hard × player factor). Credits it removes go back to the director, which spends them on new kinds and elites first. The director's extra enemies are limited only by `entity_cap` (160 live Greed), and only credits past that cap become elites alone (§7 Q16).

**Pressure valves are all opt-in.** Greedmarks such as Greed's Wager and Many-Crowned Toll trade more pressure for power. Writs that shrink waves were dropped from the pool on purpose; the proposals had Scouts' Report, Portal Hiccups and Divided Night.

**Readout.** Each writ shows its Tithe pips. The draft overlay's header shows the kingdom's total Tithe in the same pips. Tonight's threat is the director's omen banner at the castle (DIFFICULTY §4.4), so there is one readout for the night, not a second meter.

### 2.8 Mode toggle
- **Opt-in per campaign, not always on.**
  - The choice is made when a campaign is created. Until a menu option exists, it comes from `[coinfall] opt_in_new` and `[director] tier` (the difficulty step, 0 = Dusk to 5 = Last Light) in kmp.toml.
  - **Coinfall brings the threat director** (Stephen, 2026-12-12 item 11; built). `[mods] coinfall = true` loads the director too, whatever `[mods] director` says, and a campaign that opts in to Coinfall, or did so before, is opted in to the director at the next poll. The director's tier is Coinfall's step; `[coinfall] step` is gone (read without a warning, and not used). In such a campaign `[director] enabled = false` is not used and opting out of the director alone is refused: writs without nights that answer them are not this mode. Opting out of Coinfall leaves the director on until it is opted out itself.
  - Both are then stored in the campaign's sidecars (Coinfall's and the director's) and are fixed for that campaign.
  - A step above Dusk must be unlocked first, by clearing island 3 on the step below (DIFFICULTY §6). Unlocks live in the mod's own profile file; a config key lifts the lock for testing.
- **In co-op the host's campaign decides.** The setting is tagged `sim` (ECOSYSTEM §2.5.7), so clients take it from the host and it is locked during a session.
- **Turning Coinfall off** leaves a vanilla-clean save. Every effect is re-derived from the sidecar at load (section 5.5).


### 2.9 Implementation notes (decisions taken in the engine and the content pass)
- **Pity resets per island** (2026-12-12). §2.3 says only that pity "resets when a Gem screen appears". Two readings support a reset on landing: each island draws its own tier sequence (the sequence guard is per island), and the opening pick of island 2+ has its own odds row, which a streak carried over from the last island would override. The engine now clears the Copper streak in `Reign::start_island`, so pity never carries across islands. `coinfall-sim` before and after (2 players, Dusk, 3 islands): the Gem share of island 2's opening went from 41.8% to 28.7%, and island 3's from 58.9% to 49.5%, back on the table's 30% and 50% (final pack; the old pack on the new engine gives 30.7% and 50.7%).
- **Area writs act at the holder's position.** An `area` writ with `on_event` → `spawn_currency` (or `empower_farmland` with `target = "nearest"`) acts at the holding monarch's position when its event fires, read by the host from replicated positions, as Tithe Barn already does "by each monarch". That needs no proximity sweep, so such writs can be launch writs. Area writs that would change units or walls near a monarch over time still wait for the sweep (#16, #24). Blessed Furrow (#82) is #16's first half alone, a one-off nearest-field lookup at dawn; #16 keeps its sweep half and stays later, and the two exclude each other.
- **Greedmark rewards are one-shot.** A Greedmark's `power_weight` is 0 (§2.7), so its reward must not be lasting unweighted power. The content pass Greedmarks pay a bonus Crown screen (whose pick is weighted like any Crown), or coins or gems once (on the pick, or at the next dawn if no wall fell). Bonus Crown screens waive gates, as §2.3 says.
- **Day and night windows on the owner's machine.** Personal windows that open at `dusk` read the night edge from `Kingdom.OnDayEnd` (field 0x28), which AUG-HOOKS §9 shows firing on every peer (CONFIRMED), not from `Director.OnDayPhaseChange`, whose every-peer firing is INFERRED. `day_start` is `Kingdom.OnDayStart` (CONFIRMED, every peer).
- **A Saddle writ on the crew screen.** Saddle thresholds count per player (kingdom Saddle writs plus that player's personal ones, §2.5), so an all-scope Saddle writ (Smooth Roads, #105: every monarch's steed tires slower) raises every player's Saddle count at once. It is the lever that keeps Saddle reachable at 2+ players, where the personal Saddle writs are split between monarchs.
- **Personal screens and the full hand (superseded 2026-12-12).** Under the old hand cap of 7, crew-wide no-duplicates drained the P and A pool at about one writ per player per draft. With the sim's default policy (always pick and retire the lightest), personal screens ran dry on island 3 at 3-4 players. The seals rule (§2.5) replaces the question (§7 Q19).
- **Seals pass (2026-12-12): before and after.** `coinfall-sim`, Dusk, whole pack, 1000 reigns of 12 islands. "Before" is the engine at 0120bd7 with the default (swap) policy; "after" has no hand cap, sealed and standing writs, and Greedmarks once per island.

  | | 1p before | 1p after | 2p before | 2p after | 3p before | 3p after | 4p before | 4p after |
  |---|---|---|---|---|---|---|---|---|
  | first island with personal screens over 50% empty | 9 | never | 5 | never | 4 | never | 3 | never |
  | first island with crew screens over 50% empty | 7 | never | 7 | never | 7 | never | 7 | never |
  | `P_card` after island 3 | 197 | 226 | 251 | 317 | 293 | 397 | 326 | 473 |
  | `P_card` after island 6 | 277 | 378 | 324 | 491 | 358 | 602 | 388 | 712 |
  | `P_card` after island 12 | 285 | 532 | 328 | 704 | 361 | 877 | 391 | 1052 |

  - Before, `P_card` stopped at island 7, when every writ had been taken. After, it climbs for the whole reign. That is the Tithe; the effect per pick falls to 0.4-0.5 of a writ by island 12 and near 0 by island 25 (§2.7 table).
  - In a 30-island run, 0 screens of any kind were empty on any island. By island 12, 77-88% of picks seal a held writ again and 61-67% are standing writs; by island 30 it is 99-100% and 90%. `P_card` after island 30: 795 / 1092 / 1394 / 1700 at 1-4 players. The launch set alone (`--set launch`) also has 0 empty screens of every kind at 1-4 players over 12 islands.
  - Personal screens average 3.2-3.3 cards (Wide Table). 47% of personal screens carry a fallback-tier card late in a reign, because only 2 of the 8 standing personal writs are Gems. (Fixed in the spill pass: 5 of 11 are Gems now, and 0% carry one.)
  - Banner thresholds: every Banner is Full by the end of a 12-island reign at every crew size.
- **Spill pass (2026-12-12): before and after.** `coinfall-sim`, Dusk, whole pack, 200 reigns of 30 islands. "Before" is the engine at f5c2de1 with the new realized-effect columns; "after" has Spill and Might, full weight per seal, Crown-paying Greedmarks leaving the pool (Q23) and the 6 Gem standing writs.

  | | 1p before | 1p after | 2p before | 2p after | 3p before | 3p after | 4p before | 4p after |
  |---|---|---|---|---|---|---|---|---|
  | power per pick, island 12 / 30 (before: field only, after cap groups; after: field + Might) | 0.46 / 0.01 | 1.00 / 1.00 | 0.42 / 0.01 | 1.00 / 1.00 | 0.39 / 0.01 | 1.00 / 1.00 | 0.37 / 0.01 | 1.00 / 1.00 |
  | of it field, island 12 / 30 | | 0.28 / 0.14 | | 0.25 / 0.11 | | 0.25 / 0.11 | | 0.25 / 0.10 |
  | weight per pick, island 12 / 30 | 1.90 / 1.01 | 5.14 / 5.13 | 1.81 / 1.01 | 5.18 / 5.18 | 1.74 / 1.01 | 5.19 / 5.19 | 1.70 / 1.01 | 5.13 / 5.17 |
  | `P_card` after island 30 | 790 | 1787 | 1089 | 2633 | 1392 | 3499 | 1698 | 4351 |
  | personal and crew screens with a fallback-tier card, island 12 / 30 | 61% / 65% | 0% / 0% | 63% / 64% | 0% / 0% | 64% / 62% | 0% / 0% | 66% / 66% | 0% / 0% |
  | empty screens of any kind, islands 1-30 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
  | Crown screens (200 reigns) and the share with a fill card | 4105, 92% | 1550, 77% | 7262, 95% | 1879, 80% | 11209, 96% | 2018, 78% | 16312, 97% | 2243, 82% |

  - After the spill pass a pick is one printed effect for the whole reign, in fields while they have room and as Might after; by island 30, 86-90% of it is Might. Every Banner reaches Full; mean ranks past Full at the end of a 30-island reign (1 / 4 players): Yew 13 / 13, Sheaf 0.4 / 0.4, Bastion 37 / 37, Saddle 100 / 112 (best monarch), Camp 24 / 24, Bounty 24 / 24. Sheaf has one standing writ (Keen Sickles), so its rank track barely moves; its power comes from sealed coin writs.
  - Crown screens stop once no Crown is eligible: no Crown screen opens after about island 13, instead of 96% of them being hollow. Greedmarks stay on 19.9-20.1% of screens (coin and gem Greedmarks, the night-multiplier ones and Crown-paying ones while Crowns remain).

---

## 3. Card pool (62 writs)

> **Pass 2 (2026-12-13):** [COINFALL-PASS-2.md](COINFALL-PASS-2.md) is the source for the pool now: 21 writs cut, 9 retuned, 9 rewritten and 13 added (11 built, 2 parked), with the new verbs (season events and island scaling, `top_up`, coin fields, the saddlebag stash, felled trees, the granary, the hit ledger). Its §12 records what was built. The tables below are the first pass; where they disagree, the pass-2 doc and the card TOMLs win.

> **Co-op writs (2026-12-13):** [COINFALL-COOP-CARDS.md](COINFALL-COOP-CARDS.md) holds the cards that need a crew, with the seventh Banner **Kin** (`multiplayer_only`), the crew signal key and the messages kinds 6-14. Its §11 records what was built: Common Purse, Rook Post, Raise the Roof, Even Keel, Hue and Cry, Two-Crown Siege and Lead Rein, plus the host's hit notice for a client's monarch. Changeling Crowns is parked.

**Column key**
- **Diff** (difficulty to build):
  - S = stat tweak;
  - B = behaviour hook;
  - N = new content or new primitives.
- **Scope**:
  - P = personal (applied on the owner's machine);
  - A = area around a monarch (applied on the host);
  - K = kingdom (applied on the host);
  - All = must apply the same on every peer.
- **Set**:
  - **L** = launch set: only CONFIRMED hooks (Greedmarks #61 and #62 also need the threat director's plan, DIFFICULTY D5), stat writes and behaviour hooks; no AUG-HOOKS §14 unknowns; no ScriptableObject writes; no new movement targets; no `Buffable` clones; no new art.
  - **Later** = needs a live check of an INFERRED hook, co-op plumbing (M7), or content from the ecosystem pipeline.
- **Reapply**: per-instance field writes are reapplied on the unit's `OnEnable` / `Character.Promote` / `PayableUpgrade.OnPayableUpgraded`, and prefab writes are restored on campaign exit (section 5.4). This is not repeated in every row.

### 3.1 Banner of the Yew (archers, towers)

| # | Name | Tier | Text | Effect | Hooks | Diff | Scope | Solo | Set |
|---|---|---|---|---|---|---|---|---|---|
| 1 | Fletcher's Due | Copper | Archers draw faster. | `Archer._cooldownReduction` +0.15 (archer cooldown cap group, 35%) | Archer 0x1B0 (C) | S | K | same | **L** |
| 2 | Tall Watch | Copper | Tower archers see further. | `Archer.towerShootRange` ×1.3 | Archer 0x64 (C); `ArrowAttack.get_Range` may cap real reach (I) | S | K | same | **L** |
| 3 | Glancing Shafts | Gem | Arrows glance off and strike again. | `Arrow.canBounce` = true in a post on `Arrow.OnEnable` | Arrow 0x2D, `OnEnable` 0x1BF8D70 (C) | S | K | same | **L** (live check: bounce must not hit our own units) |
| 4 | Red Sky Embers | Gem, Night | Under a blood moon, every arrow burns. | Flag set on `OnRedMoonStart` and cleared on `ClearRedMoon`; while set, `Arrow.OnEnable` post sets `isFireArrow`, `damagePerTick` 1, `damageTicks` 3 | OnRedMoonStart, ClearRedMoon, Arrow 0x2E/0x30/0x34 (C) | B | K | same | **L** (live check: fire vs own farms and forest) |
| 5 | Steady Hand | Copper | More perfect shots. | `perfectArrowProbability` +0.15, capped at 0.6 | Archer 0x78 (C) | S | K | same | **L** (content pass; #6 stays later) |
| 6 | Ember Fletching | Gem | Perfect arrows catch fire. | Perfect shot → fire arrow (as #4) | Arrow (C); telling a perfect shot from the `Archer.Shoot` path (I) | B | K | same | Later |
| 7 | Murder Holes | Gem, Yew+Bastion | Tower archers shoot as if a knight stood by. | Tower archers' `shootCooldownTime` := `shootCooldownWithKnightTime`; counts toward the 35% cap | Archer 0x4C/0x58 (C); telling a tower archer from others (I) | S | K | same | Later |
| 8 | Huntsman's Share | Copper, Yew+Sheaf | Game pays better. | `Deer.numCoinsDropped` +1; at most 6 bonus coins a day ÷ N | Deer 0x20 (C); daily counter | S | K | same | Later |
| 66 | Bowyer's Charter | Crown (gate: Yew 3+ or Archer statue) | Archers shoot further, and more of their arrows fly true. | Archers' `perfectArrowProbability` +0.2 (capped at 0.6, a cap shared with #5 and #48) and `shootRange` ×1.15 | Archer 0x78/0x5C (C); gate via the `GetDeityStatus` readers (C) | S | K | same | **L** |
| 9 | Ashen Vigil | Crown (gate: Yew 3+ or Archer statue) | When the moon bleeds, the towers never break. | During a blood moon: all arrows burn (as #4) and archers' `fleeRange` = 0; Tithe +5 | as #4, Archer 0x60 (C) | B | K | same | **L** (content pass; excluded with #4) |

### 3.2 Banner of the Sheaf (farms, economy)

| # | Name | Tier | Text | Effect | Hooks | Diff | Scope | Solo | Set |
|---|---|---|---|---|---|---|---|---|---|
| 10 | Deep Furrows | Copper | Fields yield more. | `Farmland.coinYield` +1 on live farmland and on `Holder.farmlandPrefab` | Farmland 0x24 (C) | S | K | same | **L** |
| 11 | Another Acre | Copper | Each farmhouse tills one more field. | `Farmhouse.maxFarmlands` +1 | Farmhouse 0x24 (C) | S | K | same | **L** |
| 12 | Keen Sickles | Copper | Farmers work faster. | `Farmer._farmTime`, `_forageTime` ×0.75 | Farmer 0x3C/0x40 (C) | S | K | same | **L** |
| 13 | Harvest Feast | Gem | The first dawn of autumn, every field bursts. | `Farmland.EmpowerFarmland` on every farmland when the season turns to Autumn | `Director.OnSeasonChange`, `EmpowerFarmland` 0x1A8B2F0 (C) | B | K | same | **L** |
| 14 | Tithe Barn | Crown (gate: Sheaf 3+ or Farmer statue) | Fields pay the crown at dawn. | At `OnDayStart`, spawn 1 coin by each monarch per 2 working farmlands, at most 6 per player; does not scale with #10; Tithe +5 | OnDayStart, SpawnCurrency 0x19D1250 (C) | B | K | same | **L** |
| 15 | Winter Larder | Gem | Winter doesn't starve the realm. | `PopulationController.CanSpawnWinterCritters` answers true; berry respawn ×0.5 in winter | OnSeasonChange (C); bush 0x70 (C); whether fields farm in winter (I) | B | K | same | Later |
| 16 | Hearthkeeper's Writ | Copper | The field you stand on at dawn is blessed. | At dawn, `EmpowerFarmland` on the farmland nearest each holder; farmers within 15 u get `_farmTime` ×0.75 while you are near | OnDayStart, EmpowerFarmland (C); proximity sweep | B | A | same | Later (needs the proximity sweep) |

### 3.3 Banner of the Bastion (walls, builders, pikes, knights)

| # | Name | Tier | Text | Effect | Hooks | Diff | Scope | Solo | Set |
|---|---|---|---|---|---|---|---|---|---|
| 17 | Mortared Stone | Copper | Walls are tougher. | `Wall.bonusHitPointsMultiplier` +0.25 on live walls and `Holder.wallPrefabs` / `hornWallPrefabs` (writ cap +60%) | Wall 0x48, upgrade event (C) | S | K | same | **L** |
| 18 | Quick Mortar | Copper | Builders build and mend faster. | `Worker.workSpeedMultiplier` ×1.3; `Wall.repairRate` ×1.5 | Worker 0x44, Wall 0x40 (C) | S | K | same | **L** |
| 19 | Muster Horn | Gem | Knights lead more men. | `Knight._numAdditionalChargeFollowers` +2, `_maxArchers` +1 | Knight 0xA0/0xB0 (C) | S | K | same | **L** |
| 20 | Oath of Spear and Shield | Crown (gate: Bastion 3+ or Knight statue) | The old gods of knight and pike wake. | Knight and Pike blessings through the `GetDeityStatus` postfix plus `ActivateStatueBuffForCollection`; fallback if already active: `Knight._slashCooldown` ×0.8 | 0x1F18A60, 0x1BB8650 (C) | B | All (deity readers) | same | **L** |
| 21 | Hedge of Pikes | Copper | Each wall holds one more pikeman. | `Kingdom.maxPikemenPerWall` +1 | Kingdom 0x58 (C) | S | K | same | **L** (content pass) |
| 22 | Angry Carpenters | Copper, Loud | Builders fight back. | `Worker.canAttack` = true, `attackDamage` raised to the farmer's level; `fleeRange` kept so builders still run from big Greed | Worker 0x12C/0x140/0x3C (C) | S | K | same | Later (live check: builders must not die en masse) |
| 23 | Grudge Stones | Gem | A wall that survives a night of blows hardens. | At dawn, each wall damaged that night gets `bonusHitPointsMultiplier` +0.1 (up to +0.5); resets on upgrade | OnDayStart, `Damageable.ReceiveDamage` filtered to walls (C) | S+B | K | same | Later |
| 24 | Warden's Writ | Gem | Walls near you mend themselves at night. | Dusk to dawn: the wall nearest you (within 12 u) gets `repairRate` ×3; builders within 12 u `workSpeedMultiplier` +50%; restored when you leave | Wall, Worker (C); `OnDayPhaseChange`; proximity sweep | B | A | same | Later |
| 25 | Bellwall | Gem | Rear at a wall: it cannot break for 6 seconds. Once per night. | Owner: a rear near a wall (`Player._rearingTimer`) sends a request; host sets that wall's per-instance `Damageable._isInvulnerable` for 6 s (never the static `InvunerableWalls`) | Player 0x1F0, Damageable 0x100 (C); O→H message | B | P (host side H) | same, no message | Later |
| 26 | The Unbroken Line | Crown (gate: Bastion 3+) | The first wall to crumble each night snaps back. | The first time a night's wall HP falls under `minimumIntactHitPoints`, restore it to max; knights within 15 u get a 10 s cloned `DamageInvulnerability` buff | ReceiveDamage (C), `Buffable.ActivateBuff` with a clone (one buff per type, I) | B | K | same | Later |
| 27 | Tantrum Walls | Crown, Loud | A wall that breaks bursts outward. | A wall at 0 HP deals heavy damage to the Greed within 3 u | ReceiveDamage (C); radius-damage helper and a burst effect | N | K | same | Later (content) |

### 3.4 Banner of the Saddle (monarch and steed, mostly personal)

| # | Name | Tier | Text | Effect | Hooks | Diff | Scope | Solo | Set |
|---|---|---|---|---|---|---|---|---|---|
| 28 | Long Stride | Copper | Your steed tires slower. | All four stamina rates (walk, run, glide, stand) ×0.7, so which one is read does not matter; reapply on `Player.Ride` | Steed 0x17C-0x188, Ride 0x1DD5CB0 (C) | S | P | same | **L** |
| 29 | Open Hand | Copper | You pay faster. | `Player.timeBetweenCoins`, `timeBeforeTransaction` ×0.6 | Player 0x40/0x48 (C) | S | P | same | **L** |
| 30 | Herald's Spurs | Gem | Your steed's power returns twice as fast and costs no stamina. | On every ability of your steed: `SteedAbility._cooldown` ×0.5, `_staminaCost` = 0; a `DropCoins` steed has `_numCoinsDropped` capped at 3 per use | SteedAbility 0x2C/0x20, DropCoins 0x60 (C) | S | P | same | **L** |
| 31 | Fresh Legs | Copper | Your steed recovers quickly. | `tiredDuration`, `eatDuration` ×0.5 | Steed 0x1C0/0x1B4 (C) | S | P | same | **L** (content pass; the engine keeps it off a screen with #30 held) |
| 32 | Borrowed Gait | Gem, Loud | Each dawn your steed learns another steed's trick. | At dawn, add one ability from an allow-list of `SteedAbility` subclasses (for example Spit, Wheelie, Glide) to the ridden steed; it replaces yesterday's | `Steed.steedAbilities` 0x400 (C); adding an ability at runtime (I) | N | P | same | Later |
| 33 | Coin Comet | Gem, Loud | Hold pay while galloping to hurl a coin far ahead. | A long press while galloping throws one coin about 12 u forward; it can recruit a vagrant it hits but never pays a payable; once every 3 s | `UpdatePayState` 0x1DDEFC0 (C); a coin launch (new) | N | P | same | Later |
| 34 | Courier's Crown | Crown (gate: Saddle 3+ personal) | Your steed rallies the units it passes. | A second ability: `BuffUnitsSteedAbility` with a cloned MovementSpeed buff, added to the steed | Steed abilities (I), Buffable (I) | N | P | same | Later |
| 35 | Herald's Gallop | Gem | Gallop past a unit carrying coins and it pays its taxes on the spot. | Archers, builders and farmers within 2 u of a galloping monarch call `TryToPayTaxes` | `Wallet.TryToPayTaxes` 0x211E060 (C); how payment reaches the monarch (I) | B | P (host side H) | same | Later |

### 3.5 Banner of the Camp (vagrants, recruitment, population)

| # | Name | Tier | Text | Effect | Hooks | Diff | Scope | Solo | Set |
|---|---|---|---|---|---|---|---|---|---|
| 36 | Open Gates | Copper | More wanderers seek your court. | `BeggarCamp.maxBeggars` +1 per camp (+1 more per player beyond 2); `spawnInterval` ×0.75 | BeggarCamp 0x20/0x24 (C) | S | K | +1 | **L** |
| 37 | Hand-Me-Downs | Gem | Some recruits arrive already holding a tool. *(Built 2026-12-15 with 30%: COINFALL-PASS-2 §12, with Ragged Riders #143 and Poorhouse #144.)* | 25% of recruits get `Character.Promote(tool)` again at once with a random tool among bow, hammer and scythe; at most 3 a day ÷ N | post on `Beggar.HandleOnPickupPlayerCurrency` 0x1E2EEE0, `Promote(tool)` 0x2462B30 (C) | B | K | same | **L** |
| 67 | Royal Muster | Crown (gate: Camp 2+) | The crown's call fills every camp. | `BeggarCamp.maxBeggars` +2 per camp and `spawnInterval` ×0.6 (floor ×0.5 from all sources, §2.5); `power_weight` 5, not 10, because recruits it brings already count in `P_army` (count once, §2.7) | BeggarCamp 0x20/0x24 (C) | S | K | same | **L** |
| 38 | Self-Hire | Copper | At dawn, one vagrant per camp hires themselves. | At `OnDayStart`, the beggar nearest each camp is promoted to villager | OnDayStart, `Promote(tag)` 0x2462670 (C); which beggar belongs to which camp (nearest, I) | B | K | same | Later |
| 39 | Chain Gang | Gem | Recruit a vagrant and the one beside them joins too. | After a recruit, the nearest other vagrant within 3 u is promoted too, once per coin | post on `HandleOnPickupPlayerCurrency` (C) | B | K | same | Later |
| 40 | Press Gang | Gem | Vagrants you call come armed. | A vagrant you recruit is promoted with the nearest stocked shop's tool, and that shop item is used up | HandleOnPickupPlayerCurrency (player argument I); shop item consumption path (I) | B | P (host side H) | same | Later |

### 3.6 Banner of the Bounty (Greed hunting, portals)

| # | Name | Tier | Text | Effect | Hooks | Diff | Scope | Solo | Set |
|---|---|---|---|---|---|---|---|---|---|
| 41 | Portal Breakers | Copper | Knights hit portals harder. | `Knight._portalDamage` ×1.5 | Knight 0x58 (C) | S | K | same | **L** |
| 42 | Slow Mend | Gem | Broken portals take longer to return. | `Portal.rebuildDays` +2, a field write only (never `PortalData.rebuildTimeRemaining`, which is saved); Tithe +5 | Portal 0x80 (C) | S | K | same | **L** |
| 43 | Gem Hound | Gem | A crumbling portal leaves a gem. | Post on `Portal.Crumble`: the host spawns 1 gem there; the TOML caps it at 2 an island ÷ N (the verb's cap; a per-portal counter is not a verb) | Crumble callers checked (C, AUG-HOOKS §15.1: host via `HandleOnDeath`, gate on `HasWorldAuth`; serpent portals need `Kingdom.RemovePortal`), SpawnCurrency (C) | B | K | same | **L** (content pass) |
| 44 | Bounty Coin | Copper | Slain Greed sometimes drop coin. | 20% per Greed killed: 1 coin at its death point, at most 8 a night ÷ N | `ReceiveDamage` filtered to Enemy deaths (death detection I) | B | K | same | Later |
| 45 | Outrider's Mark | Gem, Saddle+Bounty | Ride past a portal by day and its next wave comes slower. | `Portal._spawnInterval` ×2 for that portal until dawn | UpdateActionState (O), Portal 0x13C (C) | B | P (host side H) | same | Later |
| 46 | Greedbane Vow | Crown (gate: a portal destroyed on this island) | Every portal you break hardens the realm. | Per portal destroyed on this island: arrow `hitDamage` +1 and knight wallet capacity +1 (knight armour is coins, I), up to +3; resets on a new island | Arrow 0x24 (C), Knight wallet (I), Crumble (C signature) | B | K | same | Later |
| 47 | Sworn Errand | Gem, Quest | Break a portal with two crowns present: the realm is rewarded. | A portal crumbles with 2+ monarchs within 20 u → an immediate Crown screen for everyone | Crumble (C signature); proximity | B | K | you within 10 u | Later |

### 3.7 Crew writs (co-op; most are multiplayer-only)

| # | Name | Tier | Text | Effect | Hooks | Diff | Scope | Solo | Set |
|---|---|---|---|---|---|---|---|---|---|
| 48 | Night Watch | Gem | One crown keeps the watch each night. | The host names a rotating Watch each night: archers within 15 u of the Watch get `perfectArrowProbability` +0.2 (0.6 cap, §2.5); 3 coins at dawn if no wall fell | Archer 0x78 (C); wall tracking; `InterfaceOverlay.AddNotification` | B | K | you are always the Watch, reward 2 | Later |
| 49 | Two Flanks | Gem | Hold both flanks and every archer sees further. | At night, with a monarch outside the castle on each side: archer `shootRange`, `towerShootRange` +25%; latched once per night phase | Archer 0x5C/0x64 (C); sweep | S+B | K | the bonus goes to the flank you are not on | Later |
| 50 | Stand Together | Crown | Crowns that stand together do not fall. | Once per island, the first crown loss of a monarch who has another monarch within 6 u is cancelled; they are knocked back and immobilized for 2 s | pre-hook on `Player.LoseCrown` with host confirmation; the any-crown-loss rule in `rules.rs` | B | K | once per reign | Later (§7 Q4) |
| 51 | Shared Charge | Gem | Your steed's call echoes through your companion's. | Activating your steed ability within 12 u of another monarch fires theirs too, at no cost; an echo is never echoed again | post on `SteedAbility.Activate` 0x20171A0 (C); O→O message | B+N | P | multiplayer only | Later |
| 52 | Marked Gem | Greedmark, Quest | A marked gem must change hands every dawn. | One monarch carries a marked gem; the same holder at 2 dawns in a row → that night is a forced Surge (director event, §2.7); once everyone has held it → a free Crown screen | director forced Surge (DIFFICULTY §4.1); gem tracking (new) | N | K | multiplayer only | Later |
| 53 | Swap Meet | Copper | At dawn, the richest monarch tosses coins to the poorest. | The host compares the wallet counts clients send; 3 coins come out of the richest wallet (on its owner's machine) and are spawned by the poorest | `SendWalletCurrencyCount`, `RemoveCurrency`, SpawnCurrency (C) | B | K | multiplayer only | Later |
| 54 | Muster Bell | Gem | When every crown rings the bell, the kingdom rallies. | At dusk, if every monarch is in the castle radius: knights and archers get a 40 s attack-cooldown buff | `Buffable.ActivateBuff` with a clone (I); OnDayPhaseChange | B | K | you at the castle | Later |
| 55 | Borrowed Writ | Gem | Copy a writ a companion holds. | Duplicates one of a teammate's personal Copper or Gem writs onto you (the only duplicate allowed) | draft state only | B | P | multiplayer only | Later |

### 3.8 Realm writs (statues, hermits, critters, sea)

| # | Name | Tier | Text | Effect | Hooks | Diff | Scope | Solo | Set |
|---|---|---|---|---|---|---|---|---|---|
| 56 | Statue Gossip | Gem | Wake one god and its neighbour stirs. | On `Statue.Pay`, one random other deity answers Activated for this island through the postfix | Statue.Pay 0x1FF6520, GetDeityStatus postfix (C); the save-slot UI may show it (cosmetic) | B | All | same | Later |
| 57 | Hermit's Apprentice | Crown (gate: a hermit housed) | One hermit's craft is yours without the hermit. | Choose one `HermitType` upgrade (Ballista or Fire): it is unlocked | `Payable.IsLocked` / `IsLockedForPassenger` (behaviour I) | B | All | same | Later |
| 58 | Golden Stag | Gem, Loud | Once per island, a shining stag runs through the woods. | One deer per island is recoloured gold and faster; it drops 8 coins and 1 gem | Deer 0x20/0x24 (C), SetCurrentLand; palette recolour | B+N | K | same | Later (content) |
| 59 | Bouncing Bullion | Copper, Loud | Coins bounce. | Dropped coins bounce up to 3 times before settling; never into water | pooled `DroppableCurrency` physics (untraced) | N | All | same | Later (content) |
| 60 | Stowaway Hen | Copper, Loud | A hen boards the boat and lays a coin each dawn. | A critter by the dock spawns 1 coin at dawn until you sail | OnDayStart, SpawnCurrency (C); critter placement | N | K | same | Later (content) |

### 3.9 Greedmarks and Meta (draft-rule writs)

| # | Name | Tier | Text | Effect | Hooks | Diff | Scope | Solo | Set |
|---|---|---|---|---|---|---|---|---|---|
| 61 | Greed's Wager | Greedmark | Tonight Greed surges. Lose no wall and a Crown screen waits at dawn. | On pick, the threat director re-plans tonight as a forced Surge and re-sends the forecast (§2.7); at the next dawn, no wall lost → a Crown screen with gates waived once | director forced Surge (DIFFICULTY §4.1), wall `Damageable` tracking (C) | B | K | same | **L** |
| 62 | Many-Crowned Toll | Greedmark | Greed hungers for a crowded realm. | An immediate extra Crown screen for every player; the director's `m_night` ×1.15 for the rest of the island, the same at every crew size (§2.7) | draft + director night plan | B | K | same | **L** |
| 63 | Mystery Purse | Greedmark | Two writs, sight unseen. Two hard nights follow. | Grants 2 random writs of the screen's tier (never on a Crown screen); tonight and tomorrow night are forced Surges (§2.7) | director forced Surge (DIFFICULTY §4.1) | B | K | same | Later |
| 64 | Loaded Bones | Copper, Meta | One more free reroll at every draft. | +1 free reroll at every draft | draft only | S | P | same | **L** (content pass) |
| 65 | Council at Dawn | Copper, Meta | Gather at the throne and the lots run deep. | If every monarch is in the castle radius when a draft opens, personal screens show 4 writs | draft only | B | K | you at the castle | Later |

Sections 3.1-3.9 have 67 rows (§3.10 adds 64 more, #68-#131). Cards #61-65 are draft-system writs, so the effect pool is 62: the 60 asked for plus two stat-tweak launch Crowns (#66 Bowyer's Charter, #67 Royal Muster, listed in their Banner tables), added so the launch set can fill a Crown screen with Crowns (§2.3). They need no new art. **The launch set is 24 writs**, marked **L**:
- Yew 5, Sheaf 5, Bastion 4, Saddle 3, Camp 3, Bounty 2, Greedmark 2.
- 4 Crown writs (Tithe Barn, Oath of Spear and Shield, Bowyer's Charter, Royal Muster).
- 3 personal writs (all Saddle).

That set was too thin: `coinfall-sim` showed personal screens empty 81-96% of the time at 1-4 players, the crew pool running out on island 3, Greedmarks on about 7-14% of screens instead of 20% (both were taken), and Bastion, Camp and Bounty unable to reach Full (Saddle not even Raised at 2+ players). The content pass (§3.10) brings the launch set to **86 writs**:
- by first Banner: Yew 10, Sheaf 13, Bastion 9, Saddle 21, Camp 7, Bounty 11; Greedmark 12; Meta 3 (no Banner);
- 7 Crown writs (§2.3);
- 23 personal and 13 area writs on the personal screens.
- The spill pass (§2.5) adds 5 launch standing writs (#132-#136), so the launch set is **91 writs**: Yew 10, Sheaf 13, Bastion 10, Saddle 24, Camp 7, Bounty 12 by first Banner; 26 personal writs.

Solo runs pay for the wider pool in Banner rates: with 21 personal Saddle writs competing for 7 hand slots (the hand cap of that pass, removed by the seals pass, §2.5), a solo monarch's Saddle reaches Raised in 64% of 3-island launch-set reigns (99% before, when all 3 Saddle writs were always taken), and Sheaf Full drops from 88% to 47%.

### 3.10 Content pass (2026-12-12)

Sized with `coinfall-sim` (§2.9, and the tables in the commit report). Every writ uses only verbs the validator has today; every new field is in `crates/kmp-coinfall/data/fields.txt` and checked against the dump. **L** only where every hook it needs is CONFIRMED in AUG-HOOKS (fields: §1-§7 rows labelled CONFIRMED; events: §9 and §15). Rows #5, #9, #21, #22, #31, #43 and #64 above were written up in the same pass. Names and text are our own (AUG-MECHANICS §11).

| # | Name | Tier | Banner | Text | Effect | Hooks | Scope | Set |
|---|---|---|---|---|---|---|---|---|
| 68 | Short Rein | Copper | Saddle | Your steed rears again sooner. | `Steed.rearingCooldown` ×0.5 | Steed 0x1A4 (C) | P | **L** |
| 69 | Full Manger | Copper | Saddle | A fed steed stays fresh twice as long. | `Steed.wellFedDuration` ×2 | Steed 0x1BC (C) | P | **L** |
| 70 | Quick Graze | Copper | Saddle | Your steed eats its fill in half the time. | `eatDelay`, `eatFullStaminaDelay` ×0.5 | Steed 0x1AC/0x1B0 (C) | P | **L** |
| 71 | Hidden Reserve | Copper | Saddle | A tired steed finds its reserve more often. | `reserveProbability` +0.25 (max 1) | Steed 0x190 (C) | P | **L** |
| 72 | Long Charge | Gem | Saddle | Your steed's power lasts half again as long. | `SteedAbility._duration` ×1.5 | SteedAbility 0x24 (C) | P | **L** |
| 73 | Patient Purse | Copper | Saddle | Your offer waits longer before you take it back. | `Player.timeBeforeCancel` ×2 | Player 0x4C (C) | P | **L** |
| 74 | Relic Keeper | Gem | Saddle | Your item of power recovers sooner. | `ItemOfPower._itemCooldown` ×0.7 | ItemOfPower 0x20 (C); not saved (the save keeps only `itemOfPowerStatuses`, an unlock status array) | P | **L** |
| 75 | Light Burden | Copper | Saddle | Your steed's power costs half the stamina. | `SteedAbility._staminaCost` ×0.5 | SteedAbility 0x20 (C) | P | **L** |
| 76 | Dawn Alms | Copper | Sheaf | At dawn, a coin waits at your feet. | `day_start`: 1 coin at the holder, 1 a day per player | OnDayStart, SpawnCurrency (C) | A | **L** |
| 77 | Moonspoil | Gem, Night | Bounty | When the moon bleeds, three coins fall at your feet. | `red_moon_start`: 3 coins at the holder, 3 a night per player | OnRedMoonStart (C), SpawnCurrency (C) | A | **L** |
| 78 | Winter Stores | Copper | Sheaf | When winter comes, four coins wait at your feet. | `season_winter`: 4 coins, 4 an island per player | OnSeasonChange, SpawnCurrency (C) | A | **L** |
| 79 | Autumn Purse | Copper | Sheaf | When autumn comes, three coins wait at your feet. | `season_autumn`: 3 coins, 3 an island per player | OnSeasonChange, SpawnCurrency (C) | A | **L** |
| 80 | Dusk Penny | Copper | Bastion | At dusk, a coin for the night's repairs falls at your feet. | `dusk`: 1 coin, 1 a day per player | OnDayPhaseChange, SpawnCurrency (C) | A | **L** |
| 81 | Lucky Dawn | Gem | Bounty | Now and then a dawn leaves a gem at your feet. | `day_start`, chance 0.15: 1 gem, 1 an island per player | OnDayStart, SpawnCurrency (C) | A | **L** |
| 82 | Blessed Furrow | Copper | Sheaf | At dawn, the field nearest you is blessed. | `day_start`: `EmpowerFarmland` on the farmland nearest the holder; excluded with #16 | OnDayStart, EmpowerFarmland (C) | A | **L** |
| 83 | Royal Stable | Crown (gate: personal Saddle 3+) | Saddle | Your steed is fit for a king: it tires less, and its power returns sooner. | walk and run stamina ×0.75; `SteedAbility._cooldown` ×0.75 | Steed, SteedAbility (C) | P | **L** |
| 84 | Wide Table | Gem, Meta | none | Your screens show four writs. | `draft_rule` screen size 4 (personal screens) | draft only | P | **L** |
| 85 | Bleeding Gem | Gem, Night | Bounty | Some blood moons drop a gem at your feet. | `red_moon_start`, chance 0.5: 1 gem, 1 an island per player | OnRedMoonStart, SpawnCurrency (C) | A | **L** |
| 86 | Breaker's Share | Copper | Bounty | When a portal crumbles, three coins fall at your feet. | `portal_crumble`: 3 coins, 6 an island per player | Crumble callers (C, §15.1), SpawnCurrency (C) | A | **L** |
| 87 | Fleet Hooves | Copper | Saddle | Your steed runs a little faster. | `Steed.walkSpeed`, `runSpeed` ×1.1 | fields (C); monarch speed from them (I) | P | Later |
| 88 | Forest Trail | Copper | Saddle | The woods slow your steed less. | `Steed.forestSpeedMultiplier` ×1.3 | field (C); effect on speed (I) | P | Later |
| 89 | Deep Pockets | Copper | Saddle | Your purse holds more. | `Wallet.TotalCapacity` +200 | which cap binds is open (AUG-HOOKS §14) | P | Later |
| 90 | Landfall Purse | Copper | Saddle | On each new shore, five coins wait at your feet. | `land`: 5 coins, 5 an island per player | `SetCurrentLand` is a level load, not a landing (§15.4, I) | A | Later |
| 91 | Stand Fast | Copper | Yew | Archers hold their ground longer. | `Archer.fleeRange` ×0.7 | Archer 0x60 (C) | K | **L** |
| 92 | Light Quivers | Copper | Yew | Archers move quicker. | `Archer.walkSpeed`, `runSpeed` ×1.2 | Archer 0x90/0x94 (C) | K | **L** |
| 93 | Rich Loam | Gem | Sheaf | Blessed fields pay one coin more. | `Farmland._empowerExtraCoins` +1, live and prefab | Farmland 0x70 (C) | K | **L** |
| 94 | Pitchfork Muster | Copper, Loud | Sheaf | Farmers fight back. | `Farmer._canAttack` = true, `_attackDamage` +1 (tuned live) | Farmer 0xFC/0x108 (C) | K | Later (live check, as #22) |
| 95 | Hasty Hands | Copper | Bastion | Builders hurry to the work. | `Worker.walkSpeed`, `runSpeed` ×1.25 | Worker 0x30/0x34 (C) | K | **L** |
| 96 | Keen Blades | Gem | Bastion+Bounty | Knights strike harder. | `Knight._attackDamage` +1 | Knight 0x54 (C) | K | **L** |
| 97 | Greased Winches | Copper | Bastion | Catapults wind faster. | `Catapult.crankRate` ×1.3 | Catapult 0x50 (C) | K | **L** |
| 98 | Oiled Ballistas | Gem | Yew+Bastion | Ballistas reload faster. | `Ballista.reloadWork` ×0.7 | Ballista 0x5C (C) | K | **L** |
| 99 | Watchful Knights | Copper | Bounty | Knights spot Greed from further. | `Knight._awarenessRange` ×1.3 | Knight 0x5C (C) | K | **L** |
| 100 | Rolling Charges | Copper | Bounty | Bombs roll faster to the portal. | `Bomb.perWorkerRollSpeed` ×1.3 | Bomb 0x140 (C) | K | **L** |
| 101 | Siegebreaker's Charter | Crown (gate: Bounty 3+ or a portal destroyed) | Bounty | Knights who march on portals strike faster and harder. | `Knight._attackCooldownReduction` +0.2 (max 0.5), `_portalDamage` ×1.25 | Knight 0x64/0x58 (C) | K | **L** |
| 102 | Coin-Sharp Eyes | Copper | Camp | Wanderers spot a thrown coin from further. | `Beggar.coinSpotRange` ×1.5 | Beggar 0x28 (C) | K | **L** |
| 103 | Eager Wanderers | Copper | Camp | Wanderers hurry to your coin. | `Beggar.walkSpeed` ×1.25 | Beggar 0x20 (C) | K | **L** |
| 104 | Busy Hearths | Gem | Camp | Houses send out new citizens sooner. | `CitizenHousePayable._cooldownOfSpawning` ×0.7 | CitizenHousePayable 0x140 (C) | K | **L** |
| 105 | Smooth Roads | Gem | Saddle | Every monarch's steed tires slower. | walk and run stamina ×0.85 on every monarch's steed (§2.9) | Steed (C) | All | **L** |
| 106 | Greed's Loan | Greedmark | none | A gem for every monarch now. Tonight Greed surges. | forced Surge tonight; 1 gem by each monarch on the pick | director (DIFFICULTY §4.1), SpawnCurrency (C) | K | **L** |
| 107 | Gilded Bait | Greedmark | none | Eight coins at every monarch's feet. Tonight Greed surges. | forced Surge tonight; 8 coins by each monarch on the pick | as #106 | K | **L** |
| 108 | Hold the Gate | Greedmark | none | Tonight Greed surges. Lose no wall and two gems wait for every monarch at dawn. | forced Surge tonight; next dawn, no wall lost → 2 gems by each monarch | as #106, wall tracking as #61 | K | **L** |
| 109 | Long Hunger | Greedmark | none | Greed grows hungrier for the rest of the island. The crew drafts a Crown now, gates waived. | `m_night` ×1.1 to the end of the island; a crew Crown screen now | director night plan | K | **L** |
| 110 | Two Dark Nights | Greedmark | none | Greed surges tonight and tomorrow night. The crew drafts a Crown now, gates waived. | forced Surge for 2 nights; a crew Crown screen now | director | K | **L** |
| 111 | Hungry Dark | Greedmark | none | Greed grows hungrier for the rest of the island. Ten coins at every monarch's feet. | `m_night` ×1.1 to island end; 10 coins by each monarch | director, SpawnCurrency (C) | K | **L** |
| 112 | Deep Reserve | Copper | Saddle | Your steed's reserve runs deeper. | `Steed.reserveStamina` ×1.5 | Steed 0x18C (C) | P | **L** |
| 113 | Second Look | Gem, Meta | none | Two more free rerolls at every draft. | `draft_rule` free rerolls +2 | draft only | P | **L** |
| 114 | Shard Finder | Gem | Bounty | When a portal crumbles, you may find a gem at your feet. | `portal_crumble`, chance 0.5: 1 gem, 1 an island per player | as #86 | A | **L** |
| 115 | Autumn Blessing | Copper | Sheaf | When autumn comes, the field nearest you is blessed. | `season_autumn`: `EmpowerFarmland` nearest the holder | OnSeasonChange, EmpowerFarmland (C) | A | **L** |
| 116 | Moonlit Pace | Copper, Night | Saddle | By night your steed tires slower. | window dusk → dawn: walk and run stamina ×0.6 | `Kingdom.OnDayEnd`, `OnDayStart` (C, every peer, §9; §2.9) | P | **L** |
| 117 | Sunlit Road | Copper | Saddle | By day your steed tires slower. | window dawn → dusk: walk and run stamina ×0.75 | as #116 | P | **L** |
| 118 | Moon-Mad Steed | Gem, Night | Saddle | Under a blood moon your steed's power returns twice as fast. | blood-moon window: `SteedAbility._cooldown` ×0.5 | the blood-moon edge on a client's machine (I) | P | Later |
| 119 | Frost Gem | Gem | Sheaf | When winter comes, a gem waits at your feet. | `season_winter`: 1 gem, 1 an island per player | OnSeasonChange, SpawnCurrency (C) | A | **L** |
| 120 | Levy of Bows | Copper | Camp+Yew | Now and then a recruit arrives holding a bow. | `beggar_recruited`, chance 0.15: `Promote(bow)`, 2 a day ÷ N | as #37 (C) | K | **L** |
| 121 | Patient Camps | Copper | Camp | Wanderers linger at camp longer. | `BeggarCamp.hungerInterval` ×1.5 | field (C); what hunger does (I) | K | Later |
| 122 | Greed's Ledger | Greedmark | none | Tonight Greed surges. You draft a Crown now, gates waived. | forced Surge tonight; a Crown screen for the picker now | director | K | **L** |
| 123 | Deep Hunger | Greedmark | none | Greed grows much hungrier for the rest of the island. Two gems for every monarch now. | `m_night` ×1.15 to island end; 2 gems by each monarch | director, SpawnCurrency (C) | K | **L** |
| 124 | Kindly Crown | Copper | Camp | A vagrant you recruit sometimes hands a coin back. | `beggar_recruited`, chance 0.5: 1 coin at the recruiter, 3 a day per player | the recruiting player (I, as #40) | A | Later |
| 125 | Grim Reaping | Greedmark | none | Greed surges tonight and tomorrow night. Lose no wall tonight and three gems wait for every monarch at dawn. | forced Surge for 2 nights; next dawn, no wall lost → 3 gems by each monarch | as #108 | K | **L** |
| 126 | Cracked Seal | Greedmark | none | Greed surges for three nights. Every monarch drafts a Crown now, gates waived. | forced Surge for 3 nights; a Crown screen for every monarch now | director | K | **L** |
| 127 | Proud Rearing | Copper | Saddle | Your steed's rear lasts longer. | `Steed.rearingDuration` ×1.5 | Steed 0x1A0 (C) | P | **L** |
| 128 | Morning Spurs | Copper | Saddle | By day your steed's power returns sooner. | window dawn → dusk: `SteedAbility._cooldown` ×0.75 | as #116 | P | **L** |
| 129 | Lantern Saddle | Copper, Night | Saddle | By night your steed's power costs half the stamina. | window dusk → dawn: `SteedAbility._staminaCost` ×0.5 | as #116 | P | **L** |
| 130 | Harvest Gem | Gem | Sheaf | When autumn comes, you may find a gem at your feet. | `season_autumn`, chance 0.5: 1 gem, 1 an island per player | OnSeasonChange, SpawnCurrency (C) | A | **L** |
| 131 | Easy Rest | Copper | Saddle | Your steed rests easier standing still. | `Steed.standStaminaRate` ×0.5 | Steed 0x188 (C) | P | **L** |
| 132 | Swift Steel | Gem | Bounty | Knights swing again sooner. | `Knight._slashCooldown` ×0.8, standing (fade 0.5); new cap group `knight_slash_cooldown` ×0.5 (spill pass) | Knight 0x48 (C) | K | **L** |
| 133 | Steady Toil | Gem | Bastion | Builders work a steady fifth faster. | `Worker.workSpeedMultiplier` ×1.2, standing (fade 0.5) | Worker (C, as #18) | K | **L** |
| 134 | Deep Breath | Gem | Saddle | Your steed tires a fifth slower, walking or running. | walk and run stamina ×0.8, standing (fade 0.6) | Steed (C) | P | **L** |
| 135 | Swift Return | Gem | Saddle | Your steed's power returns a quarter sooner. | `SteedAbility._cooldown` ×0.75, standing (fade 0.6) | SteedAbility (C, as #128) | P | **L** |
| 136 | Stout Heart | Gem | Saddle | Your steed shakes off weariness and eats faster. | `Steed.tiredDuration`, `eatDuration` ×0.6, standing (fade 0.6) | Steed (C, as #31) | P | **L** |

Notes:
- Coin and gem generators keep §2.5's rule: every one has a cap, per player for area writs and Greedmark payouts (each monarch gets their own), divided by N for kingdom writs.
- No writ shrinks waves or touches portal spawning (§2.7).
- Numbers are first guesses, refit with the director (C12).

### 3.11 Banner thresholds

| Banner | Raised (3) | Full (5) | Launch? |
|---|---|---|---|
| Yew | Archer blessing (postfix; read in `Archer.Shoot` / `PlayerShoot`); fallback `coinPickupRange` ×2 | arrow `hitDamage` +1 (post on `Arrow.OnEnable`) | L |
| Sheaf | Farmer blessing (postfix; read in `Farmhouse.CurrentMaxFarmlands` / `Update` and winter critters); fallback berry bush `coinYield` +1 | monarchs' `overflowCoinsWaterProbability` = 0 | L |
| Bastion | Worker blessing (postfix; read in `Wall.GetTotalMaxHitPoints`); fallback `repairRateAboveMax` ×2 | `Wall.repairRate` ×2 at night | L |
| Saddle (personal count) | your steed's walk and run speed ×1.15 by day (`OnDayPhaseChange`) | your steed never tires inside your borders (clamp `set_Stamina`; never the `DebugInfiniteStamina` flag) | Raised L, Full later |
| Camp | camp `spawnInterval` ×0.75 | one free recruit per dawn (#38's effect) | Raised L, Full later |
| Bounty | a destroyed portal spawns `2 + island` coins per player at the castle (pass 2) | portal `rebuildDays` +1 more, and a gem per crumble (as #43) | later (the Crumble check is done, AUG-HOOKS §15.1; the bonuses themselves are not built) |

**Ranks past Full (spill pass, 2026-12-12).** One rank per 6 Might of that Banner (§2.5 "Spill and Might"), no last rank. Each rank adds one step of the Banner's uncapped bonus. Integer fields (damage) grow in whole points, with the fraction rolled as a chance per hit. A step that meets a real game cap goes to the Crown's Edge. Numbers are first guesses for the balance soak (C12); none is built yet (C4 and later).

| Banner | Bonus per rank (soft axis) | Real cap it can meet, and where the step goes |
|---|---|---|
| Yew | arrows deal +0.1 damage (`Arrow.hitDamage`, post on `Arrow.OnEnable`) | none |
| Sheaf | ½ coin a dawn, paid as whole coins and shared out over the monarchs (÷N, rounded up) | the bag (about 40-50 coins, not the 1000-coin wallet; pass 2): a purse at 45 or more sends that day's share to the Edge, or into the stash when the monarch has one (stash routing not built yet) |
| Bastion | walls +4% hit points (`Wall.bonusHitPointsMultiplier`, outside the writs' +60% cap group) | none |
| Saddle (each monarch's own ranks plus the kingdom's) | archers and knights near that monarch deal +0.05 damage (the proximity sweep, §5.2) | none |
| Camp | ¼ free recruit a dawn (#38's effect), shared out over the monarchs | no vagrant to recruit (unit counts): that dawn's recruit goes to the Edge |
| Bounty | knights deal +0.1 damage and +5% portal damage (`Knight._attackDamage`, `_portalDamage`) | none |
| Crown's Edge (overflow) | every archer, knight and pikeman deals +0.05 damage | none |

Greed answers ranks the same way it answers writs: their seals already carry full weight (§2.7), and a Banner's tags steer the director's purchases toward the kinds that counter it (§2.7 "Banners steer what Greed sends").

### 3.12 Seals per writ (2026-12-12)

> Pass 2 (2026-12-13) changed this list: the cut writs are gone (Patient Purse, Moonlit Pace, Sunlit Road, Morning Spurs, Easy Rest, Levy of Bows, Dusk Penny, Autumn Purse, Stout Heart, ...), and the new or rewritten seals are Deep Pockets 4, Twin Rings 2, Pauper's Dawn (Dawn Alms) 2, Winter Stores 2, Winter Larder 2, Landfall Purse 2, Grave Silver 2, Fat Game 2, Goldsmith's Press 2, Breaker's Share 2, Moonspoil 2. Seal values may now be a list per seal (`[12, 25, 40, 60]`). See COINFALL-PASS-2.md §12.

The stacking rule each writ prints (§2.5). Every writ not listed is unique: every Crown and Greedmark, every switch, gem generator and blessed-field writ, and the later set. Card faces show the seal marks (§4.1).

**Standing (24 since the spill pass, no last seal).** The field effect climbs toward 2× the printed one at fade 0.5, and 2.5× at fade 0.6; every seal past that, and anything a full cap group clips, spills into Might (§2.5), so a standing writ is always offerable. (Until the spill pass the validator required its groups never to bind, `check_standing_groups`; that rule is gone.)
- Personal (8 at the seals pass, 11 now): Open Hand (#29), Full Manger (#69), Quick Graze (#70), Hidden Reserve (#71), Deep Reserve (#112), Proud Rearing (#127), all fade 0.5 or 0.6; Long Charge (#72) and Relic Keeper (#74), Gems, fade 0.6.
- Kingdom (13): Keen Sickles (#12), Stand Fast (#91), Light Quivers (#92), Hasty Hands (#95), Greased Winches (#97), Watchful Knights (#99), Rolling Charges (#100), Coin-Sharp Eyes (#102), Eager Wanderers (#103), and four Gems: Oiled Ballistas (#98), Busy Hearths (#104, sealed 2 until the spill pass), Swift Steel (#132) and Steady Toil (#133).
- Personal Gems added in the spill pass: Deep Breath (#134), Swift Return (#135), Stout Heart (#136), so personal screens hold 5 standing Gems (the shortage: 47% of late personal screens carried a Copper fill).

**Sealed (32; Busy Hearths stands since the spill pass).** The number is the last seal; the effect is that many times the printed one, clipped by cap groups.
- Kingdom and all scope: Fletcher's Due 2, Tall Watch 2, Steady Hand 2, Deep Furrows 2, Another Acre 3, Mortared Stone 2, Quick Mortar 2, Muster Horn 2, Hedge of Pikes 2, Open Gates 2, Hand-Me-Downs 2, Portal Breakers 2, Rich Loam 2, Keen Blades 3, Levy of Bows 2, Smooth Roads 3 (all scope).
- Personal: Long Stride 3, Fresh Legs 2, Loaded Bones 2 (2 extra free rerolls at most), Short Rein 2, Patient Purse 2, Light Burden 2, Moonlit Pace 2, Sunlit Road 2, Morning Spurs 2, Easy Rest 2.
- Area coin generators (amount and cap times the seals): Dawn Alms 3 (3 coins a day), Dusk Penny 3, Winter Stores 3 (12 an island), Autumn Purse 3 (9 an island), Moonspoil 2 (6 a night), Breaker's Share 2 (12 an island).

Several sealed writs share a group and reach its cap before their last seal. The engine stops offering a seal there; a seal that is only partly clipped spills the clipped part into Might. Examples: steed stamina (Long Stride, Moonlit Pace, Sunlit Road, Smooth Roads, Royal Stable), steed power cost (Light Burden, Lantern Saddle), archer cooldown (Fletcher's Due alone fills 0.30 of 0.35), and the camp interval (Open Gates, Royal Muster).

### 3.13 What the first playable slice does instead (2026-12-12)
The loader drafts only writs it can honour in full (`effects::playable`). Bonuses of §3.11 whose hook is not built use a stand-in, so no Banner weight and no spilled seal is an empty bill:

| Bonus in §3.11 | In the slice | Until |
|---|---|---|
| Yew, Sheaf, Bastion Raised (blessings) | their documented fallbacks, always | the deity override |
| Wall hit points (Mortared Stone, Bastion ranks), a field the game uses only under the Worker blessing | the same share of the wall's own hit points, added in `Wall.GetTotalMaxHitPoints`, blessing or not | stays |
| Bastion Full, `repairRate` x2 at night | +1 (the game's rate is 1), outside the writs' cap | stays |
| Camp Full, a free recruit per dawn | each camp holds one more vagrant | promote |
| Bounty Full, `rebuildDays` +1 | only the gem per crumble | portals with a rebuild time are seen |
| Saddle ranks (area), Camp ranks (recruits) | the same +0.05 per rank as the Crown's Edge, realm-wide | proximity sweep, promote |
| Crown's Edge | arrows and knights (a pikeman has no damage field) | a `ReceiveDamage` hook |

---

## 4. Card UI and art

### 4.1 Presenting the choice
**Primary: our own overlay, built from the game's sprites.**
- Each machine draws only its own player's screens.
- It opens at dawn when the monarch is inside the kingdom's borders. If the monarch is outside, it opens when they next come back inside. A small pixel-art sigil over the monarch (at the game's pixel scale, animated frame by frame like the game's own prompt icons) says a draft is waiting.
- While the overlay is open, `Player.Immobilize` holds the monarch.
- Input comes through hooks on `Player.UpdateActionState` (0x1DDCA00) and `UpdatePayState` (0x1DDEFC0) (CONFIRMED), so Kingdom's own verbs drive it on keyboard and controller alike:
  - **left / right** moves along a row: card 1, card 2, card 3, an optional Greedmark, Reroll, Gem gamble, Banish, Skip;
  - **hold pay** commits, with a coin-fill indicator that reuses a `Payable`'s own coin sprites, filling coin by coin (no smooth bar);
  - the selected card is marked by a palette-colour pixel outline or a whole-pixel nudge, never a glow, a tween or a smooth scale;
  - **run / sprint** minimizes it: the overlay closes, the monarch has the keys at once, and the draft waits. **Reopen** (`[coinfall] reopen_key`, default E; `reopen_pad`, default R3) brings it back anywhere in daylight with the same cards, selection and mode (2026-12-13). Greed within the builders' flee range (`Worker.fleeRange` inside the borders, `fleeRangeOutsideKingdom` outside, read live: 5 and 8.5 on the seeded Greece campaign), coins or gems leaving the purse or the crown leaving the monarch's head while it is open, and dusk minimize it by themselves. A badge in the top-left corner (crown, number waiting, the controls) shows while a minimized draft could be brought back. An automatic opening waits while greed are close.
- After the personal pick, the crew screen follows. In co-op the crew screen shows each player's vote as a small crown pip on a card, cut from the game's own crown sprite and recoloured to that player's colour from the game palette.
- The overlay appears and closes in whole frames (no fades, slides or blur behind it).
- The game is **never paused**. In co-op a pause would hit everyone, and dawn is already the safe moment.
- Teammates' picks are announced through `InterfaceOverlay.AddNotification` (two short lines).
- **Seal marks (§2.5).** A sealed writ shows a row of small wax-seal pips under its Tithe pips, one per possible seal, filled for the seals the viewer already holds, with the next one outlined. A standing writ shows one seal pip with no number. An offer that would add a seal says so in its second line ("Seal 3"). The pips are whole-pixel sprites in a palette red.

**Later: an in-world Writ Stone.** A monument next to the castle where players walk up and pay, which fits Kingdom's wordless style best. It needs a new world object with a net id and registration (`NetworkPostbox.RegisterObject`), plus save-safe removal. That comes from the ecosystem content pipeline, so it arrives after the overlay. The overlay stays as the fallback and the controller path.

**Rejected:**
- `GenericButtonsModal` / `Menu.ShowGenericDialog`: Haglet coroutine APIs, hard to drive from Rust, and possibly absent from the gameplay scene.
- A generic uGUI panel: breaks the art rule.

### 4.2 Card art (CLAUDE.md art rule)
1. **Placeholder text cards first.** Frames are pixel art at the game's own pixel scale. Text is in the game's pixel font (or a matching one) at integer sizes, with point filtering and positions snapped to the pixel grid. The tier shows as a palette colour taken from the game: Copper is coin copper, Gem is the gem colour, Crown is crown gold, and Greedmark uses colours sampled from Greed's own sprites. A Banner pip is cut from the game's own unit sprites at runtime: the archer, farmer, builder, steed, vagrant and portal icons.
   - **Tithe pips** are a tiny one- or two-colour pixel glyph (a Greed mask shape, cut from or drawn to match the game's Greed sprites) in a row on the card face, at the game's pixel scale. More than 5 pips show as 5 plus a number in the pixel font. The Greedmark's Surge mark is a glyph of the same size.
   - The **counter-kind silhouette** next to the pips is the kind's own idle sprite frame filled with one dark palette colour, not a drawn or smoothed outline.
2. **Pixel-art frames.** One frame per tier, built by recolouring game UI parts at runtime where possible. No rounded panels, shadows, gradients or transparency ramps.
3. **Per-card icons.** These are later work. Most cards reuse a unit or building sprite with a small overlay glyph, drawn frame by frame.

**Dependencies:**
- `docs/design/ART.md`, which records the measured pixel scale and does not exist yet;
- the ecosystem overlay primitives;
- a `kmp-rig shot` 1:1 check before any visual is called done.

---

## 5. Architecture

### 5.1 A mod on the ecosystem API
Coinfall is a **compiled-in Rust mod** (`kmp-mod-coinfall`, id `coinfall`), as ECOSYSTEM §2.1 specifies. It gets one context: `log`, `config`, `events`, `commands`, `net`, `overlay`, `sidecar`, `world`, `players`. Everything it registers is owned by the mod, so a failure strips the mod alone.

### 5.2 Shared services it needs from core
These belong in core, not in Coinfall, because other mods will need them too:
- **Hook multiplexer**, so `rules` (player factor on the `AddEnemies` prefix) and the threat director (its `AddEnemies` product, `GetEnemies` postfix and `Instantiate` postfix, DIFFICULTY §2) share targets through one detour each. Coinfall registers no wave hook: it hands the director each writ's `power_weight`, `scope` and `threat_tags`, and its Greedmark events (§2.7).
- **Deity override service**: one `GetDeityStatus` postfix that answers from a registry of "deity X is active because of mod Y". It handles out-of-line copies and the `ActivateStatueBuffForCollection` refresh.
- **Reapply service**: "write field F on class C with value V; reapply on `OnEnable` / `Promote` / `OnPayableUpgraded` / `Ride`". It keeps an undo list for prefab writes and restores them on campaign exit and before the process leaves the campaign.
- **Events used**:
  - `OnDayStart`, `OnDayPhaseChange`, `OnSeasonChange`;
  - `OnRedMoonStart` / `ClearRedMoon`;
  - `Portal.Crumble`;
  - `Game.SetCurrentLand` / `SailAway`;
  - `Statue.Pay`;
  - `PayableUpgrade.OnPayableUpgraded`;
  - `Beggar.HandleOnPickupPlayerCurrency`;
  - `Arrow.OnEnable`;
  - wall `ReceiveDamage`, filtered.
- **Monarch proximity sweep** (host, about 4 Hz, from replicated positions) for A-scope and Crew writs.

### 5.3 Data-driven cards
Cards live in `mods/coinfall/cards/*.toml` (the ECOSYSTEM layout; they are mod data, not a content pack). `number` (the row in §3) and `set` (`launch` / `later`, default `later`) are optional. Each writ composes **effect verbs** implemented once in Rust:

| Verb | What it does |
|---|---|
| `field_add`, `field_mul`, `field_set` | class, field, value, cap group, reapply triggers |
| `window` | apply an effect only between two events (blood moon start and clear, dusk and dawn) |
| `on_event` | an event plus an action: `spawn_currency` (with cap and ÷N flag), `promote`, `empower_farmland`, `open_screen` (no wave scheduling: a Greedmark's price is a `director_event`) |
| `deity` | deity plus fallback |
| `director_event` | a Greedmark price: `forced_surge` (tonight, or a number of nights) or `night_mult` (with a duration) |
| `draft_rule` | free rerolls, screen size |

**Seals** are keys under `[card]`, not a verb (§2.5, §3.12): `seals = <2-12>` for a sealed writ, `seals = "endless"` for a standing writ, with `fade = <0.3-0.9>` (default 0.6). Without them a writ is unique.

A new writ built from existing verbs needs **no code**: only a TOML file and an icon. A writ that needs new behaviour gets a new verb once, after review, which every later card can reuse (the same rule ECOSYSTEM uses for ability kinds).

The own TOML parser has **no inline tables**, so only `[section]` tables are used:

```toml
[card]
id = "red_sky_embers"
name = "Red Sky Embers"
tier = "gem"
scope = "kingdom"
banner = "yew"
tags = "night"
text = "Under a blood moon, every arrow burns."

[effect_1]
verb = "window"
open = "red_moon_start"
close = "red_moon_clear"

[effect_1_inner]
verb = "field_set"
class = "Arrow"
field = "isFireArrow"
value = true
reapply = "Arrow.OnEnable"
```

This writ leaves out `power_weight` and `threat_tags`, so it takes the Gem default (6) and the Yew tags (archer, tower). A writ that needs another weight sets `power_weight = <n>` under `[card]`.

The validator (shared with the ecosystem pack validator) checks:
- every class and field name against the contract list;
- cap groups exist;
- scope matches the verbs' sides;
- tier and gate syntax are valid;
- `power_weight` (optional; defaults from the tier, §2.7) is a number ≥ 0, and `threat_tags` (optional; defaults from the Banner) uses only the director's axes (DIFFICULTY §3.4);
- seals (§2.5):
  - every add or multiply in a sealed writ names a cap group, and the writ alone stays inside it at its top seal (a standing writ at its limit);
  - a multiplier must move toward its group's bound;
  - generators (`payout` writs) stay within 12 coins a day or night and 30 an island, and promote caps within 6, at the top seal;
  - no seals on switches, deities, screen size, blessed fields, bonus screens, gem generators, Crowns or Greedmarks;
  - standing writs: no generators, promotes or draft rules, and no exclusions, Loud tag or multiplayer-only flag;
- per pack:
  - a writ with capped writes carries a Banner, where what its caps clip spills (Might, §2.5); a standing writ's groups may bind since the spill pass;
  - `standing_supply_issues` reports a drafted set with fewer than 4 Copper or 4 Gem standing writs for the personal screens, or 3 of either for the crew screen (the repo pack test and `coinfall-sim` run it).

### 5.4 Co-op sync
Built 2026-12-12 (`crates/kmp-loader/src/coinfall/net.rs`, `mod.rs`; `kmp-coinfall` `vote.rs` and the seats in `engine.rs`).

Pass 2 adds no message: a top-up is the host reading the synced wallet and paying the gap through PAY, and the stash lives on the owner's machine (no `STASH`/`RIDERS` yet; COINFALL-PASS-2.md §12).

**Messages**, on `MOD_RELIABLE` with mod id `coinfall`. Body: `version u8 (1) | kind u8 | JSON`. Another version, a cut or an oversized body (128 KB for STATE and OFFER, 1 KB for the rest) is ignored whole.

| Message | Direction | Carries |
|---|---|---|
| `STATE` | host → every client | every present player's hand and the kingdom's writs, with seals; day, night and blood moon; whether screens may show; whether the campaign plays Coinfall. On a join and on every change. Never the RNG |
| `OFFER` | host → one client | its own open screens and the crew's, reroll counts, the vote, the last ACTs of that player the host answered, done or refused |
| `ACT` | client → host | a number, the screen, pick / reroll / gamble / banish / skip, the writ **by id**, and the coins or gems already taken for it |
| `CONFIRM` | host → that client | the same number: done, or refused with the reason |
| `PAY` | host → one client | the part of a reward that is too big to drop (over 12 coins), for that client's purse |

**Who does what**
- The host runs the one engine; a client never rolls, never applies a kingdom writ, never writes a sidecar. It rebuilds the reign from STATE and OFFER and draws its screens with the solo code. Who sent an ACT is the session's word, not the body's.
- **Buttons:** a screen the player has answered goes away at once and the next one shows; a rerolled card goes blank until the new one arrives. One ACT per screen may be under way.
- **Costs:** the client takes the price out of its own purse *before* it sends the ACT. The host does the ACT only if what was paid is exactly the price by its own rules; otherwise nothing changes and the refusal pays back. (Charging on CONFIRM, the first plan, would let coins dropped or stolen in between turn into a free pick.) ACT numbers only count up, so one that arrives twice is answered twice and done once. If the link drops in between, the client keeps the ACT; back in the same reign, OFFER says what the host answered to each of the last 16, and the coins come back for every one it refused or never got. A purse lost with the session is not refunded into the player's own campaign.
- **Effects:** the host applies every host-side field: the kingdom's writs once, each present player's area writs, and everyone's Banner ranks. Each game applies the owner-side fields (steed, steed ability, purse, item of power) of its own monarch from the kingdom's writs and that player's own. All fields go back on leaving.
- **Event rewards** are paid per present monarch at their feet, with the writs' own ÷N shares; what the realm gets once (every field blessed, coins at the castle) is paid once. Sheaf ranks of the kingdom are shared, a monarch's own pay that monarch.
- **Power:** `P_card` counts the kingdom's writs once and clips each present player's personal weight at 1.5 × the mean of the players present (DIFFICULTY §3.3). Empty seats and players who are away count for nothing.

**Seats and hands**
- A seat is the session's slot. When a player leaves, their hand, banishes and unpicked screens go to the host's bench under their kmp name, and the seat is empty. A player of that name who joins again, at any slot, gets it all back; anyone else starts empty. A second player with the same name starts empty while the first is there, and a nameless peer's hand is not kept.
- The unique writs a player took along stay taken, so nobody draws a second copy while they are away.
- The host's sidecar (`v: 2`) always has the campaign as the host alone would go on with it: the host's own reign plus `away`, with the present players written as if they had just left. So a session that ends in any way loses nobody's writs. A joiner's own campaign and sidecar are never read or written while it is in a session.
- A player who joins late sees every writ held and gets a personal screen from the next draft on.

**The crew's vote** (§2.6): `vote.rs`. Built as designed, with these choices:
- One coin per vote, taken once per screen; a player with an empty purse votes for free.
- The vote ends when everyone present has voted, 90 seconds after the first vote, or at dusk. With no vote at dusk the first card is taken.
- Ties go to the player whose turn it is if their own choice is among the tied, else to the tied card shown first; a tied skip loses to a card. The turn then moves to the next player present.
- Skip is one of the choices. If it wins, its coins fall at the castle.
- Only the player whose turn it is may reroll, gamble or banish on the crew's screen, with their own purse, and only before the first vote.
- A player who leaves takes the vote along. If a voted card goes off the screen (another player's Crown pick took it), those votes are void and the players vote again for nothing.
- With one player there is no vote: the screen is a direct, free pick, as in solo.

**One idle player holds nobody up:** the next owed draft opens once the crew screen is done and at least one player has no personal screen open. Unpicked personal screens wait, at most 12 per player.

**Lost crown:** the reign ends for everyone (DECISIONS 12-12 item 12): hands, screens, vote and the bench are gone, on every screen.

### 5.5 Saves
- **The sidecar holds Coinfall's own state:**
  - picks per slot, with seals per writ (a writ appears once per holder; its seal count records the repeats; Greedmarks record how often and on which island they were taken);
  - kingdom writs;
  - banner counts;
  - cap counters (pass 2 keeps more in this map: the local stash `stash@0` and its growth `grow@0`, the hit ledger `ledger@<seat>`, the kingdom's `granary`, and the writ gem caps `gems@<seat>`);
  - quest state;
  - RNG seed and position;
  - sequence position;
  - the mode toggle. (The difficulty step, bank and the rest of the director's state live in the director's sidecar, DIFFICULTY §5.5 and §10.)
- **Key**: the campaign's id (core sidecar registry); the reign number is inside the file.
- **When it is written**: after the game's own save succeeds (`Filer.OnFileSaved`). Writes are atomic, host only, and go through the safe-write path. The sidecar is deleted with the campaign.
- **Nothing is written into vanilla-saved fields.** That covers `_stashedCoins`, `PortalData`, `deityStatuses`, `carryForward` and `ChestData`. Every effect is re-derived from the sidecar after load.
- **Location conflict (§7 Q6; it applies to the director's sidecar too).** ECOSYSTEM §2.6 puts sidecars at `<save dir>/kmp/<mod>/`. AUG-HOOKS §11 warns that `Release/` is Steam Auto-Cloud synced, and suggests `%LOCALAPPDATA%/kingdom-multiplayer/` keyed as above.

### 5.6 Commands for testing (ctl, and MCP through `kmp-rig mcp`)
All commands are namespaced and use the pitt result shape `{ok, value, error, code}`.

| Command | Flags |
|---|---|
| `coinfall.grant <card> [slot]` / `coinfall.revoke <card> [slot]` | cheat, host_only |
| `coinfall.draft [tier] [slot\|crew]`: force a screen now (ignores dawn) | cheat, host_only |
| `coinfall.act <slot> <pick\|reroll\|gamble\|banish\|skip\|vote> [k]`: drive a screen without input | test_only |
| `coinfall.state`: cards, banners, thresholds, open screens, caps used | none |
| `coinfall.tithe`: each held writ's `power_weight`, Tithe pips and tags, and the kingdom total; the night plan itself is `director state` (DIFFICULTY §9.3) | none |
| `coinfall.seed <n>`: deterministic offers for repeatable runs | test_only |
| `coinfall.sim <drafts>`: pure offline simulation of tier and offer distributions | none (no game needed) |

The MCP tool list is generated from the command table, so these appear in `kmp-rig mcp` automatically.

---

## 6. Build order

### 6.1 Build order (named work and dependencies, no durations)

| Step | Work | Depends on | Proof |
|---|---|---|---|
| C0 | **Dump checks** (no game): callers of `Portal.Crumble`; how a tower archer is identified; out-of-line copies of `GetDeityStatus`; the `SetCurrentLand` / first-dawn edge | dump only | notes in `research/AUG-HOOKS.md` |
| C1 | **Card schema + validator**: verbs, caps, gates; the launch cards as TOML (24, then 86 after the content pass) | ECOSYSTEM pack validator (3b), or a local version moved into it later | unit tests; validator run over `cards/` |
| C2 | **Draft engine (pure Rust)**: seeded RNG, sequence tables, pity, gates, pulled/wild slots, rerolls, gamble, banish, seals (kept writs, sealed and standing stacks, cap-group headroom), exclusions, banner counting, Tithe pip maths | C1 | unit tests; `coinfall.sim` distributions over many simulated runs |
| C3 | **Director card interface** (DIFFICULTY D9): each writ's `power_weight`, `scope`, `threat_tags` and Greedmark events handed to the director; the director runs whenever a Coinfall campaign is live, solo included | DIFFICULTY D2 (pure planning) and D5 (hook glue); C1 | unit tests: weights and carry guard into `P_card`, a forced Surge in the plan; `director.jsonl` in a rig run |
| C4 | **Core services**: reapply service with undo list; deity override; event bus entries listed in 5.2 | ECOSYSTEM R3-R6 | one launch card of each verb proven live in a solo rig run |
| C5 | **Commands** `coinfall.*` (works through MCP for free) | ECOSYSTEM 1b (namespacing); C2 | loopback ctl tests; rig recipes |
| C6 | **Launch set live, solo**: the L writs (86 since the content pass) and the L thresholds, each with a `coinfall.grant` plus a state readout or screenshot; the live checks named in the table (bounce friendly fire, fire vs own farms, the tower range cap) | C3-C5 | rig single instance (when the game is free) |
| C7 | **Placeholder overlay**: text cards with Tithe pips, input hooks, immobilize, kingdom Tithe total in the header | ECOSYSTEM overlay primitives; `docs/design/ART.md` pixel scale | `kmp-rig shot` checked at 1:1 |
| C8 | **Sidecar**: save, load, re-derive, campaign delete; location decided | ECOSYSTEM save sidecar; §7 Q6 | save, quit and reload in a test profile; vanilla save hashes unchanged |
| C9 | **Co-op**: OFFER / ACT / CONFIRM / STATE, simultaneous personal screens, crew vote, late join; Crew writs that need no content | M7 (`MOD_RELIABLE`, mods hash), C2-C8 | 3+ instance rig run |
| C10 | **Pixel-art frames and icons** | C7, ART.md | 1:1 shots |
| C11 | **Later writs in dependency groups**: (a) INFERRED-hook cards after each live check; (b) proximity-sweep cards; (c) `Buffable` clone cards after the one-buff-per-type check; (d) content cards (Golden Stag, Bouncing Bullion, Stowaway Hen, Tantrum Walls, Borrowed Gait, Coin Comet) after the content pipeline; (e) own-look counter kinds come from the director (DIFFICULTY D13), not from Coinfall | each group's dependency | per card, as C6 |
| C12 | **Balance soak**, run together with DIFFICULTY D15: scripted runs through MCP with `coinfall.seed`; tune writ weights, odds and caps until runs are "keeping up but hard" at Dusk | C6, C9, DIFFICULTY D12 | `director.jsonl` and run logs: nights survived, walls lost, pressure curve |

C0-C2 can start now, and so can C3's unit tests against the director's pure planning (DIFFICULTY D2). None of them needs the game or the M5/M6 re-proof. C3's live wiring waits for DIFFICULTY D5; C4 onward wait for the ecosystem core steps named above. C9 waits for M7.

### 6.2 Open questions
They are merged with DIFFICULTY's into one list in §7.

---

## 7. Open questions for Stephen (merged with DIFFICULTY.md)
One list for both docs. Recommendations are in brackets.
1. **Name.** Coinfall, Writs of the Realm or The Crown's Whim? A card is a **writ** either way, and "augment" stays an internal word. [Coinfall; none checked yet for prior use by another game or mod.]
2. **Toggle.** Opt-in per campaign, or a global setting? [Per campaign.]
3. **Kingdom pick in co-op.** Coin vote with a rotating tie-break, the host decides, or a pure rotation? [Coin vote.]
4. **Crown-loss cancellers.** May a Crown writ (Stand Together, once per island) soften your any-crown-loss rule, or does the pool never touch it? [Allowed, at most one per run, never in the launch set.]
5. **Islands.** Do writs carry across islands for the whole reign, or reset on each island? [Carry, like carryForward.]
6. **Sidecar location** (Coinfall and the director). `<save dir>/kmp/<mod>/`, which sits in Steam-cloud-synced `Release/`, or `%LOCALAPPDATA%/kingdom-multiplayer/` keyed by campaign? [`%LOCALAPPDATA%`.]
7. **How hard is the base step?** Dusk on the game's Very Hard dials, tuned so a reference crew loses a wall on about half of all Surges and loses the run on 20-35% of islands (DIFFICULTY §9.5)? Or a gentler Dusk on Hard dials, with the really-hard feel starting at Nightfall? [Very Hard Dusk.]
8. **Rubber band.** Should the director answer a lucky build with 50-75% of its extra power (a quarter past the knee), or less, so high rolls feel more like a reward? This also sets how many Tithe pips a writ prints. [50-75%, rising by step; the sim (DIFFICULTY-SIM) has a high-roll crew about 17% better off than a normal one.]
9. **Fixed ladder or free stack?** Only the six steps, or also let players stack single hardships (more enemies, shorter days, leaner harvest, tougher hides) on top of a step? [Fixed ladder for now.]
10. **Unlocking and rewards.** Must each step be unlocked by clearing island 3 on the one below, and is the reward cosmetic only (a banner marker), or should higher steps also nudge writ odds up a little? [Unlock-gated; cosmetic only.]
11. **Both-sides Surges.** Keep them in Hollow Moon, or move them later? They are the step most likely to feel unfair in two-player co-op. [Keep in Hollow Moon.]
12. **Knight and Archer scaling.** Should Greed knights and archers scale with players at the regular rate (`rules.rs` today) or the boss rate (what the game uses)? [Boss rate (0.15), matching the game's own category; the director tops up any threat that leaves.]
13. **Roles.** Add a later layer of exclusive per-player **Role** writs (Warden, Hearthkeeper, Marshal, Huntmaster), with a Crown that wakes every held role's god? [Yes, later: after the launch set has been played in co-op, never in the launch set.]
14. **Writ Stone.** The overlay opens automatically at dawn for launch. Do you also want the walk-up Writ Stone monument later? [Yes, later, when the content pipeline can place world objects; the overlay stays as the fallback.]
15. **How spiky are Surges?** Under any-crown loss the worst night decides the run. The sim's default makes a Surge about 1.3× a normal night (`surge_spend` 0.25). A 0.4 spend is more dramatic but ends runs sooner: the Dusk reference crew first hits the losing line at night 60, and the Last Light strong crew at night 45 (DIFFICULTY-SIM variants table). [0.25 for the first playtests, then judge by feel.]
16. **Late wave size.** Vanilla counts are capped at ×3.0, but the director's extra purchases are bounded only by the live-enemy cap (160). In the sim, waves on nights 30-60 are about 4-7× a Normal vanilla wave at 2 players and up to 16× at 8. If that reads as a flood, the lever is spending more of the director's credits on elites instead of bodies (a lower overflow threshold, §3.5 step 5 in DIFFICULTY). [Keep it, and watch the first long runs.]
17. **Last Light reach.** On Last Light a normal (reference) crew first hits the losing line around night 25, early on island 2; only a strong crew climbs to about night 50. Is that the intended top step, or should a normal crew get past island 2? [Keep: Last Light is for strong crews.]
18. **Stealers on the Very Hard dial.** Dusk uses the game's Very Hard dials, and the game files Stealers under the regular multiplier (×2.0, DIFF-LEVERS §1.3), so Dusk fields about twice as many Stealers as Normal before any player factor. Under any-crown loss each one is a way to lose the run. Keep the game's Very Hard Stealer count, or hold Stealers at ×1.0 inside the director's capped product? [Hold at ×1.0: the threat moves to non-crown kinds, the dial blend drops only from 1.85 to about 1.82, and no refit is needed.]
19. **Full personal hands** (content pass, §2.9). **Answered by Stephen's 12-12 rule: no hand cap, writs kept for ever, seals (§2.5). The text below is kept as history.** When a monarch's hand is full, does a typical player keep taking writs and retiring old ones, or only swap in a heavier writ? With crew-wide no-duplicates, the first model empties personal screens on island 3 at 3-4 players even with the 42 P/A writs; the second keeps them full through 5 islands. If playtests show the first, the levers are more P/A writs, letting a retired writ return to the pool, or no duplicates per player instead of per crew (which would change Borrowed Writ). [Watch it in the first co-op playtests; no rule change yet.]

### Questions from the seals pass (2026-12-12)
The engine runs on the recommendation in brackets until you say otherwise.

20. **Endless scaling: the bill rises for ever, the power does not.** **Taken (spill pass, 2026-12-12): (c), as Spill and Might (§2.5). Every seal is one printed effect for the whole reign: its fields take what their caps allow, the rest becomes Banner Might and ranks past Full on uncapped axes, with the Crown's Edge where a Banner's own axis meets a real game cap. Weight stays full per seal, and the director's `E_ref` is refit to the linear curve. The text below is kept as history.** With every writ kept and sealed, picks never run out and screens are never empty. But the effect a pick adds falls to 0.4-0.5 of a writ by island 12, 0.13-0.18 by island 20 and about 0.02 by island 30. Its weight (threat) stays at 1 or more (§2.7 table). Past island 20, a skip's 3 coins beat most offers. Three ways to go:
    - (a) keep it: late picks are mostly bill, and Greed outgrows the crew in the end;
    - (b) let a standing writ's weight follow its effect with no floor, so the bill flattens with the power and late picks become near free;
    - (c) find a source that does not saturate. Examples: Banner tracks past Full (7, 9, ...), new seal-only writs that unlock per island, or Role writs (DECISIONS Q17).

    [Your call. (a) is what the engine does now; (c) needs new content, and (b) is a one-line change.]
21. **Seals per holder.** Should sealed personal writs be each monarch's own, so two players can both hold and seal Short Rein? Unique writs stay one per crew. [Yes. It keeps personal screens equally full at 1-4 players.]
22. **Banner counts.** Should Banners count distinct writs, so seals never move a threshold? Or should seals count, perhaps with thresholds past Full as an endless Banner track (see Q20 (c))? [Distinct writs now.] **Spill pass: Raised and Full still count distinct writs; the endless track past Full is ranks of Might (§2.5, §3.11).**
23. **Greedmark repeats and hollow Crown screens.** Each Greedmark may be taken once per island, so Greed's deals never run out. But the 7 Crowns are unique and are soon all held: in a 3-player 12-island run, 92% of Crown screens carry a Gem or Copper fill card. Six Greedmarks pay "a Crown screen", so late in a reign they trade a Surge for an ordinary pick. Options:
    - Greedmarks once per reign;
    - Crown-paying Greedmarks leave the pool once no Crown is left;
    - more Crowns, or sealed Crowns.

    [Crown-paying Greedmarks leave the pool once no Crown is eligible; the others repeat once per island.] **Built (spill pass): a Greedmark whose price opens a Crown screen is offered only while some Crown is eligible for the screens it would open (gates waived where it waives them). Over 30 islands Crown screens stop after about island 13 instead of going hollow.**
24. **Standing writs cannot be banished.** Is that acceptable, given it is the cost of the never-empty guarantee? Or should banish be allowed and the guarantee become "unless you banished every standing writ"? [Not banishable.] (Unchanged by the spill pass.)
25. **Late-game variety.** From island 5 on, most picks are seals on held writs, and by island 12 two thirds are standing writs. Is that the feel you want, or should standing writs wait, with a lower draw weight, until the unique and sealed pool is spent? [Watch it in the first long playtests.]
