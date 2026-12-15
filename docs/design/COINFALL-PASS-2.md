# Coinfall pass 2: an economy-first rework of the writ pool

Status: built in part, 2026-12-13 (branch `worktree-wf_89561260-959-5`). §12 lists what was built, how it differs from this design, and what is parked.
Inputs:
- the card audit of the 100 writs (2026-12-13);
- web research on how the Two Crowns economy plays (Kingdom fandom wiki through its API, Steam discussions, reviews);
- the dump (`dump/ilspy-cs`, names only, no code);
- Stephen's notes. He said: "players generally get a lot of coins very fast, and when they don't have coins, it matters more", "3 coins for killing a portal?", trees, "larger and larger bags", and "pick up homeless dudes at encampments … drop off in their castle to get with coins later".

Number labels: **[live]** read in a running game (repo docs). **[C#]** a field initializer in the dump; a prefab may override it. **[web]** community sources, not verified. **[guess]** my own estimate. **[sim]** DIFFICULTY-SIM's crew model.

---

## 1. Principles

1. **Coins are plentiful most of the run and scarce in four windows.**
   - The purse holds about 40 coins comfortably and about 50 overfilled [web]. A good summer day fills it.
   - The windows where coins are scarce are:
     - **landfall**: you arrive with only the purse, and the crew's coins are spent on the voyage;
     - **winter**: farms stop, and players report sitting at 0 for days;
     - **right after Greed hits or a raid**;
     - **the first days of island 1**.
   - A flat coin reward is only allowed if it does one of these:
     - (a) **pays inside a scarce window**;
     - (b) **scales with the island number**;
     - (c) **tops the purse up to a number** instead of adding a fixed amount, so it never spills out of a full bag;
     - (d) **turns surplus into something that is not more coins in the bag**: stash, gems, people, a winter store.
2. **Never pay into a full bag.** Coins dropped at the feet of a full purse fall out, and half land in the river.
   - New coin rewards are "top up to N" (straight into the purse), or are dropped at the castle or the event's own spot.
   - "At the monarch's feet" stays only where the spectacle is the point.
3. **A writ changes how you play.** Each card should raise a question the player did not have before:
   - Fell the forest for coins, and lose the vagrant camps that need its trees?
   - Ferry people now while you are poor, and hire them later when you are rich?
   - Bank coins for the winter interest?
   - Ride into a portal fight for the plunder sack?
   
   Invisible stat bumps survive only as the standing filler that the screen supply rules need (§5).
4. **Noticeable within a day or two.** Every coin card says when it pays. Each payout has a sound, and a flash where possible:
   - the bag's own upgrade sparkle (`CurrencyBag.PlayUpgradeEffect`);
   - the passenger pickup and drop sounds.
5. **Unread prefab values never carry a design.** Some amounts are unknown until read live: tree yield, chest amount, boar reward, merchant coins. Rules about them are written relative to the value ("the rolled yield again", "at least 2", "×1.5"), so they hold whatever the prefab says.
6. **The guards stay as they are.**
   - The 1.5× carry guard on personal weight stays.
   - The Loud limit (3 in the kingdom) stays.
   - Every writ's `power_weight` stays its Tithe: Copper 3, Gem 6, Crown 10, "+5" where printed.
   - I argue for **no** guard change. The new coin writs mostly move coins in time, from summer surplus into the scarce windows, so they add less real power than their face value. The tier weights already over-bill them, which is the safe side.
   - The Crown that changes the loss condition (Strongbox) prints Tithe +5.
7. **A tuning and additions pass, not a purge.** Stephen: "A lot of your cards are really good by the way so hopefully you don't get rid of the good ones."
   - Every card that is fun and clear stays as it is; only numbers that are off are retuned.
   - Cuts are limited to no-ops, duplicates of a kept card, and cards nobody could see in play; each cut names its reason (§3.4).
   - Verdicts over the 100: **61 keep, 9 retune, 9 rewrite, 21 cut, 13 new**. That makes a 92-card pack: 76 cards drafted in game once wired, 12 Greedmarks and 4 later.
   - Saddle drops from 29 duplicate-heavy writs to 21. Nine of the cuts are Saddle cards, all duplicates or a Crown that Coppers reach.

---

## 2. New verbs and hooks, ordered by value against work

The order is value per piece of work. ★ marks the two mechanics Stephen asked for by name. They are big enough to be their own build waves, so the builder can start them alongside wave 1 instead of after it, because they touch different files.

| # | Verb / hook | What it is (authority, hook point, caps) | Work it needs | Cards it unlocks |
|---|---|---|---|---|
| V1 | **Event and amount bundle** | Raise `land` (Facts already polls the land), `red_moon_clear` (the blood moon is over at dawn) and `season_spring` (closes a winter window). New `per` counts: `island` (1-based island number of the reign) and `players` (monarchs present). New `amount_per_island = b`, giving `amount + b·island`. New `cap_per = "island"` per writ key; the bookkeeping exists. All host. | `game.rs` EVENTS and COUNTS, `effects.rs` Payout; no game hook Also **`at = "castle"` for card payouts**: today only the Bounty rank bonus drops at the castle (`effects.rs` At::Castle), and the loader's `spawn` drops at most 12 (`MAX_DROPPED`) and puts the rest into the purse. For castle drops the rest must instead fall in further bursts of 12, 0.5 s apart, because a castle pile has no bag to overflow. | Breaker's Share, Moonspoil, Pauper's Dawn, Winter Stores, Landfall Purse, Tithe Barn |
| V2 | **`top_up` action and `when_purse_at_most`** | `action = "top_up", to = N (+ to_per_island = b)`. The host decides that the event fired and sends a new `TOPUP {key, to}` (a PAY variant) to the owner, or applies it locally for its own monarch. The **owner** reads its own purse (bag plus stash, V4), adds `max(0, to − purse)` coins straight into the wallet the way PAY does today, plays the coin pickup sound and the bag's upgrade sparkle, and books the amount for the cap. `when_purse_at_most = M` is checked on the owner at the same moment; no top-up when over M. | PAY path exists (`net.rs`), `wallet_of` exists; new message kind, owner-side reader | Pauper's Dawn, Winter Stores, Landfall Purse, Gilded Bait and Hungry Dark (when Greedmarks are wired) |
| V3 | **fields.txt additions** (TOML-only after this) | `Deer.numCoinsDropped` int host (2 [C#], 3 [web]); `Chest.currencyAmount` int host, reapply OnEnable, never `ChestData` (live check: is it read at open, or replaced by `Fill` on load?); `Banker.dailyInterest` float, `Banker.maxInterest` int, host; `Boar.killReward` int host; `PayableFishingRod._coinYield` IntRange host (generalise the IntRange support that today exists only for `ForageableBush.coinYield`, shift only). | offsets from the dump, one live read each, IntRange generalised to a second class | Fat Game, Grave Silver, Moneylender's Favour, Winter Larder |
| V4 | ★ **`stash`: the saddlebag** (the bag ladder) | Per monarch, owner side. Pre-hook `Player.CoinFellFromBag`: a coin that would fall out of a full bag goes into the stash while it has room. The coin object is despawned, with a soft coin sound, and never reaches `Wallet.DropCurrency` or `Droppable.DropInWater`. **Refill:** every 0.3 s, if the purse holds ≤ 30, one coin moves from the stash into the wallet, until the purse holds 35 or the stash is empty. It stops below the comfortable size, so refills never overflow again. **No refill from dusk to dawn, and none within 5 s of a hit** [C2]: otherwise the stash refills an emptied purse within 0.3 s, so the purse is never empty under attack and every Deep Pockets holder gets stash-many coins of crown armour, which is Strongbox's job. Ops: `stash_capacity` (add), action `stash_fill` (fill to capacity or by `amount`), flag `stash_armour` (Strongbox), action `stash_press` (Goldsmith's Press), flag `stash_shared` (co-op). **Sync:** new `STASH {count, cap}`, owner→host, debounced 1 s; host→all in STATE. **Save:** the host sidecar per slot (`stash`), benched with the hand when a player leaves (AUGMENTS §5.4). **Crossing:** the stash sails with its monarch. **HUD:** a small pixel-art sack beside the purse with 4 fill steps (art through SPRITE-STUDIO), plus the bag's `PlayUpgradeEffect` on every new rung. The vanilla bag type is **not** swapped and `unlockedCurrencyBagType` is never written. Optional later: a visual-only swap to `CurrencyBagType.Hermes` at rung 3 if a live check shows its bag array exists without the DLC, holds more, and is restored on exit. | one pre-hook, one tick, one message, sidecar field, one small sprite | Deep Pockets, Strongbox, Plunder Sack, Goldsmith's Press, Shared Saddlebags, Siegebreaker's Charter |
| V5 | **`tree_felled` event** | Host. Post-hook `WorkableTree.OnJobFinish`, or subscribe `WorkableTree.OnTreeChopped`, whichever gives the tree's position and the rolled `coinYield`; read it live first. New action option `at = "event"` spawns at the tree with the game's own `CurrencyManagerExt.SpawnCurrency` and drop force, so the coins pop and fall exactly as vanilla tree coins do and whoever reaches them first takes them. Options: `repeat_yield = true` rolls `coinYield` again for each extra burst, `min_each = N` pads a burst to N, `gem_chance = p`, `delay = 0.4` s between bursts. | one hook, one event, spawn at a position | Twin Rings, Golden Grove |
| V6 | **`harvest` event and `store` action** | Host. Post-hook `Farmland.DropCoins` (the harvest drop; the empowered branch is visible in the call graph). `store`: a per-writ counter in the sidecar (`granary`), with a capacity of `cap + cap_per_island·island`. `release`: on a named event, drop `store/k` coins at the castle each time for k events. The castle drop uses the existing At::Castle. | one hook, counter in the sidecar | Tithe Barn (Granary) |
| V7 | **`purse_robbed` event and `repay`** | Owner. Post-hook `Player.OnReceiveDamageHandler`: the wallet coin count before minus after is the theft, from vanilla's own drop through `DropCurrency`. A per-writ ledger in the sidecar. `repay` at `day_start`: `top_up`-style direct pay of `share × ledger`, capped per day, then the ledger clears. | one hook, wallet delta, ledger | Grudge Ledger |
| V8 | ★ **`carry_vagrants`** | Host authority (`Beggar` and `BeggarCamp` are `IAuthorityReq`). Full rules in §4.1. Host sweep every 0.25 s; despawn and spawn of vagrants; new `RIDERS {player, n}` host→all message; rider sprite on the steed, following `HandleSteedChange` the way `PlayerCargoCarrier` does; the damage rule; delivery and landfall carry. | the largest piece: sweep, networked despawn and spawn path (live find), one new message, art, the delivered-vagrant hold (§4.1 live check) | Ragged Riders, Poorhouse |
| V9 | **`promote` and free recruit** (already designed, not wired) | Host: turn a vagrant into a peasant, optionally with a tool. The Camp Full bonus (#38's effect) is the same code. | the promote half of the old plan | Hand-Me-Downs, Poorhouse, Camp Full |

**V2 is the keystone.** It is what makes coin rewards safe against the physical bag, and it is cheap. **V4 is the most valuable single mechanic:**
- it ends the "overflow into the river" tax;
- it turns summer surplus into landfall and winter money (the stash sails);
- it carries a whole family of cards.

**V8 is the most fun and the most work.**

Not possible today (parked, §10):
- "farms work through winter": `World.IsWinter` is one global getter, so faking it would also unfreeze bushes and critters;
- "the merchant follows you to islands 3-5": the spawner is per island and placed by level data.

---

## 3. The pool

Columns: **#** card number (new ones start at 137). **Tier/Scope**: C = Copper, G = Gem, Cr = Crown; P = personal, A = area, K = kingdom, All = every monarch. **Code**:
- **T**: TOML only;
- **T+F**: TOML plus a fields.txt line (V3);
- **Vn**: needs verb n.

Seals: a number is the last seal; ∞ is standing with its fade.

### 3.1 Coin and economy cards (the point of this pass)

| # | id | Name | Verdict | Tier/Scope | Banner | Player text | Exact effect | Code |
|---|---|---|---|---|---|---|---|---|
| 137 | twin_rings | **Twin Rings** | NEW | C / K, seals 2 | Sheaf | Every tree you fell rolls its coins twice. | `on_event tree_felled` → `spawn_currency at=event repeat_yield=true` (one extra burst, 0.4 s after the vanilla one). Text says "rolls" because vanilla trees only *sometimes* drop coins [web], so a second roll of a zero-coin tree is often zero [C10]. **Seal 2:** `min_each = 2` on both bursts, the vanilla one included, so every tree pays at least 4; this is the "guaranteed dual drop" Stephen asked for. Uncapped while the forest is the cap; **if live read 9 shows trees regrow, the seal-2 padding is capped at 30 trees an island** [C10]. **The decision it creates:** vagrant camps need a tree on each side, and clearing forest for coins removes camps. Host. | V5 |
| 138 | golden_grove | **Golden Grove** | NEW | Cr / K, gate `sheaf>=3` | Sheaf | Felled trees burst with gold, and some hide a gem. | Two extra bursts (`repeat_yield`, `min_each = 2`) and `gem_chance = 0.2` per felled tree, at most 3 gems a day for the whole kingdom (was "3 a day ÷ players", ambiguous), inside the shared writ gem cap (C8). Excludes nothing; stacks with Twin Rings up to 4 bursts. Tithe: Crown 10. Host. | V5 |
| 14 | tithe_barn | **Tithe Barn** → "the Granary" | REWRITE | Cr / K, gate `sheaf>=3 or statue:farmer` | Sheaf | Every harvest lays a coin by in the granary; it opens in hard times. | `on_event harvest` → `store 1` (a blessed field stores 3), capacity `(20 + 10·island) × players` and harvests store `1 × players` [C11]: a kingdom card's store was solo-sized, so a 4-player crew got a quarter of the per-player value for a Crown. The releases below drop per-player shares at the castle. The granary opens in the three scarce windows, whichever comes first: **`red_moon_clear`** (half the store, the morning after a blood moon, about 2 per island [sim]), **`land`** (the whole store, at the new castle; it is the only thing that carries across the sea), and **`season_winter`** (a quarter at first snow and at each of the next 3 winter dawns). Island 1 sees its first payout at its first blood moon, so the card shows itself every island, not once per winter. A pixel-art grain-sack counter by the purse shows the store. The field still pays its own 6 [live]. Tithe +5 (15). Replaces the dawn trickle, which paid at most 6 a day and may have paid 0 if `_isFarmed` is false at dawn. | V6 |
| 76 | dawn_alms | **Pauper's Dawn** (renamed) | REWRITE | C / P, seals 2 | Sheaf | Wake with an empty purse and the crown sees you right. | `day_start` → `top_up to = 8 + 2·island` `when_purse_at_most = 5`. **Seal 2:** `to = 12 + 3·island`, `when_purse_at_most = 10`. Cap 1 a day **and 3 an island (seal 2: 4)** [critique C1]. The purse counts bag plus stash **plus the banker's balance ÷ players** [C1]: the banker holds any amount, so without this a player who banks everything at dusk wakes "broke" every day and draws 10-18 free coins daily. Pays only when you are broke, so it is useless when rich and generous when poor, which is exactly what Stephen described. **Anti-gaming:** the purse is read at dusk and again at dawn, and both readings must be at or under the limit, so dropping coins at the wall before dawn does not trigger it (coins dropped at night also mostly vanish after 2 minutes [web]). | V1, V2 |
| 78 | winter_stores | **Winter Stores** | REWRITE | C / P, seals 2 | Sheaf | At first snow your purse is filled for the cold. | `season_winter` → `top_up to = 25` (seal 2: 40). **Cap 1 per winter** (not per island: a winter can span a crossing) [C12]. **Offered only in autumn and winter** (new GateCond `season:autumn,winter`); drafted mid-winter, it pays at the next dawn instead of waiting a whole year [C12]. | V1, V2 |
| 145 | winter_larder | **Winter Larder** | NEW | C / K, seals 2 | Sheaf | Bushes and nets give more when the land is bare. | `ForageableBush.coinYield` +1 (IntRange shift; berries are winter-only). `PayableFishingRod._coinYield` +1. `Boar.killReward` ×1.5. Each seal again; caps: bush +2, rod +2, boar ×2. Every one of these is a winter or all-year source, so this is the drought card. **Offered only in autumn and winter** (same GateCond as Winter Stores) so the bush and boar halves are seen soon after the pick [C12]. | T+F (V3) |
| 90 | landfall_purse | **Landfall Purse** | REWRITE | C / P, seals 2 | Saddle | Step ashore with a full purse. | `land` → `top_up to = 30` (seal 2: 40; was 45, above the comfortable bag, see C5). Cap 1 per island. Moved from `later` to launch once V1 and V2 are in. | V1, V2 |
| 148 | moneylenders_favour | **Moneylender's Favour** | NEW | G / K | Sheaf | The banker pays more, and double through the winter. | `Banker.dailyInterest` +0.03 (0.07 → 0.10 [C#]) and `Banker.maxInterest` ×2 (8 → 16 [C#]). Window `season_winter → season_spring`: `dailyInterest` ×2 again (cap 0.25). The identity card for players who bank. Needs a town hall, so it is offered only after the first banker deposit is seen (gate `banker_used`, a new GateCond; until then gate `sheaf>=3`). | T+F, V1 (window) |
| 93 | rich_loam | **Rich Loam** | RETUNE | G / K, seals 2 | Sheaf | Blessed fields yield far more. | `Farmland._empowerExtraCoins` +3 (5 → 8 [C#]), seal 2 → 11. Was +1, which nobody could see. | T |
| 141 | goldsmiths_press | **Goldsmith's Press** | NEW | G / P, seals 2 | Sheaf | Coins that would spill from a full purse are pressed into gems. | Overflowing coins, after the stash has taken what it can, are counted instead of falling: every 12 becomes 1 gem into the purse, with the upgrade sparkle. At most **2 gems per island** (seal 2: 3), so it never outpaces Gem Hound (2 per island) as a gem source, and inside the shared writ gem cap (C8). Summer surplus becomes the currency players say is always short. | V4 (`stash_press`) |
| 86 | breakers_share | **Breaker's Share** | REWRITE | C / A, seals 2 | Bounty | A crumbling portal spills its hoard at your castle. | `portal_crumble` → `spawn_currency at=castle amount = 4 + 2·island` per player (seal 2: `6 + 3·island`). Cap 3 crumbles per island. Island 1 pays 6, island 5 pays 14 per player, against 4 coins per squad sent and 5-11 coins of armour on each knight and squire [web]. | V1 |
| 77 | moonspoil | **Moonspoil** | REWRITE | G / A, seals 2 | Bounty | The morning after a blood moon, the night's spoil waits at the gate. | `red_moon_clear` → `spawn_currency at=castle amount = 3 + 2·island` per player. **Seal 2:** plus 1 gem per player, cap 1 a night. Pays after a raid, inside a scarce window. | V1 |
| 147 | grave_silver | **Grave Silver** | NEW | C / K, seals 2 | Bounty | Old ruins hold more than they seem. | `Chest.currencyAmount` ×1.5 (seal 2: ×2), reapply OnEnable, never `ChestData`. Island 1's three ruin chests (12 each [web]) pay 18 each, or 24 at seal 2, in the poorest days of the run. | T+F (V3) |
| 146 | fat_game | **Fat Game** | NEW | C / K, seals 2 | Yew | Hunted deer drop richer purses. | `Deer.numCoinsDropped` +2 (2 [C#], 3 [web]); seal 2 another +2. Archers hunt from day 1, so it pays early, when coins are scarce. | T+F (V3) |
| 149 | grudge_ledger | **Grudge Ledger** | NEW | C / P | Bounty | Every coin Greed knocks from you is written down; half comes back at dawn. | `purse_robbed` → ledger. `day_start` → repay `0.5 × ledger`, capped at `6 + 2·island` a day; the ledger clears. A post-raid card. | V7 |
| 30 | heralds_spurs | **Herald's Spurs** | RETUNE | G / P | Saddle | Your steed's gift comes back faster and costs nothing, and coin steeds drop more. | Keep cooldown ×0.5 and cost 0. Fix effect 3: `DropCoinsSteedAbility._numCoinsDropped` **+2** (it was +0, a no-op). | T |

### 3.2 The bag ladder (Stephen: "larger and larger bags")

| # | id | Name | Verdict | Tier/Scope | Banner | Player text | Exact effect | Code |
|---|---|---|---|---|---|---|---|---|
| 89 | deep_pockets | **Deep Pockets** | REWRITE | C / P, seals 4 | Saddle | Saddlebags catch the coins your purse can't hold. Each seal, a bigger bag. | Stash capacity by seal: **Belt Pouch 12 → Satchel 25 → Saddlebags 40 → Coffer 60**. Overflow fills it, and it refills the purse at ≤30 (V4). Every seal plays the bag upgrade sparkle, and the HUD sack gains a step. The stash sails with you, so a Coffer lands you on a new island with up to 60 + 50 coins. Was `Wallet.TotalCapacity` +200, which did nothing: 1000 is never the limit, the bag's physics are. | V4 |
| 139 | strongbox | **Strongbox** | NEW | Cr / P, gate `personal:saddle>=3 or portal_destroyed` | Saddle | An iron box behind the saddle that Greed must break before your crown. | Stash +40 (on top of Deep Pockets, or 40 alone). `stash_armour`: when a hit lands while the purse is empty and the stash holds ≥5, the hit spills 5 stash coins (vanilla drop and water roll) instead of taking the crown. The armour spends only the holder's **own** stash coins, never a Common Purse pool beyond what this monarch put in, and saves at most **8 hits a night** (40 ÷ 5) [C7]. Crown stealers are unaffected: they take the crown, not a hit. Tithe +5 (15), because it changes the loss condition. | V4 |
| 140 | plunder_sack | **Plunder Sack** | NEW | C / P | Bounty | Every portal you break sews a bigger sack. | `portal_crumble` → this monarch's `stash_capacity` +15 and `stash_fill amount=15`, up to 4 portals (+60) a reign. Unique, needs no Deep Pockets. This is the portal-kill bag upgrade that Eighties (the Bucket) and Call of Olympus (the pouch) use; their game text is not copied. | V4, V1 (`portal_crumble` exists) |
| 142 | shared_saddlebags | **Common Purse** | NEW | G / All | Saddle | The crew's saddlebags are one. | `stash_shared`: every present monarch's stash becomes one pool with the summed capacity, plus 15 per monarch. Overflow from any purse fills it, and refill feeds the emptiest purse first. **The pool lives on the host** [C15]: owners send overflow counts up (`STASH` delta) and the host answers refills with PAY, because two owners writing one pool race. Purse checks (`when_purse_at_most`) count the pool ÷ present monarchs. Solo: +15 stash. The co-op answer to "players hand coins over by dropping them". | V4 |
| 101 | siegebreakers_charter | **Siegebreaker's Charter** | RETUNE | Cr / K, gate as now | Bounty | Broken portals pay the realm. | Keep `Knight._portalDamage` ×1.25. Replace the attack-cooldown line: on `portal_crumble`, `stash_fill amount = 20 + 5·island` for every monarch (a monarch with no stash gets `spawn_currency at=castle 10`). It was "fill to full", which with Coffer + Strongbox + Plunder Sack is 160 coins per monarch per crumble [C3], plus 1 gem per player from the portal (cap 1 per crumble). It now pays off a portal economy instead of overlapping Portal Breakers. | V4, V1 |

**How the ladder reads in play.**
- *Seal 1:* "my coins stopped falling out." *Seal 2-3:* "I land on island 3 with 75-90 coins." *Seal 4:* "I sit on 110."
- The Sheaf Full bonus (overflow never falls in the river) still matters for what spills past the stash. The two compose.
- Co-op: each player seals their own bag. Common Purse is the one crew-wide bag writ.

### 3.3 The weird ones (Stephen: "pick up homeless dudes")

| # | id | Name | Verdict | Tier/Scope | Banner | Player text | Exact effect | Code |
|---|---|---|---|---|---|---|---|---|
| 143 | ragged_riders | **Ragged Riders** | NEW | C / P, seals 3 | Camp | Walk through a camp and its wanderers climb on behind you. Set them down at the castle, and hire them when you have the coin. | Carry **2 / 4 / 6** vagrants by seal; full rules in §4.1. **Seal 2+:** a Greed hit knocks off one rider *instead of* taking coins. Riders shield coins only: with an empty purse a hit still takes the crown. | V8 |
| 144 | poorhouse | **Poorhouse** | NEW | G / K | Camp | Wanderers waiting at the castle earn their keep. | Each dawn, for every 3 vagrants waiting at the castle (delivered or wandered in), 1 is promoted to a peasant for free, at most 2 a dawn. Offered only once a monarch holds Ragged Riders, or Camp is Raised (gate `camp>=3`). | V8, V9 |
| 36 | open_gates | Open Gates | KEEP | C / K, seals 2 | Camp | (as now) | `maxBeggars` +1 and `spawnInterval` ×0.75. Now the riders' supply line: a camp of 3-4 fills a wagon. | T |
| 67 | royal_muster | Royal Muster | KEEP | Cr / K | Camp | (as now) | Camp +2, `spawnInterval` ×0.6. With Ragged Riders, one ride through a camp fills the steed. | T |

### 3.4 Everything else (verdicts)

**Kept as is (61):**
- **Yew:** fletchers_due, tall_watch, steady_hand, red_sky_embers, stand_fast∞, light_quivers∞, oiled_ballistas∞ (bridge).
- **Sheaf:** deep_furrows, another_acre, keen_sickles∞, harvest_feast, blessed_furrow (drop the dangling `hearthkeepers_writ` exclusion).
- **Bastion:** mortared_stone, quick_mortar, muster_horn, hedge_of_pikes, hasty_hands∞, greased_winches∞, keen_blades (bridge), oath_of_spear_and_shield (still out until `deity` is wired), steady_toil∞. Steady Toil stays only because the crew Gem standing supply needs it (§5).
- **Saddle:** long_stride, open_hand∞, fresh_legs, short_rein, full_manger∞, quick_graze∞, hidden_reserve∞, long_charge∞, relic_keeper∞, light_burden, deep_reserve∞, proud_rearing∞, smooth_roads, deep_breath∞, swift_return∞, **fleet_hooves** (promoted from `later` to launch: speed is felt, and it is a plain field write).
- **Camp:** open_gates, royal_muster, coin_sharp_eyes∞, eager_wanderers∞, busy_hearths∞.
- **Bounty:** portal_breakers, gem_hound (the one gem generator kept), watchful_knights∞, rolling_charges∞, swift_steel∞.
- **Meta:** loaded_bones, wide_table, second_look.
- **Greedmarks:** cracked_seal, greeds_ledger, greeds_wager, grim_reaping, hold_the_gate, long_hunger, many_crowned_toll, two_dark_nights.
- **Later:** angry_carpenters, pitchfork_muster, forest_trail (kindly_crown is later too, as a retune).

**Retuned (9):**

| id | Change |
|---|---|
| bowyers_charter (Cr) | `perfectArrow` +0.25 (value cap 0.6) and `shootRange` ×1.15 as now, **plus arrow `hitDamage` +1** (post on `Arrow.OnEnable`, the Yew Full write). A Crown must show on the first wave it shoots. T |
| heralds_spurs (G) | see §3.1. T |
| rich_loam (G) | see §3.1. T |
| siegebreakers_charter (Cr) | see §3.2. V4 |
| kindly_crown (C, Camp, seals 2) | Was "50% chance the recruit coin comes back, at most 3 a day": the idea is good, the number was invisible. Now: **the first 3 vagrants you recruit each day cost nothing** (the coin you paid comes back to your purse with the pickup sound; seal 2: 5 a day). Pairs with Ragged Riders: ferry a wagon home and hire the first ones free. Stays `later` until V9 raises `beggar_recruited`. V9 |
| hand_me_downs (G) | absorbs levy_of_bows: 30% of recruits arrive holding a bow, hammer or scythe (random), cap 3 a day. V9 |
| gilded_bait (GM) | price as now (a Surge tonight). Reward: at dawn, every monarch's purse **top_up to 40** and `stash_fill amount = 20` (was "stash filled", up to 160 with the full ladder, C4). "Pay the bag, not a handful." V2, V4 |
| greeds_loan (GM) | reward 1 → **2 gems** each. T |
| deep_hunger (GM) | reward 2 gems → **3 gems each and a Gem screen** for the crew. T (`open_screen` when wired) |

**Rewritten (9):** tithe_barn, dawn_alms, winter_stores, landfall_purse, breakers_share, moonspoil, deep_pockets (all above), and these two:

| id | Change |
|---|---|
| ashen_vigil (Cr, Yew, Tithe +5) | Text: "When the moon bleeds, every archer draws faster and stands." Window `red_moon_start → red_moon_clear`: fire arrows (as Red Sky Embers), `Archer.fleeRange` set 0, **`Archer._cooldownReduction` +0.3** (outside the archer cooldown cap group, like a rank). Text and effect now match; it still excludes red_sky_embers. Needs a small `effects.rs` change: a per-effect `uncapped = true` flag (today only Banner ranks sit outside the caps). T + small engine change |
| hungry_dark (GM) | price ×1.1 threat for the island as now. Reward: now, every monarch's purse `top_up to 40` (50 overfills the bag, C5) and `stash_fill amount = 30` (C4). One big refill for a lasting curse. V2, V4 |

**Cut (21), with reasons:**

| id | Why |
|---|---|
| glancing_shafts | arrows already bounce: no-op |
| slow_mend | `rebuildDays` is 0 [live]: no-op or harmful |
| autumn_blessing | one field once a year; Harvest Feast and Blessed Furrow cover it |
| autumn_purse | 3 coins an island; replaced by the targeted top-ups |
| dusk_penny | Dawn Alms by another name |
| frost_gem, harvest_gem, bleeding_gem, lucky_dawn, shard_finder | five copies of "about half a gem an island". Gem Hound, Moonspoil seal 2, Golden Grove and Goldsmith's Press are the gem sources now, each tied to a decision |
| easy_rest, moonlit_pace, sunlit_road | stamina duplicates of Long Stride |
| morning_spurs, moon_mad_steed | cooldown duplicates of Swift Return |
| lantern_saddle | worse Light Burden |
| patient_purse | nobody picks "cancel a payment later" |
| patient_camps | invisible |
| stout_heart | copy of Fresh Legs (the personal Gem standing supply still holds 4, §5) |
| royal_stable | a Crown that Coppers already reach (Long Stride plus Swift Return); Strongbox replaces it as the personal Saddle Crown |
| levy_of_bows | merged into Hand-Me-Downs |

**How to cut.** Delete the TOML files. Then fix the tests that name cut cards: `effects.rs` (the `playable()` reasons for glancing_shafts and slow_mend, the kept-out list with levy_of_bows, the moonlit_pace/sunlit_road window test, the shard_finder payout test, the `91 - 12 - 5` pool count) and `lib.rs` (royal_stable, slow_mend and glancing_shafts in the weight asserts). Grep every cut id across `mods/` and `crates/` for exclusions and tests before deleting. `snapshot.rs` already parks writs a saved reign holds that the pack no longer has (`unknown_writs_are_parked`), so old sidecars load. Card numbers are never reused, and new cards start at 137.

---

## 4. The two headline mechanics in full

### 4.1 Ragged Riders (vagrant carry)

**BUILT 2026-12-15. This block wins over the older rules under it.**

**One seat (Stephen, 2026-12-15: "The ragged riders should take up the slot that picking up special characters does, like the farmer or baker").** A monarch carries one hermit or a load of riders, never both.
- *What the game does with a second passenger:* it swaps. `Player.PickUpPassenger` first puts the one aboard down (`DumpPassenger`), then seats the new one, and nothing about a hermit's price or lock looks at the seat. So a paid hermit always boards.
- *Riders aboard, a hermit is paid:* the riders step down on the spot as vagrants (inside the borders they wait at the castle, outside they go to a camp) and the hermit boards. Nobody pays for a ride they do not get.
- *Hermit aboard, or paid and climbing on:* a camp gives nobody. The same for a monarch in another shape (`ActionState.Transformed`), which the game lets carry nobody.
- The host decides for every monarch. Nothing is written to the Hermit-typed, saved `PlayerIslandData.passenger`, so a save stays valid without the mod.

**Who answers a hit, in this order** (`kmp_coinfall::ragged::hit`, run by the host before the game's handler):

| # | When | What happens | Riders |
|---|---|---|---|
| 1 | Kin Full's free hit is there, coins in the purse | nothing at all | stay |
| 2 | a hermit is in the seat | the game's own rule: the hermit gets off, no coins, no Strongbox coins spent | none aboard |
| 3 | riders, seal 2 and up, coins in the purse | Greed drags one rider off for good; the purse stays shut | one gone |
| 4 | empty purse, Strongbox has coins (own stash or the Common Purse's pool) | those coins are knocked out instead of the crown | one falls off |
| 5 | else | the game's hit: coins, or the crown on an empty purse | one falls off; all when the crown goes |

Riders never save the crown: with an empty purse the answer does not depend on them. The Grudge Ledger writes what left the purse, so 1-3 write nothing. A `Stealer` hit goes straight for the crown in the game and skips 2 and 3, and a petrified monarch loses no coins and no rider. A fallen rider flees to the nearest camp.

**Where people are.** A vagrant is in the world or in the host's book (aboard, kept for an absent player, or owed to the castle), never in both. The game writes an island's vagrants in `IslandSaveData.Save`; the book is copied at that moment and only that copy goes to the sidecar.

*The older design text follows. Not built that way: `RIDERS`/`RIDER_LOST` (one `RAGGED` message with whole counts instead), the owner's mirror of the count (the host runs the hit), `camp.RemoveBeggar` and `BeggarCamp.SpawnBeggar` (the pool's networked despawn and spawn do it), the walk-back tick (not needed).*

**Pickup.**
- The host sweeps every 0.25 s for each monarch who holds the writ.
- A vagrant is taken when the monarch rides at a **walk, not a gallop** (the same rule as a ruin chest), within 1.5 u of a vagrant that:
  - does not already wait at the castle (built: the game's `settler` flag; a `camp` is missing for up to a minute after a load);
  - is not player-controlled (`ShouldPlayerControl` is false);
  - is not scared;
  - is not walking to a baker (`hasFoundBaker` is false);

  and the monarch has fewer riders than the seal allows (2 / 4 / 6).
- No coin is paid; carrying is free.
- The host then:
  1. calls `camp.RemoveBeggar(b)`, so the camp counts the slot empty and its 120 s respawn [C#] runs;
  2. despawns the vagrant through the game's own networked despawn path (a live find; the camp's despawn RPC and `DespawnOnLoadRoutine` show the game has one);
  3. adds 1 to `riders[player]`;
  4. sends `RIDERS`.
- Every machine plays `Player.pickupPassengerSound` at the monarch.
- A vagrant standing next to a coin you dropped is still recruited the vanilla way. Carrying never blocks paying.

**Look.**
- New pixel-art sprites, 1-6 ragged figures piled on the steed's back behind the monarch, one frame per count, in the game's style (STYLE-BIBLE, SPRITE-STUDIO).
- The sprite is attached to the steed the way `PlayerCargoCarrier` follows `HandleSteedChange`, so it moves to a new steed when you change mounts.
- It is drawn on every machine from the host's counts, at the steed's own passenger seat. `PlayerIslandData.passenger` is **not** written: that slot is typed Hermit and saved.
- ~~A hermit passenger and riders can be carried together.~~ Overruled: one seat, see above.

**Delivery.**
- When the monarch is within 4 u of `castle_x` (already in `game.rs`), at a walk, all riders get off.
- `dumpPassengerSound` plays, and the host spawns that many vagrants at `castle_x ± 0.5 u` each.
- The spawn reuses the private `BeggarCamp.SpawnBeggar` on the nearest camp, then moves the new vagrant and removes it from that camp.
- Delivered vagrants **wait at the castle as vagrants**. Anyone hires one for 1 coin the vanilla way, and each then takes a tool from the shops as usual. That is Stephen's "get with coins later".
- **Live check:** what does a vagrant with no `camp` do?
  - Whether the game's save keeps a vagrant that has no camp. If not, the host sidecar keeps a kingdom `waiting` count and respawns that many at the castle on load [C16]; otherwise a save-and-quit deletes the town's bank of people.
  - If it wanders off, write that instance's `Beggar.timeToCamp` high (it is per instance; 50 [C#]).
  - Fallback: a host tick walks any delivered vagrant more than 6 u from the castle back toward it.
  - Delivered vagrants are kept in a host list so the tick touches only them.

**Night and hits.**
- Riders never hop off on their own, and Greed ignore vagrants.
- A Greed hit on the monarch:
  - **Seal 1:** the vanilla coin loss still happens, and the last rider also falls off. The host spawns a vagrant at the monarch, which flees to the nearest camp.
  - **Seal 2+:** the hit knocks off one rider **instead of** taking coins, and **the Greed drag that rider off** (despawned, gone) [C6]. It is a human shield, which is funny and tactically real at night; it takes as many hits as you have riders, and each one costs you a person. (If the knocked-off rider fled to a camp instead, a monarch fighting near a camp could re-pick it and shield forever.)
  - **Authority** [C14]: the hit lands on the owner (V7 is owner-side) but riders are host state. The owner keeps a mirror of its count from `RIDERS`; its pre-hook short-circuits the coin drop while the mirror is > 0, decrements the mirror and sends `RIDER_LOST {player}` to the host, which despawns or spawns and rebroadcasts `RIDERS`. Two hits inside one round trip can shield once more than the host count; accept that (it is one extra hit, never a crown).
  - **Riders never save the crown.** With an empty purse (bag plus stash, unless Strongbox applies) a hit takes the crown as in vanilla, and the riders spill. Otherwise a Copper would hold six crown saves and beat Strongbox, a Crown with Tithe +5.
  - Hook: the same post-hook as V7 on `Player.OnReceiveDamageHandler`. At seal 2+ a pre-hook short-circuits the coin drop while `riders > 0`. Vanilla itself calls `DumpPassenger` here, so "a hit spills your riders" is the game's own rule extended.

**Sailing.**
- Riders sail with their monarch.
- On `land` (V1) they are delivered at the new castle as if you rode in. That is up to 6 extra people on a new island, on top of the boat crew that lands with you.
- This is deliberate: landfall is the poorest moment of the run, and the card is a Copper only because the riders still cost 1 coin each to hire.

**Co-op.**
- Each monarch has their own riders and seals. The host owns all vagrant state, and clients only draw the sprite.
- Delivered vagrants belong to the kingdom, so any player may hire them.

**Saves.**
- `riders` per slot in the host sidecar, benched with the hand when a player leaves.
- On load the riders sit back on the steed.
- On crown loss the reign ends, as it does today.

**Why it is worth a card.**
- Vanilla camps hold 2 [C#] and stop spawning while full. Riders empty them for free, so camps keep producing while you are broke.
- The town holds as many as you bring, a bank of people you cash with coins when summer comes. "Ferry now while poor, hire later when rich" puts surplus coins into the scarce resource, which is population.
- Open Gates and Royal Muster make one ride through a camp fill the wagon.
- Price check against the bakery (15 to build, then 4 a treat [web]): riders are cheaper per person, but cost a ride out to every camp and back. The bakery pulls vagrants to you while you do something else. The two do not undercut each other.
- Not Loud: the riders are a standing sprite, not a trigger flash.

### 4.2 Deep Pockets (the bag ladder)

See V4 and §3.2. The rules that matter for play:
- **Only overflow goes in, and the purse is refilled at ≤30, by day only** (C2). At night the stash is sealed: what you carry out past the wall is what you have.
- The stash is never spent directly, and it is not armour (except under Strongbox). The night seal is what keeps that true.
- Purse checks in every writ (`when_purse_at_most`, `top_up`) count **bag plus stash**, so a stocked stash never triggers Pauper's Dawn.
- Gems never go into the stash; vanilla gem handling is unchanged.
- **The stash is lost only when the reign ends.** A disconnect benches it like the hand.
- **Live checks:**
  - that `Player.CoinFellFromBag` runs on the owner and fires once per falling coin;
  - that despawning the falling coin in the pre-hook leaves no orphan in the pool;
  - that coins PAY puts into the wallet appear as bag physics.

---

## 5. Pool shape after the pass

Drafted in game once wired: Greedmarks and `later` are excluded. The first Banner counts for bridges.

| Banner | Copper | Gem | Crown | Total |
|---|---|---|---|---|
| Yew | 6 | 2 | 2 | 10 |
| Sheaf | 8 | 4 | 2 | 14 |
| Bastion | 5 | 3 | 1 | 9 |
| Saddle | 13 | 7 | 1 | 21 |
| Camp | 4 | 3 | 1 | 8 (Kindly Crown makes 9 once V9 lands) |
| Bounty | 7 | 3 | 1 | 11 |
| Meta | 1 | 2 | – | 3 |
| **All** | 44 | 24 | 8 | **76** |

- **Pack totals:**
  - 92 cards in the pack: 76 drafted once wired, plus 12 Greedmarks and 4 later (angry_carpenters, pitchfork_muster, forest_trail, kindly_crown).
  - Bridges count under their first Banner; the builder's `summarize` output is the check.
- **Every Banner keeps ≥5 writs.** Saddle counts per player (13 personal Coppers).
- **Crowns (not Greedmarks): 8.**
  - Ashen Vigil, Bowyer's Charter, Tithe Barn, Golden Grove, Oath, Royal Muster, Siegebreaker's Charter, Strongbox.
  - 7 are kingdom or all scope, so crew Crown screens still fill with Crowns.
  - **Correction (C13):** Oath of Spear and Shield is a `deity` effect, and `playable()` refuses it ("blessings are not wired"); this pass does not wire it. So until blessings land the drafted pool is **75**, not 76, the live Crowns are **7 (6 kingdom or all scope)**, and **Bastion has no live Crown**. AUGMENTS §2 only needs a crew Crown screen to draw 3, which 6 still covers.
- **Standing supply** (`pack.rs`: 4 per personal tier, 3 per crew tier):
  - personal Copper 6: open_hand, full_manger, quick_graze, hidden_reserve, deep_reserve, proud_rearing;
  - personal Gem 4: long_charge, relic_keeper, deep_breath, swift_return. This is exactly the minimum, which is why stout_heart's cut is the last personal standing Gem cut allowed;
  - crew Copper 9;
  - crew Gem 4: oiled_ballistas, busy_hearths, swift_steel, steady_toil.
  - All pass.
- **Loud:** unchanged. angry_carpenters and pitchfork_muster are later. No new card is Loud.

---

## 6. Balance sheet

Yardsticks:
- **Sim income** [sim], per day: `6 + 0.5·min(day,16) + 3·island`, at 18 days an island:
  - island 1 ≈ 14/day ≈ 250/island;
  - island 3 ≈ 23/day ≈ 410/island;
  - island 5 ≈ 29/day ≈ 520/island.
- **The game's own sources:**
  - a farm harvest is 6 [live];
  - a full mill is about 36/day [web arithmetic];
  - the banker pays at most 8/day [C#];
  - an island-1 ruin chest is 12 [web];
  - the merchant pays +7/day, on islands 1-2 only [web];
  - the winter boar pays about 29 once [web].
- **The purse** is 40-50 [web].
- **The skip** pays 3.
- Values are **per player per island at the reference skill, for one seal**. A gem counts as 10 coins (`GreedGemTrader` 10 [C#]).

| Card | When it pays | Island 1 | Island 3 | Island 5 | vs vanilla | Basis |
|---|---|---|---|---|---|---|
| Twin Rings | each felled tree | +20-30 | +30-45 | +30-45 | 6-12% of income (C9), all of it "pop" moments | 15-30 trees an island [guess] × 1.5 [web] |
| Twin Rings seal 2 | each tree, at least 4 | +45-80 | +60-100 | +60-100 | 18-32% on island 1, 12-24% later (C9) | min 2 per burst [rule] |
| Golden Grove | each tree, ×3 + gems | +50-90 + 3-6 gems | same | same | 80-150 coin-equivalent: 30-60% on island 1, 15-29% on island 5 (C9) | gem 1 in 5 [rule], shared gem cap (C8) |
| Tithe Barn (Granary) | after blood moons, at landfall, in winter | 30 | 50 | 70 | per player, now that store and cap scale with players (C11); 12-13% of income, paid in scarce windows | store cap `(20 + 10·island) × players`, filled by 8+ harvests a day [guess] |
| Pauper's Dawn | only broke dawns | 20-40 | 0-30 | 0-30 | self-limiting; worth most early | 2-4 broke dawns early, 0-2 late [guess] |
| Winter Stores | first snow (**per winter**, about one every 3-4 islands) | 0-25 | 0-25 | 0-25 | one winter's start | top-up [rule] |
| Winter Larder | fish all year; bushes and boar **per winter** | +10-20 | +10-20 | +10-20 | about +40% of winter income | 5-8 bushes [web] |
| Landfall Purse | landing | – | 0-30 | 0-30 | half a purse at the poorest moment | top-up [rule] |
| Moneylender's Favour | daily, banked coins (the ×2 half **per winter**) | +20-60 | +50-140 | +50-140 | only if you bank; up to 16/day | interest [C#] |
| Breaker's Share | portal crumbles | 6-18 | 10-30 | 14-42 | was 3-6 | 1-3 crumbles [sim] |
| Moonspoil | the morning after a blood moon | 10 | 18 | 26 | was 3-6 | 2 blood moons [sim] |
| Grave Silver | ruin chests | +18 | +6-12 | +6-12 | front-loaded at the poorest time | 3 chests on island 1 [web], later unknown |
| Fat Game | deer kills | +20-30 | +20-30 | +15-25 | early-game income | 10-15 deer [guess] |
| Grudge Ledger | dawn after theft | 0-30 | 0-50 | 0-70 | only after hits | cap `6 + 2·island`/day |
| Deep Pockets (Coffer) | overflow and landfall | saves the 50% river loss; +12-60 carried | | | no new coins, coins moved in time | rungs [rule] |
| Plunder Sack | portal crumbles | +15 per portal, fills | | | the Eighties Bucket idea, bigger | [rule] |
| Goldsmith's Press | overflow | 2-3 gems (20-30) | 2-3 gems | 2-3 gems | turns surplus into the scarce currency, at Gem Hound's rate | cap 2/island, seal 2: 3 [rule] |
| Ragged Riders | each camp ride | +2-6 vagrants per ride, ~1.4 per camp per day | | | people, not coins; up to 6 carried to each new island | 120 s respawn [C#], 2:45 day [web] |

**What the sheet says:**
- **Most Copper coin cards pay 5-15% of income.** The exceptions are named: Twin Rings at seal 2 (up to about 32% on island 1 and 24% later, two picks spent), Golden Grove (30-60% on island 1, 15-29% by island 5, a Crown; corrected in C9) and Moneylender's Favour (up to about 34% on island 3, but only for a crew that banks 100+ coins, which already caps vanilla interest at 8 a day).
- **Season cards are per winter, not per island.** Winter is days 49-64 [web] and an island lasts about 18 days [sim], so island 1 never sees one and a winter comes about every 3-4 islands. That is why Tithe Barn also opens after blood moons and at landfall, and why Winter Stores and Winter Larder are Coppers.
- Most of what they pay lands at landfall, in winter, after raids, or when broke. That is where Stephen said coins matter.
- The old cards paid 3-12 an island, under 5%, at random times.
- The director bills these as normal Copper, Gem and Crown weights. That over-bills the top-ups, which is acceptable, as argued in principle 6.

---

## 7. Edits this pass makes to AUGMENTS.md (for the builder)

- **§3.11 Bounty Raised:** "3 coins per player at the castle" becomes `2 + island` per player, matching the new Breaker's Share scale.
- **§3.11 Sheaf ranks:** "the 1000-coin purse" as the real cap is wrong.
  - The cap is the bag, about 40-50 [web].
  - Rewrite it as: "a purse at ≥ 45 coins, bag plus stash room, sends that day's share to the Edge, or into the stash when the monarch has one."
- **§3.12 seals list:**
  - remove the cut cards;
  - add Deep Pockets 4, Twin Rings 2, Pauper's Dawn 2, Winter Stores 2, Winter Larder 2, Landfall Purse 2, Grave Silver 2, Fat Game 2, Goldsmith's Press 2, Ragged Riders 3, Breaker's Share 2, Moonspoil 2, Kindly Crown 2.
- **§3.10 / §3 tables:** point to this doc for the cut, retune and rewrite list.
- **§5.4:** new messages `TOPUP` (host→owner), `STASH` (owner→host), `RIDERS` (host→all), `RIDER_LOST` (owner→host, C14).
- **New GateCond** `season:<autumn|winter>` (Winter Stores, Winter Larder, C12) and a per-player-per-island **writ gem cap** of 4 (C8).
- **§5.5 sidecar** also: kingdom `waiting` (delivered vagrants, C16) and per-slot `gems_minted` (C8).
- **§5.5 sidecar:** add per slot `stash`, `stash_cap`, `riders`, `ledger`; add kingdom `granary`.
- **§2.5:** the bag is the real purse limit, so cut "Wallet.TotalCapacity" from the text wherever it is treated as the cap.
- **New GateCond** `banker_used` (Moneylender's Favour), optional; `sheaf>=3` until it exists.

---

## 8. Live reads before or while building

Use `kmp-rig` field and state commands with the game running on the PC.

1. `WorkableTree.coinYield` for regular, thick and bamboo trees, and which tree callback gives position plus the rolled yield (V5).
2. `Player.CoinFellFromBag`: owner-side, once per coin, and whether it is safe to despawn the coin there (V4).
3. Whether coins PAY puts into the wallet show as bag physics and can overflow (V2, V4).
4. What a vagrant with no `camp` does, and which path despawns a vagrant on every machine (V8).
5. `Chest.currencyAmount` at open time versus `Fill` on load (V3).
6. `Deer.numCoinsDropped`, `Boar.killReward`, `PayableFishingRod._coinYield`, `Banker.dailyInterest/maxInterest` live values (V3).
7. Coins lost per Greed hit (Grudge Ledger caps, Ragged Riders shield).
8. Optional: whether the `CurrencyBagType.Hermes` bag array exists without the DLC, how much it holds, and whether `ChangeCurrencyBag` writes the save field (the bag-swap visual).
9. Whether felled trees regrow (Twin Rings seal-2 cap, C10), and how often a vanilla tree rolls 0 coins.
10. Whether the save keeps a camp-less vagrant (C16).
11. Whether Greed can hit a monarch by day on later islands (the stash's night seal, C2, assumes hits are mostly at night).

---

## 9. Build waves

Ordered by value against the work each needs (no calendar). ★ marks the asks named by Stephen. They can run alongside wave 1, because they touch different files.

1. **Wave 1: V1 + V2 + V3.**
   - Events, `per island`, top-up and the fields.txt lines. Then rewrite the TOML for Pauper's Dawn, Winter Stores, Landfall Purse, Breaker's Share and Moonspoil, and add Winter Larder, Fat Game, Grave Silver and Moneylender's Favour.
   - Do the retunes (Rich Loam, Herald's Spurs, Bowyer's Charter, Ashen Vigil, Greeds Loan, Deep Hunger) and the cuts.
   - Pack checks: `summarize` and standing supply.
2. **★ Wave 2: V4 stash.** Deep Pockets, Plunder Sack, Strongbox, Common Purse, Goldsmith's Press, Siegebreaker's Charter, and the HUD sack sprite.
3. **Wave 3: V5 tree_felled.** Twin Rings, Golden Grove. Small; can ride with wave 1 once live read 1 is done.
4. **★ Wave 4: V8 carry.** Ragged Riders: sweep, messages, rider sprites, hit rule, landfall delivery.
5. **Wave 5: V6 harvest store** (Tithe Barn), **V7 purse_robbed** (Grudge Ledger), **V9 promote** (Poorhouse, Hand-Me-Downs, Camp Full).

---

## 10. Parked ideas

- **Coin Comet (#33):** throw a coin far ahead to recruit at range. Keep it on the later list; it pairs with Ragged Riders.
- **Golden Stag (#58):** a gold deer worth 8 coins and a gem. It could become Fat Game's Crown once the recolour exists.
- **Stowaway Hen (#60):** a coin a dawn at the dock. Overlaps Landfall Purse; leave it later.
- **Pass the Hat (co-op):** coins tossed to a crewmate arrive with interest. It needs to know who dropped a coin, which no hook gives yet.
- **Bribe Ledger:** coins Greed carry off at night come back as plunder when their portal falls. It needs tracking from loot to portal.
- **Evergreen Fields:** farms that work in winter. `World.IsWinter` is global, so this is infeasible without per-caller hooks in Farmland.
- **Merchant follows you:** the spawner is level data, so it is not feasible as a writ.

---

## 11. Critique changes (adversarial review, 2026-12-13)

An adversarial pass over this draft, against the current cards, AUGMENTS.md, `effects.rs` and how Two Crowns plays. Every card the draft keeps stays kept; nothing new is cut. The edits above are tagged with the change ids below.

| Id | Change | Why |
|---|---|---|
| C1 | Pauper's Dawn: the purse check also counts **the banker's balance ÷ players**, and the card pays at most **3 times an island (seal 2: 4)**. | The banker holds any amount, so a player who banks everything at dusk wakes broke every day and draws 10-18 free coins daily, solo. In co-op, crewmates can hand their coins to one player at dusk for the same effect; the island cap bounds that to 3-4 payouts. |
| C2 | Stash refill (V4, §4.2): **no refill from dusk to dawn, and none within 5 s of a hit.** | Refilling 1 coin every 0.3 s whenever the purse is ≤30 means the purse is never empty under attack, so every Deep Pockets holder would have stash-many coins of crown armour. That makes Strongbox, a Crown with Tithe +5, redundant and breaks "the stash is not armour". The night seal also gives the card a decision: how much do you carry out past the wall? |
| C3 | Siegebreaker's Charter: `stash_fill amount = 20 + 5·island` per monarch, not "fill to full". | Coffer 60 + Strongbox 40 + Plunder Sack 60 = 160 coins per monarch per crumble, ×4 in co-op. |
| C4 | Gilded Bait and Hungry Dark: stash fill becomes a fixed 20 or 30, not "filled". | Same 160-coin blow-up as C3. |
| C5 | No top-up target above 40: Landfall Purse seal 2 45 → 40, Hungry Dark 50 → 40. | Principle 2 says the comfortable bag is about 40. A top-up to 45-50 can itself overflow, and live read 3 is not done yet. |
| C6 | Ragged Riders seal 2+: a rider knocked off by a hit is **dragged off by the Greed** (gone), not sent fleeing to a camp. | A fleeing rider gets a camp and can be picked up again, so a monarch fighting near a camp had an endless shield. Now each shielded hit costs a person, which is a fair trade for the coins it saves. |
| C7 | Strongbox: the armour spends only the holder's **own** stash coins and saves at most **8 hits a night**. | With Common Purse the whole crew's pool would be one player's crown armour. |
| C8 | New rule: **writ-made gems share one cap of 4 per player per island** (Gem Hound, Golden Grove, Goldsmith's Press, Moonspoil seal 2, Siegebreaker's gem, Greedmark rewards excluded). Sidecar `gems_minted` per slot. | Coinfall's own gem gamble costs **1 gem** to roll a whole screen a tier up (AUGMENTS §2). Together the new sources could mint 10+ gems an island, enough to gamble almost every screen. That feeds more Crown screens, which offer Golden Grove, which mints more gems. The cap keeps each card's own cap meaningful and stops the loop. |
| C9 | Balance sheet: Twin Rings seal 1 is 6-12% (was "about 8%"); seal 2 is 18-32% on island 1 (the summary said "up to 24%"); Golden Grove is 30-60% on island 1 and 15-29% on island 5 (the summary said "about 25%"). | The sheet's own numbers: +45-80 over 250, and 80-150 coin-equivalent over 250-520. Golden Grove is still fine as a Crown, but the doc should not understate it. |
| C10 | Twin Rings: text "rolls its coins twice" instead of "drops its coins twice"; the seal-2 padding is capped at 30 trees an island **if trees regrow** (live read 9). | Vanilla trees only *sometimes* drop coins, so a second roll of a zero tree is often zero and the old text over-promises. If trees regrow, the "at least 4 a tree" floor for a 1-coin mark becomes a loop with no end. |
| C11 | Tithe Barn: store per harvest and capacity are ×players. | It is a kingdom card, but the store was sized for one player. A 4-player crew got a quarter of the per-player value the sheet lists, for a Crown with Tithe 15. |
| C12 | Winter Stores and Winter Larder are **offered only in autumn and winter** (new GateCond `season:autumn,winter`). Winter Stores is capped **once per winter** and, if drafted mid-winter, pays at the next dawn. | The doc's own figure is about one winter every 3-4 islands. A Copper drafted on island 1 would show nothing for about 49 days, which breaks principle 4 ("noticeable within a day or two"). |
| C13 | §5: Oath of Spear and Shield is not playable (a deity effect; `playable()` refuses blessings). The drafted pool is **75**, the live Crowns are **7 (6 kingdom or all scope)**, and Bastion has no live Crown. | The draft counted Oath in the 76 and in the "≥7 kingdom Crowns" claim. |
| C14 | Ragged Riders hit authority: the owner keeps a mirror of its riders count, short-circuits the coin drop on it and sends a new `RIDER_LOST` to the host. | V7's damage hook is owner-side, but riders are host state; the draft did not say who decides. |
| C15 | Common Purse: the pool lives on the host; owners send overflow up and get refills by PAY. | Two owners writing one pool race. |
| C16 | Delivered vagrants: live check whether the save keeps a camp-less vagrant, with a sidecar `waiting` count to respawn them on load as the fallback. | Otherwise a save-and-quit could delete the town's bank of people, which is the whole point of Ragged Riders. |

### Left for the builder (or Stephen) to decide

1. **Bastion got nothing from this pass** and has no live Crown (C13). A coin hook that fits it: *Mason's Salvage*, where a wall the Greed break drops part of its build cost at the rubble at dawn. It pays after raids, in a scarce window. It needs a wall-destroyed hook, which is not in V1-V9.
2. **Kindly Crown (3 free recruits a day)** is still a flat few coins a day, the kind of reward principle 1 rules out when coins are plentiful. Options: free recruits only while the purse is ≤10, or only for vagrants waiting at the castle (it would pair with Ragged Riders). It is `later`, so this does not block anything.
3. **Breaker's Share timing.** Portals usually fall when an island is nearly won, which is not a scarce window; the card qualifies through island scaling alone. Consider paying half at the next landfall.
4. **Grudge Ledger co-op catch.** Coins knocked out of one monarch and caught by a crewmate are still recorded as stolen. The daily cap bounds it; counting only coins that reach the Greed or the water needs pickup tracking.
5. **Island length.** Every "per winter" and per-island figure rests on DIFFICULTY-SIM's 18 days an island. Players who build up on island 1 for 50+ days do see winter there, and the season cards get stronger for them. Recheck the sheet after the first real runs.
6. **Pauper's Dawn hand-off in co-op** is bounded (C1) but not closed. If it shows up in play, read the purse as the crew's average.
7. **Day hits.** The stash's night seal (C2) assumes Greed hit monarchs mostly at night. If later islands bring day attacks, also seal the stash while any Greed is within about 15 u (live read 11).
8. **Exact value of the writ gem cap (C8).** 4 per player per island is a starting number. Tune it against how often crews actually gamble.

---

## 12. Build record (2026-12-13)

Pool after the pass: 89 writs (85 launch, 4 later); 71 of them can be drafted in game (`LIVE_POOL`). Crowns 8, personal writs 27. Banner counts: Yew 10, Sheaf 14, Bastion 9, Saddle 20, Camp 6, Bounty 11.

### Built

| Verb | Engine (`kmp-coinfall`) | Loader (`coinfall/`) | Cards |
|---|---|---|---|
| V1 events and island scaling | `season_spring`, `land`, `red_moon_clear`, `tree_felled`, `harvest` events; `BySeal` values (`[a, b]` per seal); `amount_per_island`, `per = "players"`, `at = "castle"`, `cap_events`; the `winter` condition and the `season:` gate (any tier may carry a gate now) | `mod.rs` poll: Land and RedMoonClear paid at dawn before DayStart, SeasonSpring, `World.season`; castle drops queued 12 a burst (`economy.rs`) | Breaker's Share, Moonspoil (gem at seal 2) |
| V2 top_up | `Action::TopUp` (`to`, `to_per_island`, `when_purse_at_most`, cap; `TOP_UP_MAX` 40 at island 5) | host reads the synced wallet and pays the gap through PAY (no `TOPUP` message); broke = the larger of now and dusk, plus the bank shared per player | Pauper's Dawn, Winter Stores, Landfall Purse |
| V3 fields | `intrange` field type, `uncapped` writes (to the Edge), cap groups `bush_yield`, `rod_yield`, `boar_reward`, `deer_coins`, `chest_coins` | `fields.rs` IntRange | Winter Larder, Fat Game, Grave Silver, Moneylender's Favour, Rich Loam, Ashen Vigil |
| V4 stash | `Effect::Stash` (capacity by seal up to 60 a writ, armour, press), `Action::StashFill`, `CapPer::Reign`, `stash_plan()` | `stash.rs`: pre-hook on `Player.CoinFellFromBag` (local monarch, gold only, never while a hit runs) catches the coin with `Wallet.RemoveCurrency`; Goldsmith's Press past the stash; refill by day at 30 or less up to 35, one coin every 0.3 s, not within 5 s of a hit; Strongbox armour in a hook on `Player.OnReceiveDamageHandler` | Deep Pockets (12/25/40/60), Strongbox, Plunder Sack, Goldsmith's Press, Siegebreaker's Charter |
| V5 tree_felled | `Action::TreeBursts` (kingdom scope) | `economy.rs` hook on `WorkableTree.OnJobFinish`: raises `coinYield` to the floor around the game's own roll, then queues the extra bursts 0.4 s apart at the tree; gems booked only when one falls | Twin Rings, Golden Grove |
| V6 harvest store | `Action::Store`, `Action::Release`; the granary is the kingdom's, paid once and sized per player | post-hook on `Farmland.DropCoins` (host) counts harvests, blessed apart; `granary` in the caps | Tithe Barn (the Granary) |
| V7 ledger | `Action::Repay` (day_start only) | the same damage hook reads the purse around the game's hit handler (host) and writes the loss by seat | Grudge Ledger |

Live checks (solo rig, 2026-12-13): a felled tree gave 3 extra bursts (6 coins); 40 spilled coins went into a 40-coin stash, the next 24 became 2 gems (cap 2), and the refill paid 30 coins back by day; one Greed Knight hit took 3 coins, the ledger wrote 3 and dawn paid 1 back; harvests filled the granary 0 to 11. A pre-fix run showed that coins can fall through `CoinFellFromBag` while trolls rob the monarch at night, so the hook now skips catching while the hit handler runs.

### How the build differs from the design

- **No new messages.** Top-ups use PAY. The stash lives on the owner's machine, so in co-op a client's stash works on its own game. Stash fills for a crewmate (Plunder Sack, Siegebreaker's) fall back to coins at the castle until a `STASH` message exists.
- **Winter Stores** pays on a winter dawn (`day_start` with the `winter` condition), capped 1 an island, not on `season_winter`. That covers a writ drafted in mid-winter. A winter that spans a crossing can pay twice.
- **Landfall Purse** does not pay on the first island (`land` fires only after a crossing).
- **Boar and Chest multipliers** are ×1.4 and ×1.41 instead of ×1.5, so that seal 2 stays inside the ×2 cap groups.
- **Deep Hunger** pays 3 gems but opens no Gem screen, because the validator allows bonus screens on Crown writs only.
- **Moneylender's Favour** is gated on `sheaf>=3`; no `banker_used` gate exists.
- **Twin Rings** has no cap of 30 trees for regrowing trees (live read 9 not done).
- **Strongbox armour** pays 5 stash coins into an empty purse just before the game's hit handler runs, so the game knocks those out instead of the crown. It does this for the local monarch only, at most 8 times a night.
- **Grudge Ledger** counts the purse's own loss on the host. Coins a crewmate catches still count (§11 item 4).
- **Granary size** is `(20 + 10 × island) × players`, where island means Coinfall's reign islands (it counts from 1 when the mode starts).

### Parked

| Card | Missing piece |
|---|---|
| Common Purse #142 | a pooled stash across machines: an owner→host `STASH` message, and a host-side pool that pays into each owner's purse |
| Kindly Crown retune | a refund on `beggar_recruited` (it stays in the later set as it was) |
| Gilded Bait / Hungry Dark rewards | Greedmarks are not playable yet. Their `top_up 40` + `stash_fill` rewards wait for the Greedmark verbs; the TOMLs are unchanged |
| HUD sack sprite | `coinfall/ui.rs` belonged to another agent this pass. `coinfall` state `stash` shows the numbers |
| Stash routing of the Sheaf rank share (§7) | the ranks themselves are not built |

### Vagrant cards (V8 and the host half of V9, 2026-12-15)

Built: **Ragged Riders #143**, **Poorhouse #144** and **Hand-Me-Downs**. `LIVE_POOL` is 81.

| Part | Where |
|---|---|
| Rules, the book of people, seat rule, hit order, Poorhouse count | `kmp-coinfall/src/ragged.rs` (pure, named tests) |
| Gate "a monarch holds X" (`GateCond::Holds`), recruit tools | `card.rs`, `engine.rs`, `effects.rs` |
| Vagrants in the game: find, take, put | loader `coinfall/vagrants.rs` |
| Sweep, hooks, message, sprites, sounds | loader `coinfall/ragged.rs`; `RAGGED` is message 15 |
| Sprites, 1-6 figures | `tools/art/ragged_riders.py` -> `crates/kmp-loader/data/ragged_riders.txt` |

What the game does (read and seen live before building):
- `Pool.Despawn(object, synced)` and `Pool.SpawnGO` on the host remove and add a vagrant on every machine.
- A camp-less vagrant with `settler` set walks to the castle and stays there. One without it adopts the nearest camp after about 50 s.
- The save keeps a camp-less settler, so there is no sidecar waiting count.
- A Greed Knight's hit takes 3 coins.
- A pooled vagrant keeps its old `camp` and `settler`: `put` sets both, and `Beggar.OnDisable` clears `settler`. Without that, delivered people walked back to their old camp.

Differences from the design:
- **Poorhouse** counts settlers and any free vagrant within 8 u of the castle. Its peasants count as recruits for Hand-Me-Downs.
- **Hand-Me-Downs** gives the tool by a second `Character.Promote` one tick after the hire. A unit a player steers is left alone.
- **Crown:** a monarch without a crown picks nobody up.
- **Mode switched off while people are aboard:** they are all set down at the castle.
- **Sounds** are the game's own passenger sounds; none were made.

Still out: Kindly Crown, Camp Full, Wagon Train.
