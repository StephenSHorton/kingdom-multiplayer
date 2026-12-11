# Augment-draft mechanics (research for an original Kingdom Two Crowns draft mod)

Scope: genre mechanics only. Sources are listed at the end. This file gives no card designs and no mod name: those come later and must be our own.

Originality rule (from Stephen's brief): take the genre's mechanics (draft 1 of N, rarity tiers, rerolls, synergies, stacking), never Riot's mode name, augment names, card text, art, tier names or exact numbers. Section 8 lists what is Riot-specific so we can steer clear of it.

---

## 1. Reference systems at a glance

| System | When a draft happens | Choices | Rarity | Reroll / skip | Synergy | Cap |
|---|---|---|---|---|---|---|
| ARAM Mayhem (LoL, 2025-26) | Match start, then at fixed level milestones. The screen opens only when the player is at the shop (dead or in base) | 3 | 3 tiers. One tier is rolled per screen and is the same for every player | Each offered card can be rerolled once (same tier). A special variant rerolls one tier up | "Sets": cards are tagged, and holding 2/3/4 of a set gives a bonus. A "headliner" match-wide rule is announced at start | About 4-5 cards a match. No duplicates in a match |
| LoL Arena | Some buy rounds give an augment pick instead of gold | 3 | 3 tiers | Limited rerolls. Some cards add rerolls | Item-and-card interplay | A handful per match |
| TFT augments | 3 fixed points across the match | 3 | 3 tiers. All three offers share one tier. Odds tables decide the tier sequence for the match | Reroll each card once | Traits | 3 per game |
| Hades (boons) | Each room's reward is shown on the door, so you pick your path by reward | 3 (sometimes fewer) | Common, Rare, Epic, Heroic, plus Legendary and Duo as gated tiers | Limited currency rerolls (unlocked meta-progress). "Pom" levels up an owned boon | Each god has an identity. Duo boons need one prerequisite from each of 2 gods. Legendaries need specific prerequisites | Slot boons (attack, special, cast, dash, call) replace each other: one per slot |
| Hades Chaos | Optional side gate, costs HP | 3 | n/a | n/a | Curse first (lasts N encounters), then a big permanent blessing | n/a |
| Vampire Survivors | Every level-up (constant cadence) | 3, with a luck-scaled chance of a 4th | Weighted by item rarity | Limited Reroll, Skip, Banish charges | Evolutions need max-level weapon + a specific passive, then a chest after a time gate | 6 weapons + 6 passives |
| Slay the Spire | After every combat | 3 cards (+ skip) | Common/Uncommon/Rare. Pity: the rare chance rises after each non-rare and resets when a rare shows. Elites raise odds | Skip is always allowed. Removal at shops/events thins the deck | Archetypes emerge from card text, no explicit sets | Deck has no cap, but bloat dilutes it (self-balancing) |
| Balatro (jokers) | Shop between rounds | 2 shop slots + packs | Common/Uncommon/Rare by weight, Legendary only via a special card | Paid reroll whose price climbs within a shop and resets next shop | Multiplicative scoring, so order and combos matter | 5 joker slots. Selling frees a slot |

---

## 2. When drafts happen (pacing)

Patterns seen:
- **Opening pick at time zero** (Mayhem, Hades' first boon). It sets identity before anything happens and is the highest-excitement moment. Nearly every system front-loads one.
- **Milestone picks** (Mayhem levels, TFT stages): few, spaced, so each one matters. 3-5 picks a match is the band for matches lasting under an hour.
- **Constant picks** (Vampire Survivors per level, StS per fight): many small picks. They work only when cards are small increments and a slot cap exists.
- **Picks gated by a safe moment** (Mayhem only offers at the shop, Balatro between rounds): you never choose mid-fight. The pick waits for a lull and queues if several are owed.
- **Bonus picks as rewards for side objectives** (Mayhem's collect-4 headliner grants an extra pick, Hades' optional Chaos gate).

What this means for Kingdom (mechanics only):
- Kingdom has natural lulls: **dawn**. Night is the fight, day is the build. Offer drafts at dawn, never during night or a blood moon.
- Milestones Kingdom already has: surviving N nights, surviving a **blood moon**, **season turn** (winter is the squeeze), **destroying a Greed portal**, **reaching a new island**, **unlocking a statue or hermit with gems**. Pick 2-3 of these as draft triggers so a run gets roughly one pick per island-phase and does not flood.
- An opening pick when the monarch lands (island 1 day 1, and maybe each new island) mirrors the "set identity at time zero" pattern.
- Owed picks queue: if a player is far from the kingdom or night has fallen, hold the screen until the next dawn.
- Optional side objectives grant bonus picks (for example a risky one: venture to a portal at night, or carry a gem through a blood moon).

## 3. Number of choices

- **3 is the genre default** (Mayhem, Arena, TFT, Hades, StS, VS). It is a common game-design convention and safe to use.
- Variation comes from modifiers, not the base: VS luck adds a 4th card, rerolls expand the effective pool. Mayhem's "reroll each card once" gives up to 6 seen per screen.
- **Always allow a fallback**: StS skip, VS skip. Kingdom equivalent: skip for coins or a gem, so a dead hand is never forced.

## 4. Rarity tiers and odds

Patterns:
- **Tier per screen, not per card** (Mayhem, TFT): every card on a screen shares one tier, so the screen itself feels like an event ("it's a top-tier screen!"). In Mayhem the tier is rolled per screen and is the same for all players, so the whole team reacts together.
- **Tier per card by weight** (StS, Balatro, VS): mixed screens with occasional rare spikes.
- **Guardrails on bad luck**: Mayhem forbids two low-tier screens in a row at the start. StS uses a pity counter (the rare chance climbs each time a rare fails to show). TFT draws tier sequences from a hand-made table instead of independent rolls, so no game is all-low.
- **Gated tiers** (Hades Legendary/Duo, Balatro Legendary): the top tier is unlocked by prerequisites, not by luck alone. That makes it a reward for building toward something.
- Typical weights in public systems: low tier about 70%, mid about 25%, high about 5% (Balatro jokers). Treat these as a starting shape, not numbers to copy.

For Kingdom:
- Use our own 3-4 tier names drawn from Kingdom's world (for example coin metals or gem cuts, decided at card-design time). Do NOT use Silver/Gold/Prismatic as a trio.
- A per-screen tier with a sequence table (no all-low runs) plus a pity counter fits co-op best: the whole crew sees the tier and reacts together.
- A gated top tier: offered only when the kingdom meets a condition (statue activated, hermit housed, portal destroyed). It ties the draft to Kingdom's own progression.

## 5. Rerolls and skips

Patterns:
- **Per-card reroll, limited** (Mayhem, TFT: each offered card can be swapped once). It is cheap to understand and keeps agency without endless fishing.
- **Pooled reroll charges** (VS, Hades): a resource the player spends across the run, sometimes earned or unlocked.
- **Paid reroll with a rising price** (Balatro: the price climbs within a shop and resets next shop). It ties rerolls to the economy.
- **Upgrade-reroll** (Mayhem variant: reroll into the next tier up, at the cost of the other cards' rerolls). It turns a reroll into a gamble.
- **Banish** (VS): removes a card from the pool for the rest of the run, which lets players steer toward a build.

Kingdom fit: coins are the economy, so paid rerolls belong there (pay coins at a statue/shrine-like object, the price climbs per reroll that dawn). Gems are scarce: spend one gem to upgrade a reroll a tier or to banish. That is our own twist on the economy and maps cleanly onto Kingdom's coin/gem split.

## 6. Synergy, set bonuses and stacking

Patterns:
- **Tagged sets with thresholds** (Mayhem sets at 2/3/4, TFT traits): each card shows its tag(s), and collecting more of one tag unlocks extra effects. It makes later picks pull toward a plan.
- **Identity pools** (Hades gods): each source has a theme (one god = slow, one = crit), so a run gets a flavour.
- **Prerequisite combos** (Hades Duo/Legendary, VS evolutions): a rare card appears only once you own its ingredients. Players hunt for it, and it is the biggest "aha" moment in these games.
- **Stacking**: (a) no duplicates (Mayhem) keeps variety; (b) level-ups of an owned card (Hades Pom, VS levels) let players deepen instead of widen; (c) a slot cap (VS 6+6, Balatro 5, Hades one-per-slot) forces trade-offs.
- **Conditional / quest cards** (Mayhem quest augments): a card gives a task, and finishing it grants a bigger reward later. It creates mid-run goals.

Kingdom fit: Kingdom already has strong tag candidates, its unit and building families (archer, builder, farmer, knight, pike, vagrant/recruitment, wall/tower, coin/economy, steed, boat/sea, night/blood moon). The game's own `Statue.Deity` enum (Archer, Worker, Knight, Farmer, Time, Pike, Javelin) is a ready-made tag list that players already understand. Duo-style combo cards = two tags held across the crew or by one player. Quest cards map onto Kingdom goals (destroy a portal, survive a blood moon without losing a wall, house a hermit).

## 7. Team vs individual picks

- **Mayhem**: each player picks for themselves. All players see the same tier on a screen. A few cards interact with allies. Match-wide "headliner" rules apply to everyone.
- **Arena**: individual picks inside 2-player teams, with duo synergy emerging from pairing.
- **Most single-player roguelites**: individual only.

Kingdom co-op (N players, host-authoritative, every player steers a monarch, shared kingdom):
- Most of the kingdom is shared (units, walls, coins in the bank), but monarchs, steeds and wallets are personal. So split cards into **personal** (my monarch/steed/wallet/the units I recruit) and **kingdom** (everyone benefits).
- Options for the shared deck: (a) each player drafts personal cards and the crew votes on one kingdom card per screen; (b) a rotating "crown pick" where one player picks the kingdom card each draft; (c) everyone drafts personal only, with kingdom effects scaled per player. (a) gives the most table talk.
- Cards that reward spreading out across the map or helping another player (play-together cards) are the multiplayer twist single-player roguelites lack.
- Rules.rs already scales waves by player count. More cards from more players means more power, so draft power also needs scaling (fewer picks per player at high N, or stronger nights).

## 8. Keeping combos from going degenerate

Patterns found:
- **No duplicates per match** (Mayhem) and **one-per-slot** (Hades) stop infinite stacking of one effect.
- **Slot caps** (VS, Balatro).
- **Exclusion lists**: cards that cancel or break each other are never offered together; prerequisites gate the strongest.
- **Readability rules** (Riot's dev blog): persistent always-on effects were removed because 10 champions made fights unreadable; auto-cast effects were made rarer and bigger. Kingdom lesson: with N players and an army on screen, prefer effects that trigger on events (dawn, wall hit, coin pickup) over constant auras, and give each trigger a clear visual or sound.
- **Trade-off cards** (Hades Chaos: a curse first, then a blessing). The cost is visible and opt-in.
- **Scaling the enemy**, not just the player (Balatro blinds, VS spawn curves): Kingdom already scales Greed waves; draft power must feed into that.
- **Economic damping**: Balatro's rising reroll price. Kingdom's coins are the core loop, so any coin-generating card must be checked against runaway income (coin cards should give one-off or capped amounts, or trade coins for something else).
- **Caps on unit counts**: Kingdom's own unit limits (homes, archer slots) should hold. Cards that bypass them need hard caps.

## 9. What makes a pick feel exciting

- **Build-defining power** over small stat bumps (Riot's stated goal for Mayhem: effects far bigger than normal power spikes, new playstyles). A draft of "+5% speed" cards is boring. Every tier needs cards that change how you play.
- **Rule-bending cards** (the "that's not allowed!" feeling): a unit does something it normally can't, a building behaves differently, the night does something new.
- **Visible chase goals**: set thresholds and combo prerequisites shown on the card, so you know what you're aiming for.
- **Shared reveal moments**: a whole-team tier roll, or an announced match-wide rule at the start (Mayhem's headliner). For Kingdom: a "this realm's omen" rule rolled per run or per island.
- **Risk/reward choices** (Hades Chaos, Balatro's sell/buy tension).
- **Pity and guardrails** so no run feels cheated.
- **Fast decisions**: 3 cards, short text, a tier colour. Long reading kills pacing; in Kingdom the day is short.
- **Visible payoff in the world**: the card's effect should show on screen (Kingdom is wordless; the base game explains almost nothing in text, so card effects must read through icons and in-world change).

## 10. Kingdom's own precedents (in-game "pick a blessing" systems already there)

- **Statues** (`Statue.cs`, `Statue.Deity`: Archer, Worker, Knight, Farmer, Time, Pike, Javelin; `DeityStatus`: GemLocked, CoinLocked, Activated). Unlock with gems, activate with coins, then a lasting buff for a unit family. This is the closest native analogue: a permanent, tagged blessing bought with the game's two currencies. A draft could be presented at a statue-like object.
- **Hermits** (`Hermit.cs`, `HermitType`: Horse, Horn, Ballista, Baker, Knight, Persephone, Fire, Demolisher; `HermitPosition` GemLocked/CoinLocked/Roaming/PickedUp/Stolen/Passenger). Gem unlock, coin pay, carried to a building to upgrade it, travels by boat. A "card you carry and plant" precedent: a physical card in the world.
- **Steeds** with special abilities (personal, per player in our co-op). A natural personal-card category.
- **Gem chests, merchant, Greed portals, blood moons, seasons, islands, boat, CarryForward** (`CampaignSaveData.carryForward`, units/coins/gems that sail with you): hooks for when drafts trigger and what persists between islands.
- Other DLC statue classes in the dump (`AnubisStatue` with a blessing coroutine, `TimeStatue`, `MtOlympusStatue`, `BunnyStatue`, `MasonShrine`) show the game already has a "pay, get a blessing" pattern in several flavours.
- Design lesson: Kingdom players already accept "pay gems/coins at a monument, get a family-wide buff". A draft mod can live inside that language (offers appear at a monument at dawn) instead of a floating menu, which also fits the wordless style.

## 11. Riot-specific: do NOT copy

- Names: "ARAM", "Mayhem", "Arena", "augment" as our player-facing term (it is generic, but Riot's word for this; pick our own), "Headliner", "Hacked Reroll", "Golden Reroll", "Stat Anvil", "Prismatic", any set names or augment names (for example the snowball/King Me/Fetch family named in the dev blog), "Cappa Juice", any champion names.
- Tier trio Silver / Gold / Prismatic and their colours as a trio.
- Exact cadence: picks at start + levels 7/11/15 (and the extra at 18), "4 slots + a 5th special slot".
- Exact rule set: "each of 3 offers rerollable once, giving up to 6", "upgrade-reroll reverts the other two to normal", "first two screens can't both be low tier", "set bonuses at exactly 2/3/4". We can use the general mechanics (per-card reroll, tier upgrade gamble, anti-streak guard, tag thresholds), but should choose our own numbers and structure.
- Any card text, effect wording or exact effect (for example: gold rain from a dance floor, timed bees/honey, collectibles that grant a pick, heal relics turned into tea).
- Art, icons, UI layout of the offer screen.

Generic and safe (shared across the whole genre, pre-dating Riot): 3-card draft, skip, rarity tiers with weights, pity timers, limited rerolls, banish, tag/trait thresholds, prerequisite combos, curse-then-blessing trades, slot caps, no-duplicate rule.

## 12. Takeaways for our design pass

1. Draft at dawn, at Kingdom milestones (blood moon survived, portal destroyed, new island, gem unlock). Opening pick on landing. Never mid-night. Queue owed picks.
2. 3 cards + skip. Our own tier names; per-screen tier from a sequence table + a pity counter; gated top tier tied to Kingdom progression.
3. Rerolls cost coins with a rising price per dawn; gems buy a tier-up gamble or a banish.
4. Tags from Kingdom's unit/building families (the game's own Deity list); threshold bonuses; two-tag combo cards; quest cards with Kingdom goals.
5. Personal vs kingdom cards; a crew vote or rotating crown pick for kingdom cards; cards that reward cooperation.
6. Anti-degenerate: no duplicates, slot cap, exclusion list, capped coin generation, Greed scaling with draft power, event-triggered effects over auras.
7. Excitement: rule-bending effects, visible chase goals, shared reveals (a per-run omen rule), risk/reward curses, readable in-world payoff.
8. Present offers at a monument, in Kingdom's wordless style. Card faces, tier colours and icons follow the repo art rule (CLAUDE.md: game pixel scale, palette, pixel font, reuse game UI parts first).

---

## Sources

- [League of Legends Wiki: ARAM: Mayhem](https://wiki.leagueoflegends.com/en-us/ARAM:_Mayhem?oldid=4091688) (page under active editing; numbers vary by patch)
- [Riot dev blog: Bringing Mayhem to ARAM](https://www.leagueoflegends.com/en-au/news/dev/dev-bringing-mayhem-to-aram/)
- [Riot support: ARAM Mayhem game mode](https://support.riotgames.com/en-us/league-of-legends/events/league-of-legends-aram-mayhem-game-mode)
- [esports.gg: ARAM Mayhem augment sets explained](https://esports.gg/news/league-of-legends/aram-mayhem-augment-sets-explained) (search summary only; the page refused direct fetch)
- [Mobalytics: Augments in Arena mode](https://mobalytics.gg/lol/guides/augments-in-arena-mode)
- [LoL Fandom wiki: Augment (Teamfight Tactics)](https://leagueoflegends.fandom.com/wiki/Augment_(Teamfight_Tactics))
- [Magic Game World: Kingdom Two Crowns statues](https://www.magicgameworld.com/kingdom-two-crowns-statues/), [hermits](https://magicgameworld.com/kingdom-two-crowns-hermits)
- Hades, Vampire Survivors, Slay the Spire and Balatro mechanics: from general knowledge of those games (well documented on their wikis); not re-fetched for this note, so treat exact weights as approximate.
- Kingdom class/enum names: our dump, `dump/cpp2il-diffable-cs/DiffableCs/Assembly-CSharp/Statue.cs`, `Hermit.cs`, `AnubisStatue.cs`, `MasonShrine.cs`; research/WORLD-STATE.md.
