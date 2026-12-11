# Difficulty theory: keeping threat matched to player power (research)

For the augment-draft mode (docs/design/AUGMENTS-REQUIREMENTS.md). This file covers **mechanics only**: how shipped roguelites keep difficulty in step with a player who keeps getting stronger, and what Kingdom Two Crowns already has for this. It does not design our system. That belongs in the design pass (AUGMENTS.md, not written yet).

Stephen's four requirements are the yardstick. Each section ends with one "Relevance" line keyed to them:
- **R1, pace but hard.** Players feel they keep up with the difficulty at a good rate, but it stays really hard. Being overpowered is not fun.
- **R2, opt-in tiers** for players who want it extra hard.
- **R3, new enemy kinds** as tools that raise pressure, not just more of the same.
- **R4, stacks with `rules.rs`.** The existing player-count factor is `min(1 + per*max(0, N-2), max)`: regular 0.25, boss 0.15, max 2.0.

Sibling docs at the time of writing: `research/AUG-MECHANICS.md` (draft mechanics) and `research/ECO-API.md` exist. `docs/design/AUGMENTS.md`, `docs/design/ECOSYSTEM.md`, `research/AUG-HOOKS.md` and `research/ECO-CONTENT.md` did not exist yet, so this file does not lean on them.

**Confidence tags** (one per section):
- **PRIMARY**: the developer's own material.
- **WIKI**: a community wiki page fetched for this file.
- **SEARCH**: search-result summaries only; the numbers may be stale.
- **RECALL**: model knowledge, not re-checked here; treat any numbers as unverified.
- **DUMP**: read from our IL2CPP dump (buildid 27314101).
- **INFERRED**: deduced, not read.

---

## 1. Source systems

### 1.1 Risk of Rain 2: a difficulty coefficient over time, plus credit directors (WIKI)

**Difficulty coefficient.** One number, re-evaluated continuously, drives enemy level and spawn budgets. Per the wiki.gg Difficulty page:
- `playerFactor = 1 + 0.3 * (players - 1)`
- `timeFactor = 0.0506 * difficultyValue * players^0.2`, where `difficultyValue` is 1 for the easiest setting, 2 for normal and 3 for the hardest
- `coeff = (playerFactor + minutes * timeFactor) * 1.15^stagesCompleted`
- Enemy level is `1 + (coeff - playerFactor) / 0.33`. Each level adds a fixed percentage of health and damage.

Wikis disagree on the exact form (Fextralife gives `0.7 + 0.3*players`), so read the **shape** rather than the constants. The shape has three parts:
- **Time pressure.** The clock alone raises difficulty, so stalling to farm power is self-limiting. The player races the clock instead of choosing when to fight.
- **Stage multiplier.** Each cleared stage compounds the coefficient by 15%. Progress itself costs difficulty.
- **Player count** appears in three places: the additive player factor, the time slope (`players^0.2`) and director income. The player term is *inside* a coefficient that also holds time and stage. It is not a separate outer multiplier.

**Difficulty tiers** change the **slope** of the time term (50%, 100% and 150% of normal pace), not the starting point. The easy tier also gives the player defensive stats, and the hard tier cuts regeneration.

**Visible ramp.** A HUD bar fills over time through named bands, and each notch reached levels up the enemies. The player can always see how hard it is now and how close the next step is.

**Directors (credit budgets).** Per the wiki.gg Directors page:
- **Continuous combat directors** earn credits per second: `creditMultiplier * (1 + 0.4*coeff) * (players + 1)/2`. Several directors run at once, each with its own multiplier: two ambient directors at 0.75 each, and a teleporter-event director at 2.0 while the objective charges.
- **Scene director.** When a stage loads it spends a one-time **monster** budget, multiplied by the coefficient and *not* by player count. It spends a separate **interactable** budget on chests and shrines, which does rise with player count (+50% per extra player). The reward supply is scaled to the team on its own, apart from the threat.
- **Spawn cards.** The director buys from a weighted "deck" of spawn cards: pick a category by weight, then a card within it by weight. Each card has a credit cost.
- **Elites cost a multiplier on the base card.** Tier-1 elites cost ×6 and have about ×3–5 HP and ×2 damage. Tier-2 elites (from a later stage on) cost ×36. The director picks the highest elite tier it can afford.
- **"Too cheap" rule.** If the director holds more than about 6× an elite version of the chosen card, and that card is not the priciest option available, it skips the card. A rich director therefore buys a few strong threats instead of flooding the map with trash, which also bounds the enemy count.
- **Hand-off.** A director that shuts down passes 40% of its leftover credits to another active director.
- **Hard cap** on live monsters (40).
- **Boss event:** a lump sum of `600 * sqrt(coeff) * (1 + shrineStacks)`.

**Opt-in escalation inside a run (boss formula WIKI; reward RECALL).** A shrine on the map lets the player raise the next boss event (more boss budget) in exchange for more reward. The player takes on difficulty locally, mid-run.

**Eclipse (RECALL).** A cumulative ladder of 8 levels on top of the hardest setting, each adding one penalty. The penalties are mostly player-side (less starting health, a smaller objective zone, less healing, damage that cannot be healed) plus some enemy speed and cooldown changes. The exact list was not re-checked.

Relevance: R1 (time and progress both raise the budget), R2 (tiers change the slope, and the ladder stacks), R3 (credit-cost cards are how new kinds enter the mix), R4 (player count sits inside the budget formula, and threat and reward scale on separate tracks).

### 1.2 Left 4 Dead: the AI Director's adaptive pacing (PRIMARY)

From Mike Booth's slides (Valve, 2009). The stated goal comes from Counter-Strike: pacing should be "spiky". Constant combat tires players out, long quiet stretches bore them, and peaks and valleys that cannot be predicted keep a run replayable.

**Intensity estimate.** Each survivor carries an intensity value. It rises:
- in proportion to damage taken;
- on being incapacitated;
- on being pulled or pushed off a ledge;
- when a nearby enemy dies, inversely proportional to distance (killing up close is stressful too).

It decays toward zero over time, but **not while enemies are actively engaging** that survivor. The Director tracks the **max** across the team: the most stressed player sets the pace.

**Phase machine:**
1. **Build Up.** Spawn the full threat population until intensity crosses the peak threshold.
2. **Sustain Peak.** Keep full threat for 3–5 s more, which guarantees a minimum build-up.
3. **Peak Fade.** Drop to minimal threat and wait for intensity to fall out of peak range. The relax period does not start until a natural break in the action.
4. **Relax.** Keep minimal threat for 30–45 s, or until the team has travelled far enough, then go back to Build Up.

During Relax there are no new wanderers until the team is calm, no mobs and no new specials, though existing ones may still attack. **Boss encounters are excluded from adaptive pacing.** They are placed separately so the overall arc does not lose them, and they change up the pacing on purpose.

Key properties:
- What adapts is the **rhythm**, not the **ceiling**. The Director never makes the game easier overall. It decides *when* to hit, and gives recovery time after a peak.
- The input is **stress** (damage, incapacitation), not **skill** or **power**. Players who are doing well get no extra punishment. A team that is drowning gets a breather once the current fight is over, never in the middle of it.
- Bosses are scheduled, not adaptive, so the big set pieces stay fixed and fair.

Relevance: R1. Peaks and relief are how "really hard" stays fun. Kingdom already has a fixed day/night peak, and this is the model for shaping inside it.

### 1.3 Hades: Heat (Pact of Punishment) and boon power against encounters (SEARCH + RECALL)

**Heat.** Before a run, the player assembles a set of conditions, each with ranks that add Heat points. Guides count about 15–16 conditions and about 63–64 total Heat, and guides disagree on per-rank values. The conditions fall into kinds:
- **enemy stat** (more enemy damage per rank, SEARCH);
- **enemy count and composition** (elites gain extra traits, SEARCH; more foes per encounter, RECALL);
- **boss move sets** (bosses gain new techniques across ranks, SEARCH);
- **player-economy squeezes** (less healing, SEARCH; pricier shops and fewer boon choices or rerolls, RECALL);
- **tempo** (a timer per region, RECALL).

Mechanics worth noting:
- **À-la-carte, not a fixed ladder.** The same Heat total can be reached many ways, so the player picks the kind of hard they enjoy. Some conditions change the **verbs** (new boss moves) and some change **numbers** (HP, damage). Players tend to find the verb changes more interesting (RECALL, opinion).
- **Reward gating per difficulty step.** Each boss pays a one-time bounty per weapon at each new Heat level. That pushes players up the ladder one step at a time instead of jumping, and pays for each step.
- **Minimum-Heat gates.** Optional routes require a minimum Heat.

**Boon power against encounters (RECALL + fan analysis).** Without Heat, encounter difficulty is mostly **scheduled by depth**:
- each region has its own enemy pool;
- later rooms in a region roll more waves and more **armored elite** variants of known foes;
- some rooms are fully elite;
- a mini-boss room or a timed survival room breaks the rhythm.

Player power from boons is not measured or answered. The game accepts that a strong build trivialises early rooms, and leans on:
- **armor**, which blocks staggering until broken, so some builds stall against it;
- **new enemy verbs** per region (ranged, area denial, summoners);
- **bosses as fixed checks**.

Without opt-in Heat, a lucky build *is* allowed to steamroll. Heat is the pressure valve for those who want the challenge back.

Relevance: R1 (scheduling by depth rather than by power), R2 (à-la-carte conditions and per-step rewards), R3 (new verbs over new numbers; armored elite versions of known foes).

### 1.4 Slay the Spire: Ascension (SEARCH)

A **cumulative 20-step ladder**. Each level adds one rule and keeps all the earlier ones. Each step unlocks when you win at the previous one (RECALL). The order of the rules is the lesson. It moves through **pressure kinds** in a cycle, not one stat:
- A1: more elite fights in the map.
- A2–A4: normal enemies, elites and bosses each get deadlier (damage).
- A5–A6: less healing after bosses; the run starts wounded.
- A7–A9: normal enemies, elites and bosses get tougher (HP).
- A10–A11: a permanent junk card from the start; one fewer potion slot.
- A12–A16: an economy squeeze (fewer upgraded card rewards, less boss gold, less max HP, harsher events, pricier shops).
- A17–A19: normal enemies, elites and bosses get **new or harsher move patterns** (behaviour).
- A20: a second boss at the end.

Mechanics:
- **One rule per step**, so each new tier is learnable and its effect is felt.
- **Cycling targets.** The ladder takes turns hitting enemy offence, enemy durability, player sustain, player economy and enemy behaviour. No single build answer solves every step.
- **Behaviour changes come last**, after players know the base patterns. Changing the pattern is the deepest pressure.
- **Choice of risk inside the run (RECALL).** Elites are optional fights on the map that pay better rewards, so the player still sets local difficulty at any ascension level.

Relevance: R2 (a cumulative ladder with one learnable rule per step), R3 (the top tiers change behaviour, not stats).

### 1.5 Vampire Survivors: Curse (SEARCH)

Curse is a **player stat** that raises enemy speed, health, spawn quantity and spawn frequency by its percentage. Per-rank permanent upgrades give up to +50%, run items add more, and there is no cap. The on-screen enemy count is capped (500) whatever the Curse.

Mechanics:
- **Difficulty as something the player buys.** Players take Curse on purpose because more enemies means more XP, so harder also means faster growth. The game ties threat to the power *income* itself.
- **A run-time opt-in**: picking a Curse item mid-run is a choice to raise difficulty.
- **Hard caps** on entity count stop the game from breaking down, with the extra difficulty moving into speed and HP.
- **Built-in time pressure (RECALL).** The baseline spawn curve rises with time, and a fixed-time "reaper" ends any run that lasts too long. The clock bounds everything.

Relevance: R1 (more threat means faster power, so the player's growth rate is matched by design), R2 (opt-in difficulty as a stat or item).

### 1.6 Balatro: stakes and blind scaling (SEARCH)

**Blind scaling (RECALL).** Each ante sets a **fixed required score** for its small, big and boss blinds. Score demands outrun a linear build by design, so the player has to **scale multiplicatively** to keep up. The threat is a schedule, not a reaction, and a build that stops scaling dies on schedule. **Boss blinds** each carry one rule that blocks a strategy (for example, debuffing a suit or hand type), so a narrow build has a known kind of check coming.

**Stakes** are 8 cumulative tiers. White is the base, and each later stake adds one rule:
- **Red:** the Small Blind pays no reward money.
- **Green:** the score curve rises faster per ante.
- **Black:** shop jokers may be "eternal" (cannot be sold or destroyed).
- **Blue:** one fewer discard.
- **Purple:** the score curve rises faster again.
- **Orange:** shop jokers may be "perishable" (debuffed after a few rounds).
- **Gold:** shop jokers may be "rental" (an upkeep cost each round).

Mechanics:
- Higher stakes mostly make **player power harder to buy and keep** (stickers on purchases, less income, fewer resources). Only two of the seven raise the target directly. Squeezing the *power side* is a separate lever from raising the *threat side*.
- The sticker rules are **probabilistic tags on offered upgrades**. That maps directly onto a draft: an offered card may come with a drawback.
- Win-to-unlock per deck and stake gives a long ladder of goals.

Relevance: R1 (scheduled multiplicative targets force the player to scale), R2 (squeezes on the power side as tiers, stickers on offers).

### 1.7 Kingdom Two Crowns' own pacing (DUMP, INFERRED where marked)

These are facts read from our dump (`dump/ilspy-cs/Assembly-CSharp`, `cpp2il-isil-annotated`):

**Wave content.**
- A `Wave` asset holds one `AnimationCurve` per enemy kind, keyed on day: `numTrolls`, `numToughTrolls`, `numSquids`, `numBosses`, `numKillerBosses`, `numStealers` (defaults to flat 0), `numBossWithStealers`, `numGauntletBosses`, `numCrushers`, `numKnights`, `numLurkers`.
- A `Wave` also has `SpawnDuration`, `spawnOnBothSides` and a `WaveType`.
- The schedule is an authored **curve per enemy kind over days**, not a budget.

**Wave profile.**
- `WaveProfile` holds `regularWave`, `bossWave`, `recoveryWave`, `retaliationWave` and a `rampupCurve`.
- `Director.AddCycle` calls `GetWaveProfileForDay`, `GetDayTypeForDay`, `PickDays` and `AddDay`.
- `Day.DayType` is `firstDay`, `firstDayOfSeason`, `recoveryDay`, `normalDay` or `bossDay`.
- `Director` holds `regularDays`, `bossDays` and `recoveryDays`. Day types come from `LandData.GetDayTypeForDay`. That they are an authored per-land schedule is INFERRED.
- That the game's own rhythm runs **normal → boss → recovery**, a scheduled cousin of L4D's build-up, peak and relax, is INFERRED from the day types and lists; the order was not traced.

**Building a wave.**
- `EnemyManager.GetEnemies(wave, targetDay, multiplierDay, daysOnCurrentIsland, ...)` reads `BiomeHolder.difficultyLevels[CampaignSaveData.current.difficulty]` (a `DifficultyData`) and `Director.GetWaveRampupMultiplier(day)`.
- It then calls `AddEnemies(type, curve, day, multiplier, ...)` once per category. This is the call `rules.rs` already hooks.
- `GetWaveRampupMultiplier(day)` evaluates an `AnimationCurve` (`get_keys`, `Evaluate`) and reads `CampaignSaveData.current`. `CampaignSaveData.ApplyRampupDays` calls `Director.SetIslandLandDate`. That the rampup curve eases waves in over the days after a landing is INFERRED from those names, not traced.
- The per-category product (difficulty multiplier × rampup × curve value) is INFERRED from the call list, not traced instruction by instruction.

**`DifficultyData` (the game's own tiers).**
- Levels: `Peaceful`, `Easy`, `Normal`, `Hard`, `VeryHard`.
- Fields:
  - `difficultyMultiplier`, `difficultyMultiplierBosses`, `difficultyMultiplierBBBCrushers`
  - `retaliationMultiplier`, `portalDefenseMultiplier`, `eventMultiplier`
  - `portalHealthAddition`, `levelSizeAddition`, `maskedTrollHealthAddition`
  - `BerryBushCount`, `FallingStoneToughTrollChance`, `BBBDefenseCooldown`
  - `allowAchievements`
- The game's tiers are a **vector of separate dials** (count, boss count, retaliation, portal toughness, the food economy, map size), not one number.

**Retaliation.**
- `EnemyManager` has `_retaliationsQueued`, `_retaliationCountdown`, `retaliationDelayHours`, `_numRetaliationWavesSpawned`, `_nextRetaliation` (a side) and a "Retaliation" blender state, which darkens the screen.
- That attacking Greed's portals queues these **punitive waves**, telegraphed by the darkening, is RECALL from play; only the field names were read. If so, it is player-chosen escalation with a fair warning.

**Built-in signals (from play, RECALL).**
- Sunset and night, the blood or red moon (a sky colour change plus music, synced by `StartRedMoon`/`ClearRedMoon`), and a boss night.
- Enemies arrive from a known side, and portals are visible.
- Kingdom telegraphs **when** and **where**, and the player prepares walls and archers in the daytime lull.

Relevance: R4 (the hook point and the native multipliers already exist and are separate dials per category), R1 (a built-in schedule with peaks and relief), R2 (the native `DifficultyData` tiers are a template for a dial vector).

---

## 2. Cross-cutting mechanics

### 2.1 Power-budget models

There are two families:
- **Threat-budget only (scheduled):** threat = f(progress, time, players, tier). Player power is never measured. Balatro antes, Kingdom wave curves, Hades depth and StS acts all work this way. It is easy to reason about and impossible to game. A strong build *will* outpace it locally, and the designer sets the curve steep enough that only a good build keeps up.
- **Budget with a power estimate:** threat tracks an estimate of player power, such as item count, levels or a DPS proxy. Few shipped roguelites do this openly, and the RoR coefficient pointedly leaves items out. The usual reason: an estimate that reacts to power taxes every pickup and makes upgrades feel pointless (see 2.4).

The middle path, seen in Vampire Survivors and the RoR shrine:
- the player's **choices** (taking Curse, using a shrine, picking a risk) move the budget;
- the player's **power** does not move it on its own;
- the player can then *feel* power as power, and still buys difficulty to make it harder.

Draft-specific idea (from Balatro): budget the **offers** as well as the threats. Reward supply and threat budget are separate tracks with separate player-count scaling. This is the RoR scene director's split between interactable and monster budgets.

### 2.2 Threat directors with credits

The common anatomy (RoR2 is the clearest; L4D is the adaptive form):
- **Income.** Credits per tick, or a lump at an event, = base × difficulty coefficient × player term × director multiplier.
- **Catalogue.** Spawn cards with a cost and a weight, filtered by what is eligible (biome, stage, minimum tier). New enemy kinds join as cards with their own cost and first-eligible point.
- **Elite markup.** Buying a stronger version of a card costs a multiplier on its price (×6, ×36). The director upgrades quality when it is rich.
- **Anti-flood rule.** If credits far exceed a card's elite cost, skip cheap cards. High budgets turn into **quality, not quantity**, which bounds entity counts.
- **Caps.** Max live enemies, and rollover of unspent credits.
- **Several directors** with their own multipliers: ambient, objective-event and boss lump. A peak is made by turning one on, not by raising everything.

Kingdom's `AddEnemies(type, curve, day, multiplier)` is a **per-category multiplier** on an authored curve, not a credit catalogue. A credit layer would sit *on top*: buy extra cards or upgrades with the extra budget. This is INFERRED feasibility, not checked against hooks.

### 2.3 Scheduled vs adaptive scaling

| | Scheduled | Adaptive (performance-based) |
|---|---|---|
| Driver | time, depth, day, tier | stress (damage taken, near-misses), sometimes success |
| Feel | fair, learnable, beatable by planning | dramatic, varied, hard to read |
| Risk | strong builds outpace it; weak ones fall off a cliff | punishes good play if it reads success; players can game it |
| Shipped examples | Balatro, StS, Hades depth, Kingdom days | L4D rhythm; RoR partly (time is a proxy for opportunity) |

The proven hybrid (L4D): a **scheduled ceiling and envelope** (the map, bosses, difficulty setting), with **adaptive timing inside it** (when the next peak comes and how long the relief lasts). Adapt the rhythm to **stress**, keep the scale on schedule. Kingdom's day/night already supplies the envelope.

### 2.4 Rubber-banding pitfalls (punishing good play)

From design knowledge (RECALL) and the systems above:
- **Taxing power.** If threat scales with measured player power, each upgrade is partly cancelled, and players learn that picking cards is pointless or even harmful. This is the "level-scaling" complaint from open-world RPGs.
- **Reading success as a signal to push harder.** Rewards failing on purpose and sandbagging, and makes the best players feel treadmilled.
- **Adapting in the middle of a fight.** Changing difficulty while a fight is on feels like cheating. L4D's Peak Fade exists precisely to wait for a natural break.
- **Invisible scaling.** Players cannot learn a rule they cannot see, so a loss feels arbitrary. RoR shows a bar, Hades shows Heat, Balatro shows the target score.
- **Catch-up that erases decisions.** Mercy mechanics for struggling players (fewer enemies after deaths) are fine as *relief timing*, but must not refund bad strategy.
- **Co-op specifics.** Scaling to the *strongest* player abandons the weak. Scaling to the *average* lets one carry trivialise it. L4D's **max intensity** rule protects the most stressed player only in *timing*. RoR scales the budget to *headcount*, never to individual power.

The safe inputs are progress, time, headcount, opted-in tier and stress, used for timing only. The risky inputs are measured power and success rate.

### 2.5 Tiered opt-in modifiers

There are two shapes:
- **Cumulative ladder** (StS Ascension, Balatro stakes, RoR Eclipse): a fixed order, one rule per step, each unlocked by winning the previous one. It is learnable, gives a clear brag ladder and is easy to balance step by step.
- **À-la-carte budget** (Hades Heat): many conditions with point values, and the total is the tier. The player shapes the kind of hard. It is harder to balance, because some sets are much easier than their score.

Patterns inside the tiers:
- **Each step hits a different axis**, and the axes repeat in a cycle:
  - enemy offence;
  - enemy durability;
  - enemy count or composition;
  - enemy behaviour (new moves);
  - player sustain;
  - player economy;
  - drawbacks on offers (Balatro stickers).
- **Behaviour or composition steps feel the most interesting.** Pure stat steps feel like a grind.
- **Steps that squeeze the power side** (fewer rerolls, drawback-tagged offers, less income) make drafting harder without inflating enemy HP.
- **A reward per new step** (Hades bounties, Balatro unlocks) pulls players up the ladder one step at a time.
- **Slope instead of offset** (RoR tiers change how fast it ramps): a high tier starts fair and becomes brutal, so early play stays readable.

### 2.6 Elite and champion modifiers

- **A stronger version of a known foe**, marked visually: RoR elite auras, Hades armor outlines. The player reads it at once and the cost of teaching it is low.
- **Priced as a multiple of base cost**, so the budget decides how many elites appear (RoR ×6 and ×36).
- **Affix families** add a **verb**, not just stats: fire trails, on-death effects, shielding allies, blinking. Stacking traits on elites at higher tiers (Hades' elite-trait condition) is a tier lever.
- **Tier gates** (RoR tier-2 elites only from a later stage on) keep the strongest affixes out of early play.
- **Elites as optional risk-for-reward** (StS map elites, RoR shrine, Kingdom's attacks on portals) let the player choose to meet them.
- **Armor or stagger immunity** as an elite trait (Hades) checks a build's answer to bulk, which a damage-only draft may lack. A build-check, not a stat tax.

### 2.7 Telegraphing threat so it feels fair

- **When.** Fixed or visible schedules: Kingdom's sunset, red moon and boss nights; the RoR HUD bar; the Balatro ante target; Hades Heat shown before the run.
- **What.** Show the boss rule or encounter type before commitment (the Balatro boss blind is shown in advance; StS shows elite and boss icons on the map).
- **Where.** The side of arrival, visible spawn points (Kingdom's portals).
- **Why.** Punitive escalation tied to a visible cause, such as Kingdom's retaliation after a portal attack, with its own blender state.
- **Elites and new kinds in these games** are readable on first contact, through a distinct silhouette, colour or sound. Unfair is when the player could not have known; hard is when they knew and still struggled.
- **Relief is visible too.** Kingdom's daytime and recovery days, and L4D's relax, tell the player "now prepare". Preparing during the calm is where the player's power choices pay off.

### 2.8 Stacking multipliers (player count × tier × progress)

- **RoR puts headcount inside one coefficient** with time and stage: `(playerFactor + time*timeFactor) * stage^k`. Headcount adds and also steepens the time slope a little (`players^0.2`). Tiers change only the time slope.
- **The outer product is the alternative**: `factor = playerFactor * tierFactor * progressFactor`. It is simple but grows fast. At N=6 (×2.0 cap) on a high tier the result can pass any authored range. Kingdom's `AddEnemies` multiplier is already one such outer product (`DifficultyData` × rampup × curve, INFERRED), and `rules.rs` multiplies in once more.
- Ways shipped games keep stacks bounded:
  - caps on the combined product or on live entities (RoR 40, VS 500, `rules.rs` `max_multiplier`);
  - turning extra budget into quality rather than quantity (RoR too-cheap rule);
  - keeping player-count scaling to the *count* axis and tier scaling to the *verb and economy* axes, so the two do not compound on one number. This is INFERRED as a principle; RoR comes closest.
- **Reward scales by headcount separately from threat** (RoR interactable credits +50% per player). In co-op drafting, more players also means more picks (AUG-MECHANICS.md §7 notes this), and that power has to be counted somewhere.

### 2.9 New enemy kinds as pressure, not volume

Seen across the sources:
- **Composition beats count.** StS's top tiers, Hades' new boss moves and region enemy pools all raise difficulty by asking a *different* question (ranged vs melee, area denial, summoners, armor, wall-breakers, stealers).
- **New kinds tend to check a gap a build can leave** (Hades armor, Balatro boss rules). Gaps a Kingdom draft could leave include anti-wall, anti-archer, fast flankers, armored bulk and support or healers. A narrow build then meets its weakness on a schedule.
- **Kinds enter by eligibility point** (the first day, tier or stage a card can appear) and at a **cost** in the budget. A new kind then *replaces* some volume rather than adding to it, which also helps the entity count.
- **Kingdom precedents.** The `Wave` curves per kind already stage the arrival of crushers, gauntlet bosses, lurkers and knights over days. New kinds fit the same per-kind curve, or a credit catalogue on top.

---

## 3. Pointers by requirement (which mechanics above bear on each; not a design)

- **R1, pace but hard:** scheduled threat budgets that ignore measured power (2.1, 2.3); stress used only to time peaks and relief (1.2); difficulty the player buys for more power (1.5, the RoR shrine in 1.1); pitfalls in 2.4.
- **R2, tiers:** cumulative ladders with one rule per step cycling through axes (1.4, 1.6); Heat-style point budgets (1.3); tiers that change the slope (1.1); Kingdom's native `DifficultyData` dials (1.7); shapes compared in 2.5.
- **R3, enemy kinds:** costed, eligibility-gated cards (2.2); kinds that check a build gap (1.3, 1.6, 2.9); readable first contact (2.7); elites with verbs (2.6).
- **R4, rules.rs:** headcount inside the budget formula vs an outer product, with caps (2.8); reward supply scaled on its own track (1.1 scene director).

---

## Sources

Risk of Rain 2:
- Directors (wiki.gg, fetched): https://riskofrain2.wiki.gg/wiki/Directors
- Difficulty (wiki.gg, fetched): https://riskofrain2.wiki.gg/wiki/Difficulty
- Directors (Fandom): https://riskofrain2.fandom.com/wiki/Directors
- Difficulty (Fextralife, a different coefficient form): https://riskofrain2.wiki.fextralife.com/Difficulty

Left 4 Dead (primary):
- Mike Booth, "The AI Systems of Left 4 Dead" (Valve, 2009): https://steamcdn-a.akamaihd.net/apps/valve/2009/ai_systems_of_l4d_mike_booth.pdf
- Mike Booth, "Replayable Cooperative Game Design: Left 4 Dead" (GDC 2009, not fetched): https://cdn.fastly.steamstatic.com/apps/valve/2009/GDC2009_ReplayableCooperativeGameDesign_Left4Dead.pdf

Hades:
- Pact of Punishment (Fandom): https://hades.fandom.com/wiki/Pact_of_Punishment
- Heat and bounties explained (GameSkinny): https://www.gameskinny.com/tips/hades-pact-of-punishment-conditions-bounties-heat-explained/
- Armored enemies (Fandom): https://hades.fandom.com/wiki/Armored_enemies
- Encounter system (a fan code analysis, unverified): https://deepwiki.com/zhang-wen-guang/Hades/2.3-encounter-system

Slay the Spire:
- Ascension (Fandom): https://slay-the-spire.fandom.com/wiki/Ascension
- Ascension guide (PocketGamer): https://www.pocketgamer.com/slay-the-spire/ascension-guide/

Vampire Survivors:
- Curse (wiki): https://vampire.survivors.wiki/w/Curse
- Curse (Fandom): https://vampire-survivors.fandom.com/wiki/Curse

Balatro:
- Stakes (Balatro Wiki): https://balatrowiki.org/w/Stakes
- Stakes (Fandom): https://balatrogame.fandom.com/wiki/Stakes

Kingdom Two Crowns (our dump, buildid 27314101):
- `dump/ilspy-cs/Assembly-CSharp/`: `Wave.cs`, `WaveProfile.cs`, `Day.cs`, `Director.cs`, `DirectorEvent.cs`, `DifficultyData.cs`, `EnemyManager.cs`
- `dump/cpp2il-isil-annotated/Assembly-CSharp/`: `EnemyManager.txt` (`GetEnemies` call list) and `Director.txt` (`AddCycle` call list)
- See research/DUMP.md for the lookup recipe, and docs/design/RULES.md §4 for the player-count factor.

RECALL sections (not re-fetched): the RoR Eclipse level list, Hades boon and depth scaling, and the general pitfalls in 2.4.
