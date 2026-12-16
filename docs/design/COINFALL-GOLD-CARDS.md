# Coinfall gold cards: fishing, and other ways to make a coin

Status: designed, critiqued and reworked on 2026-12-15 (§8). Stephen said go to §7 as recommended the same day. **All four cards are built: Royal Angler #171 (§9, with the answers to the live reads), then the world marker with Torn Map #176, Penny Sapling #172 and Beaters #177 (§10).** Not released. The numbers are as written here and wait for real play.

Stephen: "We should make some clever gold generating cards too. It can't be overpowered, but I imagine one where you can fish. And it's random but when you pull the rod out of the water a coin comes out. And the number of coins can vary based on how many times you've fished already consecutively (like within 5 seconds of eachother). etc etc. No mini game, and the fishing can restarrt automatically so if a player actually wants to wait for a bit they don't have to manually press it. moving cancels it etc etc"

Stephen, binding: "OH and "vary based on how many times you've fished" doesn't mean increase coin count as time goes on, it just means allow for rarer catches to come into play, where you could pull out a bag of 20 coins or something. but no linear increase, just more chances at it)"

Inputs: [COINFALL-PASS-2.md](COINFALL-PASS-2.md) (principles §1, balance sheet §6, as built §12), [COINFALL-COOP-CARDS.md](COINFALL-COOP-CARDS.md) (principles §2, as built §11), [DIFFICULTY-SIM.md](DIFFICULTY-SIM.md) (income model), the TOMLs in `mods/coinfall/cards`, the loader code, the dump (names and facts only) and the Kingdom wiki.

Labels: **[dump]** seen in the static dump. **[C#]** a code initializer that a prefab may override. **[built]** in our code today. **[web]** community source, unverified. **[inferred]** likely, needs a live read. **[guess]** an estimate. Other numbers are arithmetic on the numbers printed here.

---

## 1. Rules for a gold card

1. **You do it or you see it.** No card here pays because a clock ticked.
2. **Pass 2 still holds.** Never pour coins into a full bag; pay when coins matter, scale with the island, or make the moment the point.
3. **The world is the limit.** Fish go quiet, a map fades at dusk. Where a number is needed, the world shows it running out.
4. **The host decides every coin.** A client says what its monarch does, never what it earned.
5. **A gold card never multiplies another one.** Its coins are its own number, not a game field another writ raises.

**Yardsticks.** The balance sheet uses **250 / 410 / 520 coins an island** (islands 1 / 3 / 5, 18 days each: 13.9 / 22.8 / 28.9 a day) and calls them "per player". The formula behind them (DIFFICULTY-SIM, "Income") is the income of a **whole crew of two**, times `√(N/2)` for other sizes. So the sheet understates every coin card for a crew. This doc prints:
- **Sheet %**: against 250 / 410 / 520, to compare with pass 2's table.
- **Crew %**: all monarchs' coins against that model's income for a crew of that size.

The model itself is invented, not measured. Real runs decide.

---

## 2. Fishing: **Royal Angler** (#171)

| | |
|---|---|
| id | `royal_angler` |
| Tier / scope / Banner | Gem, personal, Sheaf |
| Seals | 2 |
| Tithe | 6 (Gem default) |
| Card text | "Cast a line wherever you stand. The longer you sit, the stranger the catch." |

### 2.1 How it plays
1. Stand still and press the **signal** (Q / L3) once. The monarch casts.
2. The bobber sits, dips, and **a coin comes out of the water**. It lands at your feet.
3. The line goes out again by itself. No timing, no second press, no minigame.
4. **Moving puts the rod away.** So does pressing the signal again.
5. Keep at it and a shadow starts to circle the bobber. Now something rarer may bite, up to a sunken purse of 20.
6. When the ripples are gone, so are the fish. The rod goes away and the water needs a few days to fill again.

### 2.2 Start and stop

**Why a press, not just standing still.** The water runs past everything you do, so a stand-still trigger would cast while you pay for a wall or wait for a builder.

| What happens | The line | The row (pulls in a row) |
|---|---|---|
| Own direction held 0.15 s, or a gallop | away at once, nothing caught | kept if you cast again within 5 s |
| Signal again | away | same |
| You pay, drop a coin, or open a menu in co-op | stays out | unchanged |
| A draft opens | **stays out**: the draft holds the monarch still and needs no hand on the rod | unchanged |
| Greed hits you | away; the hit is the game's own | lost |
| Rein, rook, swap of steed, boat, cave, crossing, crown lost | away | lost |
| The clock is paused (solo menu) | waits | unchanged |

- **The 5 seconds** run from the moment a line leaves the water to the next cast. The pause between casts is 1 s, so a line left alone never breaks its own row.
- **A cancelled cast costs no fish, pays nothing and adds nothing to the row.**
- You fish from the saddle.

### 2.3 Where
- **Anywhere on land, either side of the walls, day or night, all year.** The game treats the water as running past every spot: `Player.CoinFellFromBag` checks `CanDropInWater(type)` and `overflowCoinsWaterProbability` (0.5 [C#]), never a place. The coin then moves to z -2 and splashes at a random height between -0.8 and -0.2 [dump].
- **No:** in a cave or portal, on the boat, during a crossing.
- **Winter stays open.** Coins are short then, and pikemen fish through it [web]. The scenery stream freezes (`River` reads `World.IsWinter` [dump]); the front `Water` class has no such check. If it looks frozen, we draw an ice hole under the bobber.
- **Night inside the walls is nearly free time**, so a monarch waiting for dawn will fish then. That is a good use of a dull wait, and it is why the fish are limited, not the daylight.

### 2.4 The catch

One pull takes **10 s** on average: cast 1 s, wait 5-9 s (random), pull 1 s, pause 1 s.

**Ordinary catch: one coin. Always one, on the first pull and on the ninth.** It comes up with a small fish, a tangle of weed or an old glove, which is only a drawing.

**Rare catches.** Each pull first rolls the rare catches that are open. If none comes, it is the ordinary coin. "In a row" counts pulls already landed.

| Rare catch | Look | Coins | Chance a pull | Opens, seal 1 | Opens, seal 2 |
|---|---|---|---|---|---|
| **Drowned Boot** | pours out coins | 3 | 8% | 2 in a row (3rd pull) | at once |
| **Coin-Fat Pike** | long, spits coins, flops back in | 7 | 4% | 3 in a row (4th pull) | 1 in a row (2nd pull) |
| **Sunken Purse** | a dripping, bulging bag | **20** | 5% | 4 in a row (5th pull) | 2 in a row (3rd pull) |

**The row never changes what a catch is worth, and never raises a chance that is already open.** It only opens a rarer thing. From the fifth pull on the odds stand still:

| In a row (seal 1) | 1 coin | Boot 3 | Pike 7 | Purse 20 | Average |
|---|---|---|---|---|---|
| 0-1 | 100% | – | – | – | 1.00 |
| 2 | 92% | 8% | – | – | 1.16 |
| 3 | 88% | 8% | 4% | – | 1.40 |
| 4 and up | 83% | 8% | 4% | 5% | 2.35 |

The average rises to 2.35 and stops there, all of it from rare catches. The ordinary catch is 1.00 in every row.

**Seal 2: rarer things bite two pulls sooner.** Even a three-pull stop can land the bag.

**Company (co-op).** With a crewmate within 4 u, everything opens **one pull sooner**; the purse always needs at least one pull landed first. The crewmate needs no card and no rod. It adds chances, never coins per catch or fish. At most one step, however many sit there.

### 2.5 The fish: what stops a farmer
- The water holds **9 fish** for each angler. Each pull takes one.
- **3 come back each dawn**, up to 9. With two or more monarchs in the game holding this writ, **2 each** (a writ on the bench does not count). A friend who drafts it costs you a fish a day and brings their own water and, sitting beside you, better odds.
- A fresh writ starts with 9.
- The rod never starts again by itself after the fish are gone.

You see it: three ripple rings at 7-9 fish, two at 4-6, one at 1-3, flat water at 0. A cast on flat water sits 4 s and comes in. No text.

**The choice it makes:** take 3 coins a day, or let the water rest and sit down for a real session with a chance at the bag.

### 2.6 Expected coins
Exact sums from the tables, checked with 300,000 simulated sessions (16.32 against 16.31 and 18.98 against 19.01).

| One sitting | Coins | Time | Low tenth / middle / high tenth | 95% / 99% | A bag |
|---|---|---|---|---|---|
| Seal 1, 3 pulls | 3.2 | 30 s | 3 / 3 / 3 | 5 / 5 | never |
| Seal 1, 6 pulls | 9.3 | 60 s | 6 / 6 / 18 | 25 / 31 | 9.8% |
| **Seal 1, all 9** | **16.3** | **90 s** | **9 / 11 / 30** | **34 / 49** | **22.6%, 1 in 4.4** |
| Seal 1, all 9, company | 17.7 | 90 s | 9 / 13 / 32 | 36 / 51 | 26.5% |
| Seal 2, 3 pulls | 4.9 | 30 s | 3 / 3 / 9 | 17 / 22 | 5.0% |
| **Seal 2, all 9** | **19.0** | **90 s** | **9 / 15 / 34** | **40 / 53** | **30.2%, 1 in 3.3** |
| Seal 2, all 9, company | 20.2 | 90 s | 9 / 15 / 36 | 47 / 55 | 33.7% |
| Seal 1, all 9, and a dawn brings 3 more in mid-row | 23.4 | 120 s | 12 / 18 / 39 | 50 / 58 | 33.7% |

**The bag.** 5% a pull once open; over a full seal 1 sitting 2.8% a cast. As a rate, with a full sitting every third day: one day in 13. A patient angler (six full sittings on an 18-day island) sees at least one on 79% of islands at seal 1 and 88% at seal 2. Two in one sitting: 2.3%. Often enough to hope for, rare enough to shout about.

**Coins a day, one angler:**

| | Coins a day | Sheet %, islands 1 / 3 / 5 |
|---|---|---|
| A full sitting every third day, seal 1 | 5.4 | 39 / 24 / 19 |
| **Ceiling, seal 1:** 9 fish before a dawn and its 3 after, every fourth day | **5.8** | **42 / 26 / 20** |
| Ceiling, seal 2 | 6.5 | 47 / 29 / 23 |
| Ceiling, seal 2 with company | 6.8 | 49 / 30 / 24 |
| Typical, seal 1: two sittings in three [guess] | 3.6 | 26 / 16 / 13 |
| 3 pulls every day, seal 1 | 3.2 | 23 / 14 / 11 |

Fish that arrive at dawn join a row already running, so sitting through a dawn is the best plan by a little. Let the water rest longer and fish are wasted (9 fish every fourth day: 4.1 a day).

**A player who casts once and never moves:** 9 pulls, 16.3 coins on average in 90 s, then nothing until they press again. Standing there all day earns no more.

**A crew, every monarch holding this card and taking every fish, seal 1, crew %, islands 1 / 3 / 5:**

| Crew | One angler | Everyone angles | Everyone, sitting together (company) | The first draft, everyone |
|---|---|---|---|---|
| 1 | 59 / 36 / 29 | 59 / 36 / 29 | – | 73 / 44 / 35 |
| 2 | 42 / 26 / 20 | 54 / 33 / 26 | 58 / 35 / 28 | 103 / 63 / 49 |
| 4 | 30 / 18 / 14 | 76 / 46 / 37 | 82 / 50 / 39 | 145 / 88 / 70 |
| 8 | 21 / 13 / 10 | 107 / 66 / 52 | 115 / 70 / 55 | 205 / 125 / 99 |

Highest seals, four anglers: 87 / 53 / 42, with company 92 / 56 / 44. Four anglers each taking one full sitting on the same day land 65 coins between them (seal 2: 76); 95% of such days stay at or under 101 and 99% at or under 120 (seal 2: 117 and 139); someone lands a bag on 64% of them (seal 2: 76%). It takes a Gem pick from each of the four.

**Is it ever the best way to earn?** While the fish last, yes: about 11 coins a minute, against 3-4 for the model's whole island 1 economy (a day is about 4 minutes [web]). But it lasts 90 s every third day, and that other income keeps arriving meanwhile. A harvest, the merchant or a chest beats a pull on the spot. It matters most when you are broke and fades as the realm grows, because it does not scale with the island.

**Tier.** The ceiling is above a Copper's 5-15% and near Moneylender's Favour (up to 34%), so Gem. **If it is too rich, lower the fish a dawn (3 to 2), never the bag.** At 2 a dawn the ceiling is 27 / 16 / 13.

### 2.7 A full purse
- Catches go through `economy::queue` [built]: at most 12 coins at once, so a bag falls as 12 and then 8, half a second later.
- **The line recasts by itself only while the purse holds fewer than 30**, or while the stash or the Common Purse has 20 free. Then even a bag fits under the comfortable 50 [web]. Above that you can still cast, one press a pull.
- Coins on the ground are anyone's, as always. The client picks up host-spawned coins at its feet: seen live for the camp pile and for coins the host dropped (STATUS), [inferred] for this call.

### 2.8 With the other writs

| Writ | What happens |
|---|---|
| Common Purse | a full purse spills into the pool. A catch from a sitting (99%: 49) raises what the angler may draw back by the same amount, on top of `15 + 5·island`. No coin is made twice |
| Deep Pockets, Strongbox | overflow goes to the stash, and stash coins are armour as always; the fish bound it |
| Pauper's Dawn | the purse is read at dusk and at dawn. Giving the catch to a crewmate before dusk, or leaving it on the ground, can fake "broke": already bounded to 3 an island (seal 2: 4). Fishing adds at most one sitting to it |
| Even Keel, Lead Rein | move coins, make none. The rein reads losses, so a catch is never billed |
| Goldsmith's Press | overflow can become gems, inside its cap an island |
| Granary, Twin Rings, Fat Game | none: a fish is no harvest, tree or deer |
| Winter Larder | none. Its "nets" are the game's own spot (`PayableFishingRod._coinYield`) |

### 2.9 Input

| Input | Already means | While fishing |
|---|---|---|
| Pay (down / A) | pay, or drop a coin | unchanged; the line stays out |
| Signal (Q / L3) | crew writs, else a rear | casts, or puts the rod away |
| E / R3, Tab / View | reopen a draft, villager counter | unchanged |
| Ability (up / X, Y, LB, RB), gallop (Shift / LT, RT) | the steed's own | gallop puts the rod away; an ability does not |

**The order in `crew::resolve`** [built, one table]. New rows in bold:
1. **A line of yours is out: put it away.** Always first, so the second press never opens a rook or a roof.
2. Shake off followers. 3. Raise the Roof. 4. Rook Post. 5. Hitch.
6. **Holding Royal Angler and standing still: cast.**
7. Walk home (riding, outside, alone). 8. Nothing.

- **A swallowed press, found in the built code:** Rook Post is chosen at any perch even when the day's sends are used up, and then only logs a refusal. With Rook Post at seal 2 every wall is a perch, so an angler could never cast there. Fix: `at.perch` is false when no send is left today or the gap between sends runs. While a send is left, the rook wins; step 3 u away to fish.
- **Hitch does not get in the way of fishing together:** it needs a leader who walked within the last second, 2 u or less ahead of you [built]. A friend sitting beside you is no leader.
- **Walk Home:** someone who stands still outside, alone, with both writs, casts. Ride and press to walk home. That is already how people use it.
- **The rear.** The owner rears at the press, before the host answers [built]. An angler who stands still skips the rear, full stop. No second answer is needed: the cast, the rook or the roof is the answer.
- **L3 is the click of the movement stick**, so the press itself can nudge the stick. Movement is ignored for **0.4 s after the press**, and "standing still" means moved at most 0.5 u in the last second. Live read 2.
- The owner's own direction is read by `input::own_dir_held_ms`, the same reading that lets go of the rein [built]. While a draft holds the keys the owner's stop rule is off (`input::held_by_draft`), so steering a draft never puts the rod away.

### 2.10 Co-op and authority
- **The host decides.** Holder, standing still, place, fish, row, dice and coins all live on the host.
- **No new message kind:**

| Message | Change |
|---|---|
| `SIGNAL` (9) | none: casts or puts away |
| `LET` (14, owner to host: "I let go of the rein") | also puts the sender's line away. The owner sends it when its own direction or gallop ends the line, and hides its own rod at once |
| `CREW` (8, host to all, and to a joiner) | gains `lines: [{slot, state, left, catch, fish, row}]`, `state` = out / bite / catch / quiet. `fish` is the number of rings, `row` is 0-3: which shadow to draw |

- **The owner's stop is what counts.** The host's own check (more than 2 u from the cast) is only a backstop, since relayed positions lag (co-op doc §2.4).
- **No message carries a coin count.** A hacked client can press the button; that is all.
- If a stop and a pull cross, the host's catch counts.
- A leaver's line ends. Their fish count stays under their name.

### 2.11 Dice and reloads
`economy::chance` seeds from the clock [built], and the sidecar is written at dawn, at a draft choice and after each game save. Quitting without a save and loading again would give back the fish **and fresh dice**, so a bad sitting could be rolled again.

Fix: each pull's number comes from a hash (`sidecar::fnv64`, then `kmp_coinfall::rng::Rng`) of campaign key, reign, player name and that player's **lifetime pull count** in the reign. The count is saved with the fish. After a reload the same pulls bring the same luck. A new reign changes it.

Kept in the camp's caps, by name as the Common Purse ledgers are (`crew::ledger_of`):
- `shoal@<name>`: fish **missing** (0-9), so an unknown name means a full water. Each dawn takes off 3 (or 2) a day passed, for everyone, present or not.
- `pulls@<name>`: the lifetime pull count.

A new name does not bring new fish: the writ stays with the old name on the bench.

**What is left:** the luck of a pull is fixed, the row it falls in is not. Someone could learn that pull 14 is a bag-sized number, reload, and make sure the row is long enough by then. That is a lot of reloading for at most one bag; accepted.

### 2.12 Abuse

| Try | Why it fails |
|---|---|
| Leave the PC running | 9 pulls, about 16 coins, once |
| Autoclicker on the signal | the second press puts the rod away; the same fish |
| Cancel to re-roll | the number is fixed by the pull count |
| Reload, or leave and come back | fish and dice are saved by name |
| Change seats | the keys go by name, not by seat. The built rook and rein caps still go by seat |
| Claim a catch | no message for it |
| Four anglers hand it all to one purse | 65 coins a full day between them; purse room, the draw limit and Pauper's Dawn's island cap hold |

### 2.13 How it looks and sounds
Ours, 32 px a unit, point filtered, whole pixels, `palette.toml` colours, none of the game's art in the repo. Drawn the way the rook and the rein's rope are today [built]: overlay sprites projected from world points. That works on every steed and every screen without the rider-layer code, which has only run on our own pack steed.

| Piece | Drawing | Motion |
|---|---|---|
| Rod | 16×12 px, wood ramp | 4 drawings to cast, 3 to pull, 10 Hz |
| Line | 1 px, stepped, 1-2 px of sag (the rein's rope code) | follows the bobber |
| Bobber | 2×3 px, gem red over cream | 2 drawings at 4 Hz, dips 2 px on a bite |
| Ripples | rings 5, 9 and 13 px wide: the fish left | 3 drawings at 6 Hz |
| **Shadow** | small when the boot is open, long for the pike, long with a brass glint for the purse | 2 drawings at 4 Hz, circling on whole pixels |
| Ordinary catch | 6×5 px: minnow, weed or glove, by pull number | 5-step arc at 15 Hz |
| Boot / Pike / Purse | 7×7, 14×6, 11×10 px | same arc, then pours for 3 drawings |
| Ice hole | 14×4 px, only if live read 1 asks for it | still |

- **The shadow is the streak made visible.** Everyone near sees it, so a crew can gather round a line that has the glint.
- Colours still to read from the game: a weed green and a water white.
- The splash: `Holder.splashMidPrefab` [dump], used by the game where coins and arrows hit the water. Sounds: `Droppable.splashSound` on cast and pull, the coin's own sounds, and the bag's sparkle for a Sunken Purse (`PAY`'s sparkle path, with 0 coins).
- Overlay sprites are not lit by the biome. The rook has the same limit. Check at night; if the rod glows, darken its ramp by night.

### 2.14 What the game already has

| Piece | What it is [dump] | Verdict |
|---|---|---|
| `PayableFishingRod` | a fixed spot: pay 1, wait, **pay again inside a reaction time** | the minigame he does not want. Different enough. Not called |
| `Fisher`, `Fish` | pikemen take a fish as a job | not used; their income is untouched |
| `River`, `Water` | the stream (freezes) and the front water | read only |

---

## 3. The other cards

Coins are per player and day over an 18-day island. The percentages are sheet %, islands 1 / 3 / 5.

### 3.1 **Torn Map** (#176) *(co-op, weird; first batch)*

| | |
|---|---|
| id, tier, scope, Banner, seals | `torn_map`, Gem, kingdom, Kin + Bounty, 1, `multiplayer_only` |
| Text | "Two marks under one flag. You see theirs. They see yours." |
| Rule | Every third dawn a torn flag stands on the road, 8-40 u past one outer wall, at least 12 u from a portal. Everyone sees the flag. By it lie **two X marks, 2.5 to 4 u apart**. Half the crew sees only the first, half only the second. Each mark needs a monarch standing on it (within 0.4 u) who **cannot** see it. Both at once for 2 s, and both pits open. Gone at dusk |
| Cap | one map at a time, about 6 an island |
| Why it is fun | You stand on the same stretch of road, each seeing where the other must go: "left, left, stop, back a bit". Without voice, ride onto the mark you see to show it, then swap |
| What you see | the flag, your friend's X (never your own), the dig, two pits that burst |
| Coins | `8 + 2·island` for each monarch within 8 u, at most 4 of them, half in each pit. Two maps in three solved [guess]: **2.2 / 3.1 / 4.0 a day, 16 / 14 / 14%**. All solved: 24 / 20 / 21% |
| Solo, leave, crowd | **Alone:** one X, visible, for half the coins. **Leave or join:** the halves are dealt again. **Crowd:** any two from opposite halves |
| Griefing | none. Nobody can take or block; a third rider of the same half can stand in |
| Purses | a pit drops 12 at a time, and four players share 40 to 72 coins on the ground. Overflow goes to the stash or the pool |
| Brute force | two riders can shuffle about until it opens. That is digging, and it costs time |
| Hooks | **built:** crew positions on the host, borders, portals, `economy::queue`. **New:** the world marker (§4), **sent only to the seats that may see it** |
| Cue | flag 8×14 px, X 9×7 px in dark wood, pit 12×8 px, the game's `Holder.buildingDustPrefab` |

### 3.2 **Penny Sapling** (#172) *(weird; first batch)*

| | |
|---|---|
| id, tier, scope, Banner, seals | `penny_sapling`, Copper, personal, Sheaf, 1 |
| Text | "Drop a coin on bare grass and it takes root. Come back when it bears." |
| Rule | With no tree of yours standing, one coin you drop on open ground takes root if it lies there 2 s. No building, tree, payable or person within 2 u. It bears **2 coins at the first dawn, then 4, 7 and 10**, and stops. Walk through it and they fall. Outside the outer wall the last step is **14**. Greed passing within 2 u at night strip it to a stump |
| Cap | one tree |
| Why it is fun | A coin tree you planted. Pick it early because you are broke, or leave it? Safe inside, or four more outside where the Greed walk? |
| What you see | sprout, sapling, tree, with one brass dot per 2 coins, then coins raining down |
| Coins | 9 clear every 4 days: **2.2 a day, 16 / 10 / 8%**. Always outside and never robbed: 3.2, 23 / 14 / 11% |
| Crew | personal: each planter has one. Anyone may ride through it and take the coins, as with any coin on the ground |
| Pauper's Dawn | a tree can hide 14 coins from the dawn check; its 3 an island bound it |
| How the host knows | **No client message.** The host looks for a `DroppableCurrency` that lies still and whose dropper is the holder's monarch. It removes that coin and plants. The `coins` debug command already reads `dropper` and `droppedBy` [built]; that it names the right monarch for a client's coin is [inferred] |
| Risks | A coin meant to hire someone: the 2 s and the empty ground keep those out. Dropper and cooldown behave differently for clients' coins (`nplayer.rs`), live read 6 |

### 3.3 **Beaters** (#177) *(co-op; first batch)*

| | |
|---|---|
| id, tier, scope, Banner, seals | `beaters`, Copper, kingdom, Kin + Yew, 1, `multiplayer_only` |
| Text | "Drive a deer between two crowns and it drops its purse and bolts." |
| Rule | By day, a live deer with a monarch within 5 u on **each** side drops **2 coins toward each of them**. It runs on alive, and archers may still shoot it. Each deer pays once |
| Cap | 2 deer a day for each pair of monarchs, rounded up |
| Why it is fun | Players already herd deer [web]. In the game's threat check a monarch is tested for `isMoving` [dump], so one can wait dead still while the other drives [inferred]. That is how beaters hunt |
| What you see | a "!" over a deer with one side closed, then coins flying both ways |
| Coins | one deer a day [guess]: **2 a day each, 14 / 9 / 7%**. At the cap: 4, 29 / 18 / 14% |
| Fat Game | **does not raise it.** The four coins are a fixed number |
| Solo, leave, crowd | **Alone:** a deer pinned between you and your outer wall, within 5 u of both, drops 2. **Crowd:** any two |
| Hooks | **built:** positions, `economy::queue`. **New:** a deer sweep 4 times a second. `threatRange` is 4 and `alertRange` 6, `runSpeed` 2.75 [C#] |
| Risks | Pooled deer come back as the same object: forget "paid" when a deer is switched off. The daily cap holds either way. The state that makes a deer follow a monarch (some steeds attract deer) only makes one pin easy |

### 3.4 Next, not in the first batch
The full write-ups (looks, hooks, edge cases) are in this file at commit `5fc72e6`. Copy a card back from there when its turn comes, and recheck it against §8.

| Card | Rule in short | Coins a day, islands 1 / 3 / 5 | Why it waits |
|---|---|---|---|
| **Fallen Star** #174, Copper, kingdom, Bounty | Every third night, never under a blood moon, a star falls 10-25 u past the wall, at least 8 u from a portal. The first monarch there cracks it: `4 + 2·island` a player, at most 4 shares, in bursts of 12. Gone at dawn | half fetched [guess] 1.0 / 1.7 / 2.3 (7 / 7 / 8%); all 14 / 15 / 16% | good and cheap once the marker exists. Out of the batch only to keep the total down (§5) |
| **Magpie's Nest** #173, Copper, kingdom, Sheaf | A bird settles in one tree near the wall. `4 + island` a player, 2 more each dawn, up to `8 + 2·island`. Fell that tree | 1.6 / 2.0 / 2.4 (11 / 9 / 8%) | needs a live tree picked and watched |
| **King's Derby** #178, Copper, kingdom, Kin | Two signal at the castle and race to the far wall and back for 6-14 coins, a third to the loser. One every 2 days | 1.5 / 2.5 / 3.5 (11 / 11 / 12%) | needs the paired signal (co-op doc, K24), not built |
| **The Begging King** #175, Copper, personal, Camp | Broke and standing still by day, each subject who passes tosses a coin: `8 + island` a day, 3 days an island | up to 1.5 / 1.8 / 2.2 (11 / 8 / 8%) | funny, but close to Pauper's Dawn: both pay for being broke. Needs a coin thrown from a unit |

**Cut: What the River Took (#179).** It gave back overflow. Deep Pockets, Common Purse and the Sheaf Full bonus already stop overflow reaching the river. It made nothing, was dead beside a stash, and was the only card that trusted a client's count. The number is free again.

---

## 4. The world marker
A thing of ours at a place: `{id, kind, x, stage, ends_day, seats}`. The host keeps it (a `marks` list in the camp's sidecar; an old file without it reads as none), checks who stands near, and sends `MARK` (the next free kind) with the full list **that seat may see**, on a change, every 5 s while not empty, and to a joiner. A client draws only what it was sent, so Torn Map's secret is kept on the wire too. Torn Map and Penny Sapling use it now; Fallen Star and Magpie's Nest later.

---

## 5. First batch

| | Card | In one line | Co-op |
|---|---|---|---|
| 1 | **Royal Angler** #171 | Press once, and a coin comes up every pull; the longer you sit, the better the chance of something strange, up to a purse of 20 | a crewmate beside you adds chances |
| 2 | **Torn Map** #176 | Two buried pits: you see your friend's mark, your friend sees yours | needs two |
| 3 | **Penny Sapling** #172 | Drop a coin on bare grass and grow a coin tree | anyone may pick |
| 4 | **Beaters** #177 | Trap a deer between two crowns and it spills coins both ways | needs two |

**All four held, typical use:** 10.1 / 11.0 / 11.9 coins a day for a player who holds them all, sheet 73 / 48 / 41%. For a crew of two (one angler, one planter) that is 103 / 71 / 62 crew %. **So the batch can double a pair's island 1 income on the model.** It takes four picks, two of them Gems, so a crew holds them all only for the end of island 1 at best. Still the first thing to check on real runs. Knobs, in order: the fish (3 a dawn to 2), the Map (every third dawn to every fourth), the Sapling's last step.

**These break an older rule.** AUGMENTS §2.5 limits a sealed coin generator to 12 coins a day and 30 an island per monarch. Royal Angler can bring up to 105 an island (seal 2: 117) and 49 in one lucky sitting; Torn Map up to 60 to 108. The rule was written for writs that pay for nothing. Pass 2's coin writs (Golden Grove, Moneylender's Favour) already left it behind, and the card check does not enforce it on the `crew` verb. Amend the AUGMENTS line with step A: it covers `payout` writs, and coin cards you play for are held to this doc's shares.

---

## 6. Build spec, first batch

Build in this order; each step lands alone: **A** Royal Angler, **B** the marker with Torn Map, **C** Penny Sapling, **D** Beaters. Rebase on the Ragged Riders branch if it lands first: both touch `mod.rs`, `commands.json` and the pack counts.

### 6.1 Files

| File | A: Royal Angler | B, C, D |
|---|---|---|
| `mods/coinfall/cards/*.toml` | `royal_angler.toml`: gem, personal, sheaf, seals 2, launch, `verb = "crew"`, `kind = "royal_angler"`. The verb takes a personal card that also works solo: only the Kin Banner demands `multiplayer_only`, and `crew::plan` reads a seat's own writs [built] | `torn_map.toml`, `penny_sapling.toml`, `beaters.toml`, the same verb |
| `crates/kmp-coinfall/src/card.rs` | `CrewKind::RoyalAngler` | `TornMap`, `PennySapling`, `Beaters` |
| `crates/kmp-coinfall/src/fishing.rs` (new, pure) | `SHOAL = 9`, `REGROW = [3, 2]`, the ladder, `opens(seals, company)`, `table(row, …)`, `roll(table, u)`, `pull_seed(key, reign, name, n)`, `regrow(missing, days, anglers)`, a `Line` with times passed in: out, bite, catch, pause, quiet | – |
| `crates/kmp-coinfall/src/gold.rs` (new, pure) | – | who sees which mark, both-held timer, flag placement against walls and portals; growth steps; deer pinned, cap by crew size |
| `crates/kmp-coinfall/src/crew.rs` | `SignalAt.line_out`, `.standing`; `Use::PutAway`, `Use::Cast`; the order of §2.9 | – |
| `crates/kmp-coinfall/src/lib.rs` | the module; the pack counts | same |
| `crates/kmp-loader/src/coinfall/fishing.rs` (new) | host: lines, ticks from the crew sweep, catch by `economy::queue`; owner: stop rule, cues | – |
| `crates/kmp-loader/src/coinfall/gold.rs` (new) | – | host: marks, ground-coin sweep, deer sweep; everyone: cues |
| `crates/kmp-loader/src/coinfall/crew.rs` | `on_signal`: perch only when a send is left; fill the new facts. `own_tick`: no rear for a standing angler. `Msg::Let` also drops the line. A hit ends a line. `lines` in the view | call into `gold.rs` |
| `crates/kmp-loader/src/coinfall/net.rs` | `CrewView.lines` (and `shape()` clears its clocks); `decode` bounds slot, state, rings 0-3, row 0-3 | `MARK`: the next free kind, at most 16 marks |
| `crates/kmp-loader/src/coinfall/mod.rs` | in `dawn`, regrow by `f.day - c.last_dawn` **before** `last_dawn` is set; tick; `reset` and `stand_down` | dawn and dusk of marks |
| `crates/kmp-loader/src/coinfall/save.rs` | nothing: the two keys ride in `caps` | `marks` |
| `crates/kmp-loader/data/contract.txt` | `Holder splashMidPrefab`, `Droppable splashSound` | `Deer` class and position, `Holder buildingDustPrefab`; `Droppable dropper` is there |
| `crates/kmp-loader/data/commands.json`, the Coinfall debug commands | test only: `fish {slot, row?, missing?, u?}` forces the next number | `mark {kind, x}` |
| `tools/art/gen_art.py`, `palette.toml` | the drawings of §2.13 | flag, X, pit, sapling steps, "!" (Hue and Cry's) |
| Docs | a build record in this doc, STATUS, the AUGMENTS seals list | same |

### 6.2 Named tests (`tools/build.ps1 test --package <crate> <name>`)

`kmp-coinfall`:
- `fishing::the_ordinary_catch_is_one_coin_at_every_row`
- `fishing::a_row_opens_catches_and_never_changes_a_chance_or_a_value`
- `fishing::every_table_sums_to_one`
- `fishing::a_full_sitting_is_worth_what_the_doc_says` (16.31 at seal 1, 19.01 at seal 2, 3.16 for three pulls)
- `fishing::company_opens_one_pull_sooner_and_the_purse_still_needs_one`
- `fishing::the_water_rests_and_never_holds_more_than_nine`
- `fishing::the_same_pull_gives_the_same_luck_after_a_reload`
- `fishing::a_row_lives_five_seconds_past_the_water`
- `fishing::a_cancelled_cast_costs_nothing`
- `crew::the_signal_table_reads_top_to_bottom` (extended: line out first, cast above the walk home)
- `gold::nobody_sees_the_mark_they_must_stand_on`
- `gold::both_marks_must_be_held_together`
- `gold::the_flag_keeps_clear_of_portals_and_walls`
- `gold::a_sapling_bears_2_4_7_10_and_14_outside`
- `gold::a_deer_pays_once_and_four_coins_whatever_fat_game_says`
- counts: `pack_tests::launch_pack_validates` (cards +4, launch +4, Sheaf +2, Kin +2, personal +2, capped +1, unique +3), `pack_tests::launch_pack_keeps_growing_for_30_islands`, and `effects`' `the_in_game_pool_never_runs_dry` (`LIVE_POOL` is 78 today, +4; the Ragged Riders branch changes it too)

`kmp-loader`:
- `net::a_line_and_a_mark_survive_the_wire`, `net::a_line_out_of_range_is_refused`
- `fishing::a_nudge_of_the_stick_right_after_the_press_is_ignored`
- `fishing::fish_and_pulls_go_by_name_not_by_seat`
- `save::marks_survive_the_sidecar_and_an_old_file_has_none`

### 6.3 One short live run (rig, two copies, rig saves, sound off)
Before step A's art, one read-only pass answers reads 1, 2 and 6. After D, one run:
1. Host grants all four. The client casts with the test press: three pulls, then rides off. Expect 3 coins in the client's purse on both machines, 6 fish left, line gone on both.
2. `fish {u}` forces a Sunken Purse. Shot at 1:1 by day and by night. Purse +20, none lost.
3. Force a Greed hit in mid-cast. Line and row gone.
4. Draft opened in mid-cast: the line stays, the pull pays.
5. Quit without saving, load, pull again in the same row: the same catch.
6. `mark` a Torn Map: shot from each copy shows one X each, not the same one. Stand, wait 2 s, pits open.
7. The client drops a coin on grass and walks off: a sprout on both. Advance four dawns, ride through: 10 coins.
8. Pin a deer: 2 coins each side. The same deer again: nothing.

A real pad in hand (L3) stays for Stephen, with the other pad checks in STATUS.

### 6.4 Live reads

| # | Question | Decides |
|---|---|---|
| 1 | The front water in each biome and in winter: height on screen, frozen look | bobber height, ice hole |
| 2 | How far an L3 press moves the steed; whether `own_dir_held_ms` sees it | the 0.4 s grace |
| 3 | `splashMidPrefab` spawned by us: one machine only? Back to its pool? | our own splash drawing instead |
| 4 | Where 20 coins land around a monarch, how many the client picks up, whether a crewmate or subject takes them first | bursts, spread |
| 5 | What marks a monarch in a cave, portal or boat on the host | the "no" list of §2.3 |
| 6 | `dropper` / `droppedBy` on the host for a client's dropped coin, and whether the dropper picks it up again inside 2 s | Penny Sapling without a message |
| 7 | Does a still monarch really not scare a deer (`Deer.IsThreat`)? The prefab's `threatRange` | 5 u in Beaters |
| 8 | `Director.secondsPerInGameHour` | the length of a day here is [web] |
| 9 | Overlay sprites at night beside the game's own | a darker ramp |
| 10 | Real income a day from `director.jsonl` | every percentage here |

---

## 7. Asked and answered
Stephen said go to all three as recommended (2026-12-15).
1. **The fish run out: 9 pulls (about 90 s), then 3 come back each dawn. Is that enough sitting?** [Yes. It lets one sitting run long enough for the rare catches, without making fishing the whole economy. The alternative is more fish, with a smaller bag.]
2. **A pair holding all four cards could roughly double its early income, on our guessed income model. Build all four, or tone them down first?** [Build them as written and play. It takes four picks, so it comes late on island 1 and fades after. If it is too much, fish come back slower first; the bag of 20 stays.]
3. **Should that crewmate help the odds (rare catches open one pull sooner)?** [Yes. It gives two friends a reason to sit by the water, and it adds chances, not coins per catch.]

---

## 8. Critique: what changed and why

| Id | Change | Why |
|---|---|---|
| G1 | **No empty pulls.** Weed (0 coins, 30%) and the double coin (5%) are gone; an ordinary pull is always one coin. | "When you pull the rod out of the water a coin comes out." A pull that pays nothing broke that. It was an open question; his words answer it. |
| G2 | **6 bites a day became 9 fish that regrow 3 a dawn.** | With 6 bites only pulls 5 and 6 could land the bag: 5.9% on a perfect day, 1 in 17, and 0% for someone who makes three casts. The row hardly mattered. Now a row runs 9 pulls and five of them can land it: 22.6% a sitting. The ceiling fell from 7.1 to 5.8 coins a day (51 to 42% on island 1). |
| G3 | Purse chance 3% to 5%. Boot and Pike unchanged. | A real hope, see G2. The old figures were recomputed and were right: 7.1 and 8.1 a day. |
| G4 | Seal 2 opens everything **two** pulls sooner, not one. | One pull sooner is worth 8% more coins here, too little for a second Gem pick. Now +17%, and a short stop can land the bag. |
| G5 | Two or more anglers: 2 fish a dawn each. | Four anglers at the old cap made 145% of the modelled income of a four-player crew on island 1. Now 76%. |
| G6 | **The yardstick is a crew's, not a player's.** Crew % added. | DIFFICULTY-SIM's formula has `√(N/2)`: it is the income of the whole crew at N = 2. Pass 2 copied it as "per player". Pass 2's own table needs the same correction. |
| G7 | **The dice are fixed per pull**, by name and pull count. | The built `economy::chance` seeds from the clock, and unsaved play is undone by a reload: free re-rolls of a bad sitting. |
| G8 | The rod goes away first on a second press; Rook Post yields when it has no send left. | The built table would have opened a rook instead of putting the rod away, and swallowed every press at a wall with Rook Post at seal 2. |
| G9 | No rear at all for a standing angler (was: hold it back until a second answer). | Less code and no late rear. |
| G10 | 0.4 s of grace after the press; standing still is loose; the owner's stop rules and the host only backs it up at 2 u (was 0.5 u). | L3 is a click of the movement stick. Relayed positions lag; the co-op doc asks for 2 u or more. |
| G11 | A draft no longer puts the rod away. | Drafts hold the monarch still anyway. Less to build, and nothing lost to a screen the player did not ask for. |
| G12 | **No new message kinds** for fishing: `LET` and `CREW` carry it. | Both do this job for the rein and the rook. `CREW` already goes to joiners. |
| G13 | The "tied bag on the bank" is gone; auto-recast stops at 30 coins, not 40. | 39 + 20 overflowed. 29 + 20 fits, with no extra state and no bag to hide coins in at dusk. |
| G14 | Drawn as overlay cues, not on the rider layer. **A shadow shows the row.** | The rider layer has only run on our own steed. The old design gave no sign that staying was paying off. |
| G15 | Company rule added. | Stephen loves co-op cards, and fishing had nothing for two. |
| G16 | "Standing still is a price" dropped from the rules. | Not at night inside the walls. The fish are the limit. |
| G17 | **Torn Map: both marks now lie by one flag, 2.5-4 u apart** (were on opposite sides of the castle). | Each player has their own camera. With the marks a map apart, nobody could see the mark and the friend at once, so "left, left, stop" could not happen. Reward shared by at most 4, half a pit each. |
| G18 | **Beaters pays a fixed 2 coins a side** and has one seal. | It read the deer's own purse. With Fat Game at seal 2, its own seal 2 and three deer it paid 12 coins a day each: 86% on island 1. |
| G19 | Penny Sapling: one tree, one seal; the host finds the coin itself. | Two trees outside made 6.5 a day, 47% on island 1, from waiting. The draft never said how the host learns of a client's coin. |
| G20 | What the River Took cut. | Duplicate of the stash and Sheaf Full, makes nothing, trusts a client's count. |
| G21 | Batch of four; Fallen Star moves to next. | Five at once was a lot of money and a lot to judge in one go. Two of four are co-op. |
| G22 | Rule 5 added: a gold card never multiplies another. | G18. |

**Checked and left alone:** the trigger (one press); anywhere by the water; winter; Gem; the values 3, 7 and 20; the water facts in `CoinFellFromBag`; "different enough" from `PayableFishingRod`; Common Purse's limits; no coin count from a client.

---

## 9. As built: Royal Angler, and the live reads (2026-12-15, on 0.2.6)

The code wins where it disagrees with §2 and §6.

### 9.1 What is where
- **Rules** (`kmp-coinfall/src/fishing.rs`, pure): catches, chances, fish, dice, the row, one line's clock, the owner's stop rule, standing still, the recast limit.
- **Signal table** (`crew::resolve`): the order of §2.9. `crew::rook_takes` says what a rook called now may take. 0 = the tower is no perch, and the press goes on down the table. While a send is left Rook Post is unchanged; Raise the Roof, Hitch and Walk Home keep their rows.
- **Game side** (`kmp-loader/src/coinfall/fishing.rs`): the host's `Water` (lines, rows, positions), the owner's stop, the drawing, the test command `fish`.
- **Wire:** no new kind. `CREW` (8) gains `lines`, `LET` (14) also ends the sender's line. 16 is still the next free kind.
- **Saved:** `shoal@<name>` and `pulls@<name>` in the camp's caps. Nothing else of a line is saved.
- **Art:** `tools/art/royal_angler.py` writes `crates/kmp-loader/data/royal_angler.txt`.

### 9.2 Differences from the spec
| Spec | Built | Why |
|---|---|---|
| §2.13 overlay sprites | sprites in the world, children of the angler's steed, with its own lit material (`Pow-Diffuse`), as Ragged Riders are drawn | the biome's light, night and mirroring come for free; no night ramp needed |
| rings 5, 9 and 13 wide | 5, 11 and 17 | nearer rings ran together into a mesh |
| the catch lands at the feet | it lands on the stone edge of the bank; the coins fall at the feet | between the hooves a minnow could not be seen |
| `splashMidPrefab` | our own splash (3 drawings) and `Droppable.splashSound` | the prefab is spawned through the pool, and whether a spawn stays on one machine is unknown |
| §2.8 extra draw credit for a catch | nothing added | the built pool ledger does it: a spill is a deposit by name and raises the draw room by as much. It is a ledger per day, so the credit ends at dawn |
| §2.7 "the stash or the Common Purse has 20 free" | the pool where the crew has one, else the angler's own stash | with the pool on a spill goes only there |
| no rear for an angler who stands still | also none for the press that puts a line away | |
| a refused rook logs its reason | the press goes on; with nothing else to do the log says "no rook: not back yet, or no more sends today" | |
| ice hole | not drawn | winter not seen |

### 9.3 Live reads of §6.4
Runs: run-1797374977 (read only, 0.2.6 as released), run-1797376405, run-1797377024 and run-1797378056 (with the card). Greece biome, land 5, days 18-25.

| # | Answer | Evidence |
|---|---|---|
| 1 | The bank ends at world y 0.31, steeds stand at 0.88, the water fills the screen below. Coins splash at -0.8 to -0.2 in every biome [dump]. The bobber's waterline sits at 0 and lies in visible water at every zoom seen. **Winter and the other biomes: not seen** | shots, all three runs |
| 2 | **Unseen: no pad on the rig.** The 0.4 s grace stays. `own_dir_held_ms` follows the monarch's own direction, a stick's too [dump] | static |
| 3 | Not tried: no test command spawns it. Our own splash instead | static |
| 4 | 20 coins fall within 0.8 u of the monarch. One that stands still picks up 14 or 15 of them in about a second; the rest lie until it rides through them, or a worker takes them | run-1797376405, three purses |
| 5 | Boat: `Player.isOnBoat`. Cave: `Managers.caveHelper`, `IsPositionInCave(x)`. Crown: `Player.get_hasCrown`. **Crown seen:** after the load Greed emptied the host's purse and knocked its crown off; it got "no water here (no crown)" until it had picked the crown up. Boat and cave could not be staged | run-1797377024, static |
| 6 | **Yes.** A client's dropped coin shows on the host within 0.05 s with `dropper` "Player 2" and policy 1. `droppedBy` is null everywhere, so read `dropper`. The game keeps the dropper off its own coin for 1.5 s [C#], **less than Penny Sapling's 2 s**. A subject took the coin after about 1.5 s | run-1797374977 |
| 7 | **Yes.** A monarch standing still never scared a deer, 4 s each at 6, 3.5, 2 and 1 u. Riding, Pegasus made it run at 2 to 3 u; a chariot rode through it unnoticed. `Deer.IsThreat`: not moving = no; a steed with `attractsDeer` = no. Defaults `alertRange` 6, `threatRange` 4 [C#]; the prefab's values were not read. Beaters' 5 u stands | run-1797374977 |
| 8 | About 10 s an in-game hour, 4 minutes a day | run-1797374977 |
| 9 | Not needed: the drawings are lit like the steed | night shots |
| 10 | Not read | |

### 9.4 Seen live, and not
- **Alone, no session:** cast, pulls, coins, recast; a draft opened by itself in mid-cast, the line stayed and paid.
- **Client (§6.3 1):** three pulls, purse 8 to 11 on both machines, 6 fish left, the line gone on both. Its test press hid its own rod at once and reached the host as `LET`. The 2 u backstop ended a line too, when the monarch moved with no key.
- **Purse of 20 (2):** by day and by night, on both machines (read 4 for the coins).
- **Greed hit in mid-cast (3):** line and row gone on both, 3 coins lost.
- **Draft in mid-cast (4):** the line stayed, the draft's own stick did not end it, the pull paid, closing with the gallop key did not count as riding off.
- **Reload (5):** the last game save and its sidecar were written together, after the purse. The coin pulled after that save was gone from both; the pull after the load had the same number (0.7116, then 0.9808) and brought the same coin.
- **A client leaves in mid-cast** (run-1797378056, by day, no hit): its line and the drawing go as soon as the host sees the peer leave. No pull, no coins for the empty monarch.
- **The host saves and quits in mid-cast:** saved and closed cleanly.
- **Also:** a dawn gave fish back; a purse at 30 or more stopped the recast; opting out in mid-cast cleared both screens; a client that came back kept its fish and pull count; two anglers side by side.
- **Not seen:** a real stick or L3 click; winter; other biomes; boat and cave; a boot or a pike in the game (on the sheet only); Common Purse, Rook Post or Lead Rein together with a line (unit tests only); more than two players; going from one campaign to another in the same session with a line out (it runs the same `stand_down` as opting out, which was seen).

---

## 10. As built: the world marker, Torn Map, Penny Sapling, Beaters (2026-12-15, on 0.2.6)

The code wins where it disagrees with §3, §4 and §6.

### 10.1 What is where
- **Rules** (`kmp-coinfall/src/gold.rs`, pure): the kinds of mark, who sees and who counts on which X, the hold, the pits' coins, the map's place, the tree's growth and harvest, how a deer is pinned, the caps.
- **Game side** (`kmp-loader/src/coinfall/gold.rs`): the host's marks, the four-times-a-second sweep, the drawing, the test command `mark`.
- **Wire:** `MARK` is kind **16**, host to one client: `{id, kind, x, stage}` for what that seat may see, at most 16, with bounds on every number. Sent on a change, when a seat changes hands, every 5 s while not empty, and once when it empties. A list older than 15 s is not drawn. 17 is the next free kind. Nothing about coins, marks or deer comes from a client.
- **The host is a player too:** its own screen gets its list through the same filter, and a map's X says nothing about which of the two it is.
- **Saved:** `marks` in the camp's sidecar: what the game's last save met, as with the Ragged Riders. The sidecar is also written at dawn, and a newer list beside an older purse would lose or double a tree. Deer and their "!" are never saved.
- **Stand-down, menu, leaving:** the sprites, the hold, the coins being watched, the deer and what was told are cleared. The marks wait with the campaign.
- **Art:** `tools/art/gold_cards.py` writes `crates/kmp-loader/data/gold_cards.txt`.

### 10.2 Differences from the spec
| Spec | Built | Why |
|---|---|---|
| §4 a mark carries `ends_day` and `seats` | a map's mark carries its day, a tree's its owner and last morning; seats are worked out from who is here | anyone coming or going deals the X marks again and starts the 2 s anew |
| §3.1 | by day only; no place (walls at the shore, portals near) means no map, and it looks again every 5 s. The pits stay until dusk, which is also how the day knows it was paid | |
| §3.1 alone | one X in the open, half the coins. Works for a card bought together when the others leave | |
| §3.2 rule: a coin 2 s on bare grass | also: nothing built, growing or walking within 2 u, no monarch within 1 u, not in a cave, not on a building's ground (the game's own question before it places one), and no vagrant on its way to that coin | a hire or a payment is never eaten. The game gives a coin back to its dropper after 1.5 s, so the planter has to step aside |
| "landed" | it lies still for 2 s | on the host a client's coin never touches the ground: the game moves it (run-1797379854) |
| whose coin | the host's: `dropper`. A client's: the net id, which lies in that client's own range | the third client and later arrive without a dropper |
| the coin is taken out | through the game's pool on every machine, read again at that moment, and the tree is planted only once the coin is gone | no doubled coin |
| the numbers 2 / 4 / 7 / 10 (14 outside) | what hangs on the tree, not what a dawn adds. Outside is judged when the tree is looked at, so a wall built past it makes it 10 | |
| one tree | one tree a name; a new one on another island gives up the old one; a stump goes next morning or under a new coin. At most 13 trees in a campaign, so a map always has room | |
| who harvests | any monarch who rides through. Standing there as it ripens does not count | |
| §3.3 deer | each screen keeps the "!" over its own copy of the deer. "Paid" follows the deer until its body is switched off or jumps more than 6 u | |
| the world prefab's dust | our own five drawings | as with the splash: whether a spawn stays on one machine is unknown |

**Pack test:** 98 launch writs make a repeat rarer. One reign in 20 now has its first Might on island 4, not 3, so `launch_pack_keeps_growing_for_30_islands` was relaxed: it starts at island 4, and checks all ten seeds instead of one.

### 10.3 Seen live, and not
Runs: run-1797379854 (found the faults below) and run-1797380591 (fixed), host and one client; then one game alone, no session, for what had changed or never run: run-1797381632 and run-1797381766 (the same save loaded again). Greece, land 5, reign days 159 to 166, no exceptions, audio peak 0.

- **Torn Map:** the game placed it itself three times (x -45, -33.5, -41.5). One X each, not the same one: the host's seen on its screen, the client's read from what it holds and draws (its camera was zoomed out, no close look). Own X for 4 s: nothing. Each on the other's X: 10 + 10 coins, two pits on both screens. The client left: one X, 5 coins. Gone by night, and the next morning.
- **Penny Sapling:** the client's coin was gone on both machines and a sprout stood on both; the host's too. A coin on the tower's ground did not root. 1, 2, 3, 4 dawns: the steps came; 2, 4, 14 and 14 coins fell. The client left after two dawns, missed one and came back: one tree, its own, three dawns old. Greed stripped a tree at night; the stump was gone in the morning.
- **Beaters:** "!" with one side closed, then 2 coins a side, and the deer ran. The same deer again: nothing. After two the log said none were left that day (a third deer was not tried); the next day paid again.
- **Saved:** after a game save the sidecar held the trees and the open pit as they were at that save, and the next dawn did not change that.
- **Alone, no session:** a coin rooted (the first one, dropped beside a subject, was kept and not planted); "!" over deer with one side closed; one X held for 2 s paid 5. The tree at two dawns was saved, the game quit and loaded again: one tree, same place, same step. The next dawn made it three, and riding through it paid 7. A full tree inside the walls paid 10.
- **Opting out and in again:** both screens empty, then the stump again.
- **Faults found and fixed:** things stood behind the scenery (now in front of the steeds, behind the grass), the X and the pits were hidden by the grass (redrawn upright and larger, the flag too), a client's coin never rooted (see "landed").
- **Changed after the two-player runs, seen alone:** the "!" is 14 px lower and the pits 2 px higher; things stand 0.1 in front of the steed (was 0.03, less than the step between two players' steeds); a ride-through is at most 4 u a look (was 8); a coin that is kept from rooting is looked at once a second, not four times.
- **Not seen:** the "!" on a client's screen; loading a save with an opened map; Torn Map and Beaters with three or more; a deer against the outer wall alone; a vagrant hired next to a planted coin; a tree across a crossing to another island; other biomes, winter; the burst of the pits and the glint in motion (stills only).

### 10.4 Review (2026-12-15, run-1797382673, host and one client)
- **Fixed:** casting within a quarter second of riding off left the new line hidden on its owner's screen, and moving no longer put it away (8 of 8 tries right in the run). The host always saw the left X, so it knew to look to the right: the two are now dealt by the map's own dice. A planter who empties a purse on the ground no longer has every coin looked round at once: two a look, the longest waiting first. After a lost crown the crew is told that the marks are gone, not left with them for 15 s.
- **Seen:** a natural map (own X for 3 s: nothing, swapped: 10 + 10); a draft opening in mid-cast; both crowns lost at night, after which neither machine had a mark or a line left.
- **Not seen:** a coin rooting with the two-a-look rule (unit test only; the pile lay on a building's ground or was picked up), the "!" on a client's screen (night fell).
