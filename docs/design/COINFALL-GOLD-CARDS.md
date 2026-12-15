# Coinfall gold cards: fishing, and eight more ways to make a coin

Status: design only, 2026-12-15. Nothing here is built and nothing was run in a game.

Stephen: "We should make some clever gold generating cards too. It can't be overpowered, but I imagine one where you can fish. And it's random but when you pull the rod out of the water a coin comes out. And the number of coins can vary based on how many times you've fished already consecutively (like within 5 seconds of eachother). etc etc. No mini game, and the fishing can restarrt automatically so if a player actually wants to wait for a bit they don't have to manually press it. moving cancels it etc etc"

Stephen, binding: ""vary based on how many times you've fished" doesn't mean increase coin count as time goes on, it just means allow for rarer catches to come into play, where you could pull out a bag of 20 coins or something. but no linear increase, just more chances at it)"

Inputs: [COINFALL-PASS-2.md](COINFALL-PASS-2.md) (principles §1, balance sheet §6, as built §12), [COINFALL-COOP-CARDS.md](COINFALL-COOP-CARDS.md) (principles §2, as built §11), [AUGMENTS.md](AUGMENTS.md), the TOMLs in `mods/coinfall/cards`, the loader code, the dump (names and facts only) and the Kingdom wiki.

Labels: **[dump]** seen in the static dump. **[C#]** a code initializer that a prefab may override. **[built]** in our code today. **[web]** community source, unverified. **[guess]** my estimate. Percentages and expected coins are arithmetic on the numbers printed here.

---

## 1. Rules for a gold card

1. **You do it or you see it.** No card here pays because a clock ticked. You ride somewhere, stand somewhere, or spot something.
2. **Pass 2 still holds.** Never pour coins into a full bag; pay when coins matter, scale with the island, or make the moment the point.
3. **The world is the limit.** Fish go quiet, a star fades at dawn, a bird flies off. Where a number is needed as well, the world shows it running out.
4. **Standing still is a price.** Daylight is about 165 s of a day of about 4 minutes [web]. A coin earned by waiting is paid for with building, scouting and tax rides.
5. **The host decides every coin.** A client says what its monarch does; it never says what it earned.

Yardstick: pass 2's income per player, **250 coins on island 1, 410 on island 3, 520 on island 5**, at 18 days an island. Percentages below are of that.

What the wiki adds about how coins come and go [web: [Coin](https://kingdomthegame.fandom.com/wiki/Coin), [Pikeman](https://kingdomthegame.fandom.com/wiki/Pikeman), [Deer](https://kingdomthegame.fandom.com/wiki/Deer), [Merchant](https://kingdomthegame.fandom.com/wiki/Merchant)]:
- Farms and hunting are the steady income. Trees and ruin chests are one-time finds.
- Coins are also armour: a greedling takes one a bump, a breeder more than twenty a punch.
- A coin on the ground disappears after 2 minutes. About half of what an overflowing or struck purse spills ends in the river.
- **Pikemen already fish**: by day, near the walls, one coin a fish, winter included. The wiki calls it a good source of income in that season. So a fishing monarch fits the world, and fish in winter are normal.

---

## 2. Fishing: **Royal Angler** (#171)

| | |
|---|---|
| id | `royal_angler` |
| Tier / scope / Banner | Gem, personal, Sheaf |
| Seals | 2 |
| Tithe | 6 (Gem default) |
| Card text | "Cast a line wherever you stand. The longer you sit, the stranger the catch." |

Gem, not Copper, because of its ceiling (§2.5).

### 2.1 How it plays
1. Stand still and press the **signal** (Q / L3) once. The monarch takes out a rod and casts.
2. The bobber sits, dips, and the line comes up with something on it. Coins pop out and land at your feet.
3. The line goes out again by itself, until you move or the fish go quiet. There is no timing, no second press and no minigame.
4. **Moving puts the rod away.** So does pressing the signal again.

### 2.2 Starting and stopping

**Why the signal, and not simply standing still.** The water runs past everything you do, so a stand-still trigger would also cast while you pay for a wall, wait for a builder or hide at night. One press says "I mean to wait here", and everything after it is automatic.

| Input | Already means | So |
|---|---|---|
| Pay (down / A) | pay or drop | not used; it still works while the line is out, so you can pay or hire without reeling in |
| Signal (Q / L3) | crew writs; else the steed only rears | **casts** when you stand still and no crew writ wants the press |
| E / R3 | reopen a draft | not used |
| Tab / View | villager counter | not used |

**Order.** `crew::resolve` reads a table top to bottom [built]. Fishing goes below Raise the Roof, Rook Post and Lead Rein's hitch. One row overlaps: Lead Rein's walk home (outside the walls, alone). There, **standing still casts, riding walks home**. Nothing changes for a player without Royal Angler. A later paired signal (King's Derby, Changeling) keeps its priority through K24's short wait.

**The rear.** Today the owner rears at the press, before the host resolves it [built]. An angler should not rear and cast at once. So a holder who stands still holds the rear back, the host answers "cast" or something else, and only the second answer rears. Everyone else keeps today's instant rear.

**What ends a line:**

| Cause | What happens | Streak |
|---|---|---|
| Your own direction held 0.15 s, or moved over 0.5 u | rod away at once, nothing caught | kept if you cast again within 5 s |
| Signal again | rod away | same |
| Greed hit | rod away; the hit is the game's own | lost |
| A draft opens | rod away | **held while the draft is open**, then 5 s |
| Rein, rook, steed swap, boat, cave, crossing, crown lost | rod away | lost |
| A pause that stops the clock | everything waits | unchanged |
| A menu in co-op (the clock runs) | fishing goes on | unchanged |

- **The 5 seconds** run from the moment a line leaves the water (a pull or a cancel) to the next cast. The recast pause is 1.5 s, so a line left alone never breaks its own streak. The window lets you shuffle over, pay someone and cast again.
- **A cancelled cast costs no bite, pays nothing and adds nothing to the streak.** The host rolls only at the pull, so cancelling cannot fish for a better roll.
- You fish from the saddle: a monarch in this game does not dismount. The steed may graze meanwhile.

### 2.3 Where
- **Anywhere on land, on either side of the walls.** The game itself treats the water as running past every spot: a coin that falls out of a bag can go into it wherever the monarch stands. `Player.CoinFellFromBag` checks only `CanDropInWater(type)` and a probability (`overflowCoinsWaterProbability`), never a place; the coin then moves to depth z −2 and splashes at a random height between −0.8 and −0.2 [dump].
- **No:** inside a cave or a portal, on the boat, during a crossing.
- **Docks** need no rule. The waiting boat is just a good place to fish.
- **Biomes:** I found nothing in that path that depends on the biome, but the odd ones (desert, Dead Lands, the Greece camp) need live check 1.
- **Winter: fishing stays open.** Winter is a window where coins are short, and pikemen fish through it [web]. The scenery stream does freeze: `River` sets its `Frozen` animation and stops its sound, splashes and particles when `World.IsWinter` [dump]. The front `Water` class has no such check [dump]. If it looks frozen in play, we draw a small ice hole under the bobber; the rules stay the same.
- A coin landing beside a vagrant hires them, and Greed can grab one. That is the game's own coin on the ground, and it is a good joke at a camp.

### 2.4 The catch

One cast takes **12 s** on average: cast 1 s, wait 6-11 s (random), pull 1 s, pause 1.5 s.

**Order of the roll.** First the rare catches that are open. If none comes, the ordinary roll, which is **the same on the first pull and the last**:

| Ordinary catch | Coins | Share |
|---|---|---|
| **Riverweed** (a green tangle, dripping) | 0 | 30% |
| **A coin** | 1 | 65% |
| **Two coins** stuck together | 2 | 5% |

The weed is there because he asked for random, and a pull that can fail makes the next one worth watching. It is a named thing you see, not an empty hook. He can turn it off (§7).

**The ladder.** "In a row" counts pulls already landed in this streak.

| Rare catch | Look | Coins | Chance per pull | Opens at, seal 1 | Opens at, seal 2 |
|---|---|---|---|---|---|
| **Drowned Boot** | a boot that pours out coins | 3 | 8% | 2 in a row (3rd pull) | 1 in a row (2nd pull) |
| **Coin-Fat Pike** | a long fish that spits coins and flops back in | 7 | 4% | 3 in a row (4th pull) | 2 in a row (3rd pull) |
| **Sunken Purse** | a dripping leather bag, bigger than the rest | **20** | 3% | 4 in a row (5th pull) | 3 in a row (4th pull) |

**The streak never changes what a catch is worth, and never raises a chance that is already open.** It only opens a rarer thing. A coin is one coin at pull 1 and at pull 6.

Exact odds per pull at seal 1 (each row sums to 100):

| In a row | Weed | 1 coin | 2 coins | Boot 3 | Pike 7 | Purse 20 |
|---|---|---|---|---|---|---|
| 0-1 | 30.0 | 65.0 | 5.0 | – | – | – |
| 2 | 27.6 | 59.8 | 4.6 | 8 | – | – |
| 3 | 26.4 | 57.2 | 4.4 | 8 | 4 | – |
| 4 and up | 25.5 | 55.25 | 4.25 | 8 | 4 | 3 |

Seal 2 uses the same rows, each reached one pull sooner. Nothing else about it differs: more chances at the rare ones, as he put it.

### 2.5 The shoal: what stops a farmer
Each monarch has **6 bites a day**, at either seal, filled again at dawn.

You see it, so it needs no message. Ripple rings sit around the bobber: three at 5-6 bites left, two at 3-4, one at 1-2. After the last bite the water goes flat and the monarch puts the rod away. A cast on quiet water sits 4 s with no ripples and comes in. The rod never starts again by itself at dawn, so a player who walks away from the PC gets one day's fish and no more.

Day and night use the same 6 bites. At night the coins lie on the ground where Greed can take them, so fishing past the wall after dusk is a choice with teeth.

**Expected coins** (worked out from the table, and matched by 200,000 simulated days):

| | Seal 1 | Seal 2 |
|---|---|---|
| Ordinary haul, per pull | 0.75 | 0.75 |
| Ordinary haul, per minute | 3.75 | 3.75 |
| All six bites in one streak | **7.1 coins in 72 s** (5.9 a minute) | **8.1 coins in 72 s** (6.8 a minute) |
| The same: middle day / the low tenth / the high tenth | 6 / 3 / 12 | 6 / 3 / 15 |
| Six bites, streak broken every time | 4.5 | 4.5 |
| A Sunken Purse on a full day | 5.9%, about 1 day in 17 | 8.7%, about 1 day in 11 |
| Every bite of every day of an island | 128 coins | 146 coins |

Against income, at seal 1:

| How you fish | Coins a day | Island 1 | Island 3 | Island 5 |
|---|---|---|---|---|
| All six, every single day (the ceiling) | 7.1 | 51% | 31% | 25% |
| All six on one day in three, three casts on the others [guess] | 4.0 | 29% | 18% | 14% |
| Three casts a day | 2.4 | 18% | 11% | 8% |

At seal 2 the ceiling is 59 / 36 / 28%.

**What this says.**
- It is above a normal Copper (5-15%), in the range of Twin Rings' second seal and Moneylender's Favour. That is why it is a Gem.
- The ceiling costs 72 of the day's 165 light seconds, every day. For comparison, the merchant pays 7 for one click on islands 1-2 [web], and a harvested field pays 6.
- It is worth most when you are poor: after a raid, at landfall, in winter. It does not scale with the island, on purpose, so it fades as the realm grows.
- If it still feels rich in play, lower the bites first, never the bag. The bag is the story people tell.

### 2.6 A full purse
- Coins fall at your feet and you pick them up as the game does. `game::spawn` drops at most 12 at once, so a Sunken Purse falls as 12 and then 8, half a second later (`economy::queue` already bursts this way [built]).
- **A big catch waits for room.** If the purse holds more than 30 and has no stash room, the 8 stay as a tied bag on the bank until you have spent down to 30, you ride off more than 3 u, or dawn comes. Then they fall. So a jackpot does not pour itself back into the river.
- **The rod stops recasting at 40 coins** when there is no stash room. You can still cast by hand.

### 2.7 With the other writs

| Writ | What happens |
|---|---|
| Common Purse | overflow goes to the pool, so an angler can feed the crew's bag. Draw limits unchanged |
| Deep Pockets | overflow goes to your saddlebag, so fishing continues past 40 |
| Strongbox | stash coins from fish are armour like any other; the bites bound it |
| Pauper's Dawn | coins left on the ground are not in the purse, but they vanish in 2 minutes [web]. Its dusk check and 3 an island are unchanged |
| Granary | none; a fish is not a harvest |
| Goldsmith's Press | overflow can become gems, inside its cap |
| Winter Larder | none. Its "nets" are the game's own fishing spot (`PayableFishingRod._coinYield`). Its text could mislead a player who holds both |
| Grudge Ledger | coins hit out of you count as always |

### 2.8 Co-op
- **The host decides.** It keeps each angler's streak, bites, timer and dice, by player name (seat-keyed caps have a known hole, STATUS "Known bugs").
- **Messages**, on `MOD_RELIABLE` next to the crew kinds. Numbers are the next free ones when it is built, because Ragged Riders also needs some:

| Message | Direction | Body | When |
|---|---|---|---|
| `SIGNAL` (exists) | owner → host | empty | the press; the host checks holder, standing still, place and bites |
| `FISH_STOP` | owner → host | empty | the player moved or pressed again; stops at once on their own screen |
| `LINE` | host → all, and to a joiner | `seat`, `state` (out / catch / quiet / away / not fishing), `left_ms`, `catch`, `ripples` | each change: two or three small messages per cast |

- Each machine draws the rod, bobber and catch from `LINE`. The coins are the game's own, spawned by the host at that monarch's feet and synced as today. **No message carries a coin count from a client.**
- If the owner moves in the same instant as a pull, the host's word wins: the catch counts and falls where the host saw them.
- **Two fishing side by side:** each has their own bites, streak and dice. Coins on the ground are anyone's, as always. There is no bonus for sitting together, so nobody is asked to sit; the fun is watching a friend pull up the bag.
- **Leaving:** the rod goes away; bites used today stay with your name. Neither a rejoin nor a reload refills the shoal (saved with the camp's caps).

### 2.9 How it looks and sounds
All drawings are ours, 32 px a unit, point filtered, on whole pixels, in `palette.toml` colours. Nothing of the game's art goes into the repo.

| Piece | Drawing | Motion |
|---|---|---|
| Rod | 16×12 px, wood ramp, bent on the pull | 4 drawings at 10 Hz to cast, 3 to pull; on the steed's `riderAnchor`, as the chain gun |
| Line | 1 px wide, stepped, 1-2 px of sag (as the Lead Rein rope) | redrawn when the bobber moves |
| Bobber | 2×3 px, gem red over cream | 2 drawings at 4 Hz; dips 2 px on a bite |
| Ripples | flat rings, 5, 9 and 13 px wide | 3 drawings at 6 Hz |
| Ice hole | 14×4 px, iron ramp | still |
| Weed / Boot / Pike / Purse | 6×5, 7×7, 14×6, 11×10 px | rises along a 5-step arc at 15 Hz, then pours for 3 drawings. No rotation |
| Coins | the game's own | the game's own |

- Colours we do not have yet: a weed green and a water white, to be read from the game's grass and splash.
- **Reuse first:** the splash is the game's `Holder.splashMidPrefab`. The Pike may be the game's boat fish (`Boat.fishPrefab`), recoloured at runtime.
- **Sounds, all the game's:** `Droppable.splashSound` on the cast and the pull, the coin's own launch and landing sounds, the purse's upgrade sparkle for a Sunken Purse. `PayableFishingRod._fishBiteSound` on the bite, only where it is loaded.
- **Told apart at a glance:** weed hangs, the boot pours, the pike is long, the purse is fat and sparkles. Crewmates see it too.

### 2.10 What the game already has

| Piece | What it is [dump] | Verdict |
|---|---|---|
| `PayableFishingRod` | a fixed spot. Pay 1 to start, wait, then **pay again inside a reaction time**. A win rolls `_coinYield` and hangs a fish on a board (`FishTrophies`); enough wins give a steed. Then a cooldown | It is the minigame he does not want, at one place. **Different enough.** Do not call it. An achievement called Go Fish is listed under Call of Olympus ([listing](https://www.trueachievements.com/a451305/go-fish-achievement)); that it belongs to this spot is my inference. Do not use that name |
| `Fisher`, `Fish` | pikemen and ninjas take a fish as a job; finishing it spawns the coin on the host | Not used. Our lines never take their fish, so their income is untouched |
| `Boat.fishPrefab` | a fish spawned around the boat on a timer | possible sprite reuse |
| `River`, `Water` | the scenery stream (freezes) and the front water (does not check the season) | read only |

### 2.11 Hooks

| Need | State |
|---|---|
| Signal key and its order table; runs solo too | exists (`crew::tick` runs with no session). New: a `standing` fact, a Fish row, the held-back rear |
| Standing still | local: the monarch's own input is read (`input::own_dir_held_ms`). Host: it reads the others' positions |
| Coins at a place, in bursts | exists (`economy::queue`) |
| Splash and sounds | new calls on game objects found at runtime |
| Rider layer | exists in `content/layer.rs` for pack steeds; new for any monarch |
| `LINE`, `FISH_STOP` | new |
| Bites saved by name, per day | caps exist; by name is new |
| Card verb | new `verb = "angler"`, personal |

### 2.12 Abuse

| Try | Why it fails |
|---|---|
| Leave the PC running | one day's 6 bites, about 7 coins; the rod stays away after that |
| An autoclicker on the signal | a second press puts the rod away; 1 s cooldown; the same 6 bites |
| Cancel to re-roll | nothing is rolled before the pull |
| Rejoin or reload for new fish | bites are saved by name |
| A hacked client claims a purse | there is no message to claim it with |
| Eight players fishing all day | 7 each, with nobody building |

### 2.13 Live checks before building
1. The front water in each biome: its height, and whether it looks frozen in winter.
2. `splashMidPrefab` spawned by us: does it stay on one machine, and does it return to the pool?
3. A Greed hit, and a draft opening, in mid-cast.
4. Where 20 coins land around a monarch, and how many are lost.
5. Whether the rod layer fits every monarch and steed height.

---

## 3. Eight more

Coins are per player. "A day" is the average over an 18-day island. Each was checked against the TOMLs, the unbuilt co-op writs (#150-#170), the AUGMENTS ideas (Coin Comet #33, Herald's Gallop #35, Bounty Coin #44, Golden Stag #58, Stowaway Hen #60) and pass 2's parked list.

### 3.1 **Penny Sapling** (#172) *(weird)*

| | |
|---|---|
| id, tier, scope, Banner, seals | `penny_sapling`, Copper, personal, Sheaf, 2 |
| Text | "Drop a coin on bare grass and it takes root. Come back when it bears." |
| Rule | With no tree of yours standing, one coin you drop on open ground takes root after 2 s if nobody picked it up. No building, tree, payable or person within 2 u. It holds **2 coins at the first dawn, then 4, 7 and 10**, and stops. Ride through at a walk and they fall. Outside the outer wall the last step is **14**. Greed passing within 2 u at night strip it to a stump and keep the coins |
| Cap | one tree each (seal 2: two), 10 or 14 coins a tree |
| Why it is fun | Coins from trees, and this one you plant. Pick it early because you are broke, or leave it? Safe inside, or four more outside where the Greed walk? |
| When it matters | A bank you can see, for the day after a raid. It does not sail with you, so you harvest before the boat |
| Coins | 9 clear every 4 days: **2.3 a day, 16 / 10 / 8%** of income on islands 1 / 3 / 5. Always outside and never trampled: 3.3 a day, 23 / 14 / 11% |
| Common Purse, Deep Pockets | catch the overflow of a harvest |
| Strongbox | none |
| Pauper's Dawn | coins on a tree are not in the purse, so it can hide 14 (28 at seal 2). Pauper's Dawn pays at most 3 dawns an island, which bounds it |
| Granary | none; not a harvest |
| Hooks | **exist:** the owner's drop hook (`Player.TryDropCurrency`), drops at a place, the sidecar. **New:** the world marker (§4), a check for Greed near a spot |
| Cue | five drawings of ours, from a 5×6 px sprout to a 20×30 px tree, one brass dot per 2 coins; a stump when robbed |
| Risks | A coin dropped to hire or to bait someone: the 2 s wait and the empty ground keep those out |

### 3.2 **Magpie's Nest** (#173)

| | |
|---|---|
| id, tier, scope, Banner, seals | `magpies_nest`, Copper, kingdom, Sheaf, 1 |
| Text | "A magpie hoards in one tree of the woods. The longer you leave it, the richer the nest." |
| Rule | At dawn a bird crosses the sky and settles in one standing tree, within 30 u outside the outer wall. The nest holds `4 + island` a player, **2 more each dawn, up to `8 + 2·island`**. Fell that tree and it all falls there. A new nest comes 3 dawns later |
| Cap | one nest at a time |
| Why it is fun | A treasure hunt with your own woodcutters. Is it worth felling that tree now, or will that close the vagrant camp behind it? |
| When it matters | Early islands, when you are cutting anyway |
| Coins | felled on its second dawn, four an island: 28 / 36 / 44 coins, **1.6-2.4 a day, 11 / 9 / 8%** |
| Common Purse, Deep Pockets | catch the overflow |
| Strongbox, Pauper's Dawn, Granary | none |
| Twin Rings, Golden Grove | re-roll the tree's own coins, never the nest |
| Hooks | **exist:** `tree_felled` with its place, bursts. **New:** choosing a live `WorkableTree`, the world marker |
| Cue | a 10×5 px nest with 1 to 3 brass pixels in the crown of the tree; a 7×5 px bird, 2 drawings at 8 Hz, as the rook |
| Risks | Waiting is not free: each extra dawn delays the next nest. If no tree is in reach, no bird comes |

### 3.3 **Fallen Star** (#174)

| | |
|---|---|
| id, tier, scope, Banner, seals | `fallen_star`, Copper, kingdom, Bounty, 1 |
| Text | "Some nights a star falls beyond the walls. It will not be there at dawn." |
| Rule | Every third night, never under a blood moon, a streak crosses every screen toward the side it falls on. The star lies 10-25 u past the outer wall. The first monarch within 2 u cracks it: `4 + 2·island` a player, dropped there. At dawn it fades. Greed ignore the star, but not the coins |
| Cap | one a night, about 6 an island |
| Why it is fun | It asks you to open the gate at night. With a crew, one rides and one watches the wall |
| When it matters | After a raid took your coins, if you dare |
| Coins | half of them fetched [guess]: 18 / 30 / 42 coins, **1.0-2.3 a day, 7 / 7 / 8%**. All fetched: 14 / 15 / 16% |
| Common Purse, Deep Pockets | catch the overflow; no refill at night |
| Strongbox | its armour makes the ride safer |
| Pauper's Dawn | a purse full of star is not broke at dawn |
| Granary | none |
| Hooks | **exist:** night and blood moon facts, borders, bursts. **New:** the world marker, the streak |
| Cue | streak: 12×3 px, flash ramp, 6 steps at 15 Hz on whole pixels. Star: 7×7 px, 3 drawings at 8 Hz, lit like the game's fire |
| Risks | It must not fall at a portal's mouth: at least 8 u from any portal, else the other side, else no star that night |

### 3.4 **The Begging King** (#175) *(weird)*

| | |
|---|---|
| id, tier, scope, Banner, seals | `begging_king`, Copper, personal, Camp, 1 |
| Text | "Stand among your people with an empty purse, and they will see you right." |
| Rule | By day, inside the walls, after standing still 3 s with **5 coins or fewer** (bag, stash, and the banker's coins ÷ players): each subject who passes within 2 u tosses you a coin, once a day each. It ends when you move or hold 12 |
| Cap | `8 + island` coins a day, on 3 days an island |
| Why it is fun | The king with his hat out. You pick a busy spot, so the town you built decides how fast it comes |
| When it matters | Only when broke |
| Coins | at most 27 / 33 / 39 an island: **up to 1.5-2.2 a day, 11 / 8 / 8%**; nothing in a rich run |
| Common Purse | the broke check counts the pool ÷ players |
| Deep Pockets, Strongbox | the stash counts toward the 5 |
| Pauper's Dawn | pays first, at dawn, and lifts you over 5, so both rarely pay on one day |
| Granary | none |
| Hooks | **exist:** purse and bank reads. **New:** subjects near a spot, a coin tossed from a unit |
| Cue | the game's coin in an arc from each subject |
| Risks | Hand your coins to a friend, then beg: 3 days an island bounds it. The coins are new, not the subjects' own, so nobody loses their armour |

### 3.5 **Torn Map** (#176) *(co-op, weird)*

| | |
|---|---|
| id, tier, scope, Banner, seals | `torn_map`, Gem, kingdom, Kin + Bounty, 1, `multiplayer_only` |
| Text | "Two marks, one on each side of the realm. You see theirs. They see yours." |
| Rule | Every third dawn two X marks appear, one on each side of the castle, at most 40 u past the walls and clear of portals. **Half the crew sees only the left mark, half only the right.** Each mark needs a monarch standing on it who **cannot** see it. Both at once for 2 s, and both pits open. Gone at dusk |
| Cap | one map at a time, about 6 an island |
| Why it is fun | You have to talk: "left, left, stop, back a bit". It needs a screen each, which online play has and split screen never did |
| When it matters | Any day both can ride; best when one of you is broke |
| Coins | `8 + 2·island` for each monarch present, split between the two pits (two players on island 1: 10 in each). Two maps in three solved [guess]: 40 / 56 / 72 coins, **2.2-4.0 a day, 16 / 14 / 14%**. All solved: 24 / 20 / 21% |
| Solo, leave, crowd | **Alone:** you see both, and reaching one and then the other within 60 s opens them for half the coins. **Leave or join:** the halves are dealt again, the marks stay. **Crowd:** any two from opposite halves |
| Griefing | none. Nobody can take or block; another rider of the same half can stand in for an idle one |
| Common Purse, Deep Pockets | catch the overflow |
| Strongbox, Pauper's Dawn, Granary | none |
| Hooks | **exist:** the crew's positions on the host, bursts at a place, the Kin Banner. **New:** the world marker, **sent only to the seats that may see it** |
| Cue | a 9×7 px X of crossed strokes in dark wood on the road; on opening, the game's building dust and a 12×8 px pit |
| Risks | Friends who share a screen can skip the talking, which is fine. Without voice chat, a rider can point by riding there first |

### 3.6 **Beaters** (#177) *(co-op)*

| | |
|---|---|
| id, tier, scope, Banner, seals | `beaters`, Copper, kingdom, Kin + Yew, 2, `multiplayer_only` |
| Text | "Drive a deer between two crowns and it drops its purse and bolts." |
| Rule | By day, a live deer with a monarch within 5 u on **each** side drops its own purse (`Deer.numCoinsDropped`, 2 [C#]) plus 1 for each of the two monarchs. It runs on alive, and archers may still shoot it as always. Each deer once |
| Cap | 2 deer a day for each pair of monarchs, rounded up (seal 2: 3) |
| Why it is fun | Players already herd deer to their archers [web], and a deer's threat scanner looks for players [dump]. This turns herding into a pincer for two |
| When it matters | The first days of an island, when every coin counts |
| Coins | 4 a deer, so 2 each. One deer a day [guess]: **2 a day, 14 / 9 / 7%**. At the cap: 4 a day, 29 / 18 / 14% |
| Solo, leave, crowd | **Alone:** a deer pinned between you and your outer wall, within 5 u of both, drops 2. **Leave:** nothing held. **Crowd:** any two |
| Griefing | none |
| Common Purse, Deep Pockets | catch the overflow |
| Strongbox, Pauper's Dawn, Granary | none |
| Fat Game | raises the deer's purse here too. The cap holds it |
| Hooks | **exist:** crew positions, drops at a place. **New:** a deer sweep on the host four times a second, and a note of which deer paid |
| Cue | the coins pop from the deer; a 3×7 px "!" over it while one side is closed |
| Risks | The game has a deer state that follows a player. Each deer pays once, so that is a style, not a farm |

### 3.7 **King's Derby** (#178) *(co-op)*

| | |
|---|---|
| id, tier, scope, Banner, seals | `kings_derby`, Copper, kingdom, Kin, 1, `multiplayer_only` |
| Text | "Two crowns, one gallop to the wall and back. The town pays to watch." |
| Rule | By day, two monarchs within 4 u of the castle signal within 2 s of each other. Three beats, then go: touch the farther outer wall and come back. The stake is 1 coin for every 4 subjects inside the walls, **at least 6 and at most 14**: two thirds to the winner, the rest to the other if they finish within 30 s |
| Cap | one race every 2 days |
| Why it is fun | Steeds, stamina and Saddle writs become a bet between friends |
| When it matters | A spare minute, or to settle an argument |
| Coins | stakes of 6 / 10 / 14 [guess], nine races an island: 27 / 45 / 63 each on average, **1.5-3.5 a day, 11 / 11 / 12%** |
| Solo, leave, crowd | **Alone:** against the clock, for half the stake. **Leave:** the other wins. **Crowd:** up to four may join; the stake does not grow |
| Griefing | none; the loser is paid too |
| Common Purse, Deep Pockets | catch the overflow |
| Strongbox, Pauper's Dawn, Granary | none |
| Hooks | **exist:** the signal, positions, borders. **New:** the paired signal (co-op doc K24), a race clock, a count of subjects inside the walls |
| Cue | a 9×14 px pennant at the wall in each rider's colour |
| Risks | Two very different steeds make it one-sided. The loser's third softens that |

### 3.8 **What the River Took** (#179)

| | |
|---|---|
| id, tier, scope, Banner, seals | `river_took`, Copper, personal, Saddle, 1 |
| Text | "The river gives back what your purse spilled. Somewhere along the bank, at dawn." |
| Rule | Coins that overflow your bag into the water are counted. At dawn they lie in one drift chest on the bank, within 30 u of the walls, until dusk. Coins knocked out by Greed do **not** count: that is the Grudge Ledger's work |
| Cap | 12 a day, and never more than was lost |
| Why it is fun | A walk along the water, and the river stops feeling like a tax |
| When it matters | The morning after a rich day, above all if a raid came between |
| Coins | **makes none.** It returns 0 to 12 a day, so it has no income share |
| Common Purse, Deep Pockets | they catch first. Beside a big stash it is nearly dead, so offer it only to a monarch without one |
| Strongbox, Granary | none |
| Pauper's Dawn | coins in the chest are not in the purse; its 3 dawns an island bound it |
| Hooks | **exist:** the fall hook (`Player.CoinFellFromBag`), on the owner's machine. **New:** telling whether a fallen coin went into the water, a count to the host, the world marker |
| Cue | a 12×8 px chest with weed on the lid and a 2-drawing lap of water |
| Risks | The only card here that relies on an owner's count. The host must cap it by what its own copy of that wallet lost |

---

## 4. One piece of work that unlocks five cards

**The world marker.** A thing of ours at a place: `id, kind, x, stage, ends_at, seats that may see it`. The host keeps it in the sidecar, sends it to the seats allowed, and checks whether a monarch is near enough to take it. Penny Sapling, Magpie's Nest, Fallen Star, Torn Map and What the River Took are each a marker with different rules. One message (`MARK`, the next free kind), one sweep, one drawing path.

Build it with the first of them. The others then cost their rule and their art.

---

## 5. Ranked

Fun and work run 1 to 5. The order is fun against work; co-op breaks ties.

| Rank | Card | Co-op | Fun | Work | The work, named | Income, islands 1 / 3 / 5 |
|---|---|---|---|---|---|---|
| 1 | **Royal Angler** #171 | together, not required | 5 | 4 | cast state on the host, two messages, the rear change, a rod layer, the drawings of §2.9 | 29 / 18 / 14%; ceiling 51 / 31 / 25% |
| 2 | **Torn Map** #176 | **yes** | 5 | 3 | world marker shown per seat, pair check | 16 / 14 / 14% |
| 3 | **Penny Sapling** #172 | no | 5 | 3 | drop rule, growth at dawn, trampling, 6 drawings | 16 / 10 / 8% |
| 4 | **Beaters** #177 | **yes** | 4 | 2 | a deer sweep; almost no art | 14 / 9 / 7% |
| 5 | **Fallen Star** #174 | helps | 4 | 2 | one marker and a streak | 7 / 7 / 8% |
| 6 | **Magpie's Nest** #173 | helps | 4 | 3 | choosing a tree, a marker, a bird | 11 / 9 / 8% |
| 7 | **The Begging King** #175 | no | 4 | 3 | subjects near a spot, a tossed coin | up to 11 / 8 / 8% |
| 8 | **King's Derby** #178 | **yes** | 4 | 4 | paired signal, race state, pennants | 11 / 11 / 12% |
| 9 | **What the River Took** #179 | no | 2 | 3 | owner's count to the host, a marker | makes none |

### First batch
1. **Royal Angler**, what he asked for.
2. **Torn Map**, the co-op card of the batch. It brings the world marker.
3. **Penny Sapling**, coins from a tree you planted. Uses the marker.
4. **Beaters**, the cheapest co-op card here.
5. **Fallen Star**, the night card. Uses the marker.

Two need a crew, three work alone.

**Next:** Magpie's Nest and The Begging King, then King's Derby once another card needs the paired signal. Leave What the River Took unless overflow turns out to annoy players without a saddlebag.

**All five held at once**, at the typical figures, add about 82% to income on island 1 and 51% on island 5. That is a lot, though it takes five picks (two Gems, three Coppers) and all of them cost daylight or danger. Check it on real runs. The knobs, in order: Angler's bites, every third dawn to every fourth for the Map, the Sapling's last step.

---

## 6. For the builder
- **Numbers:** #171-#179. Check that no other branch took them first.
- **Pool:** the batch moves the launch count and the Banner counts, so `LIVE_POOL` and the `summarize` check change with it.
- **Writ gems:** none of these makes a gem, so the cap of 4 is untouched.
- **Tests for §2.4,** in a pure module: every row sums to 100; the ordinary split is the same at every streak; a full day's expected coins are 7.125 at seal 1 and 8.1325 at seal 2; a seventh bite never comes.
- **Order of overflow stays:** stash or pool, then Press, then the ground or the river.

## 7. Open for Stephen
Each runs on the recommendation unless he says otherwise.
1. **May a pull come up as weed (3 in 10)?** [Yes: it makes the pull worth watching. If every pull must pay a coin, drop to 5 bites a day.]
2. **Gem or Copper for fishing?** [Gem, for its ceiling. As a Copper it would turn up more often, and 4 bites a day would suit it.]
