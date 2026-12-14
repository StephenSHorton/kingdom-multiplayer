# Coinfall co-op writs: cards that need a crew

Status: design, 2026-12-13, with an adversarial critique pass (§9, §10). Nothing here is built. It is not committed; the builder commits it with the first wave of work.

Stephen, after reading pass 2: "'Common Purse (co-op): the whole crew's bags become one shared pool.' this is the best card. I'd LOVE love LOVE to see more co-op cards."

Inputs:
- [AUGMENTS.md](AUGMENTS.md): pool rules, scopes, seals, guards, and co-op sync in §5.4. The crew writs #47-#55 and #65 already exist and are reviewed here in §4.
- [COINFALL-PASS-2.md](COINFALL-PASS-2.md), committed (b50a97e) and built for V1-V7 (its §12 build record) [critique K2]:
  - verbs V1-V9 (`top_up`, the stash, `purse_robbed`, vagrant carry);
  - **as built** (§12 there): no new net messages; top-ups go through PAY from the host's synced wallet read; the stash is **per machine** (no `STASH` message); the hit hook reads the purse around the game's hit handler on the host, by seat. **Parked:** Common Purse #142 (needs an owner→host `STASH` message and a host pool), Ragged Riders and vagrant carry (V8), promote (V9);
  - Common Purse #142;
  - the economy rules: no flat coins outside the scarce windows, top-ups at most 40, a writ gem cap of 4 per player per island, kingdom caps ÷N.
- The engine as it is: `multiplayer_only` (card.rs, filtered in `engine.rs` when `players() == 1`), `exclusive_group`, at most 2 Banners per writ, `draft_rule` (`free_rerolls`, `screen_size` as a static switch), `open_screen` (Crown screens only, fires **once** after the pick on a later event).
- [N-PLAYER.md](N-PLAYER.md): host authority, P2-class monarchs, puppets, the any-crown loss rule (§4.1), all players aboard to sail, a camera per machine.
- [ECOSYSTEM.md](ECOSYSTEM.md) §2.5: the sync-safety rule and `MOD_RELIABLE`.
- `crates/kmp-loader/src/coinfall/net.rs`: today's kinds are `STATE` 1, `OFFER` 2, `ACT` 3, `CONFIRM` 4 and `PAY` 5. Bodies other than STATE and OFFER are capped at 1 KB. Pass 2 designed `TOPUP`, `STASH`, `RIDERS` and `RIDER_LOST` but built none of them (TOPUP became PAY), so new kinds start at 6 (§5.1).
- The dump, read for names only (no code copied): `Crown.owningPlayer`, `Crown.heldByFoe`, `Crown.AssignDroppedCrown`, `Player.LoseCrown(force, destroyImmediately, knockedByPlayer)`, `Player.PickupCrown(crown, updateOwner)`, `Player.AttemptCrownCollect`, `Player.ForceCrownState(crownInPossession, updateWallet)`, `Player.PayWithCrown`.
- Web research, in §1.

Labels as in pass 2: **[web]** community sources, unverified. **[C#]** a dump initializer. **[guess]** my estimate. **[live]** a value read in a running game.

---

## 1. How people actually play Two Crowns together (research)

I read these sources:
- the Kingdom wiki's Co-op and Crown pages, through the fandom API (`api.php?action=parse`);
- two Steam discussion threads (a third, the official FAQ thread, had nothing on co-op);
- search-result summaries of reviews.

No Reddit thread on co-op habits turned up in search. The Game Revolution co-op critique returned 403, and the fandom pages refuse a plain fetch, so I read both only through the API or through search snippets.

| What players do or say | Source | What it means for cards |
|---|---|---|
| **Split left and right.** "twice as much territory can be explored in a day if one person goes left and the other heads to the right." | [wiki Co-op, Reception](https://kingdomthegame.fandom.com/wiki/Co-op) | Reward splitting up as well as huddling: Two Flanks, Keep and Road, Survey Both Shores. |
| **Throw coins to each other.** "if one player is short on building a guard tower or wall, it's easy to throw some change their way." A search-result summary of Wikipedia says the same (both players can share coins by throwing them at each other). | [wiki Co-op](https://kingdomthegame.fandom.com/wiki/Co-op); Wikipedia (search-result summary only, page not opened) | The core co-op verb. Online play has a camera per machine (N-PLAYER §4.4), so players are often far apart and throwing does not reach. Rook Post, Common Purse and Even Keel make the hand-off work at a distance. |
| **One explores, one stays in.** A review, as summarised by search, says splitting the screen and the royal duties between two makes it easier for both. | [Push Square review](https://pushsquare.com/reviews/ps4/kingdom_two_crowns) (search-result summary, not verbatim) | Role cards: Steward's Exchequer, Keep and Road, Warden's Rota. |
| **Crown rescue is the co-op signature.** In vanilla a lost crown does not end the game while the partner keeps theirs. The partner reforges a crown "for eight coins". A crownless monarch "can't build nor craft", is ignored by the Greed, and can "still gather gold coins or gems and hand them off". | [wiki Co-op](https://kingdomthegame.fandom.com/wiki/Co-op), [wiki Crown](https://kingdomthegame.fandom.com/wiki/Crown) | **Crownkit removed this:** any lost crown ends the reign (N-PLAYER §4.1, DECISIONS 12-12 item 12). The best-known co-op moment of the base game is a card waiting to be made (Spare Gold), within the canceller limit (§2.6). |
| A developer: "while I'm crownless I can't really do anything; I can just collect money and give it to you … So we need to stick together." | Liam O'Neill, Gamereactor interview, quoted on the [wiki Co-op page](https://kingdomthegame.fandom.com/wiki/Co-op) | Being near each other is the native co-op value. A crownless monarch as an untouchable courier is a real vanilla role; One Crown Between Us builds a run around it. |
| **Crownless monarchs as weapons:** "crownless kings very effective against greed hordes … completely ignored by enemies", "unless they have any coins in their bag". | [wiki Co-op, Reception](https://kingdomthegame.fandom.com/wiki/Co-op) | One Crown Between Us leans into this. |
| A player who wants crown remaking in solo: "Since the co-op lets you remake crowns why is that not in single player?" | [Steam thread](https://steamcommunity.com/app/701160/discussions/0/2806204040001493247/?ctp=3) | Rescue cards are wanted. Run Them Down also works solo. |
| **Griefing.** Raw Fury has no random matchmaking: "we strongly believe it would lead to griefing in the community." | [wiki Co-op](https://kingdomthegame.fandom.com/wiki/Co-op) | No card may let one player cost another their coins or crown without consent (§2.5). |
| **Co-op complaints are about bugs and the boat:** after a leaper took a crown in split-screen, one player got coin spam, and "the boat leaves without us". | [Steam thread](https://steamcommunity.com/app/701160/discussions/0/592886010360108783) | Crown-state changes and boat moments are fragile. Every crown card has a live check (§6). |
| **The critique:** per a search summary, a critic argues a second player removes the lonely-ruler experience, which they see as the game's emotional core; Nintendo Life, per a summary, finds co-op more relaxing. | [Game Revolution](https://www.gamerevolution.com/originals/472959-kingdom-two-crowns-co-op) (403, summary only), [Nintendo Life](https://www.nintendolife.com/reviews/switch-eshop/kingdom_two_crowns) (summary only) | Co-op cards should make players **need** each other, not just share the load. That is the line between Common Purse and a plain stat. |
| The two wiki pages disagree on whether a crownless monarch can pick up coins: Co-op says it can gather them, Crown says it is "unable to pick up coins". | both wiki pages | Live check 3 (§6) decides One Crown Between Us and Spare Gold. |

---

## 2. Principles

### 2.1 A co-op writ makes players coordinate or care
A co-op writ pays only when at least two monarchs do something together, or when one monarch acts for another. Each card should raise a question the crew did not have before:
- Who keeps the castle tonight?
- Do we ride together, or split?
- Do I send my coins now, or keep them as armour?
- Do I swear to you?

A stat that is merely bigger in co-op is not a co-op card.

### 2.2 Sensible at one player, and when the crew shrinks
- **Offer filter:** every card here except the three marked "solo too" carries `multiplayer_only = true`. The engine already has this flag and already refuses such a card when `players() == 1` (`engine.rs` offerable check) [critique K3]. No new GateCond is needed. A `players>=2` gate would also be wrong here: `Gate.any` is an OR, so on a card that has another gate (Answer the Horn's "Hue and Cry held") it would open on either condition.
  - No standing writ is added (AUGMENTS §2.5: standing writs may not be multiplayer-only), and the standing supply is untouched.
- **When the crew shrinks to one mid-run:** held writs stay held (nothing retires, AUGMENTS §2.5). Each card states a **solo fallback**, so the Tithe never bills a dead card. Kin is no longer offered.
- **When a crewmate leaves:**
  - unless a card says otherwise, the leaver's effects stop at once, and every condition is re-read from the remaining crew at the next sweep (VC1, 4 Hz); a card that drops to one monarch uses its solo fallback;
  - their bonds, their share of any pool and their roles go to the bench with their hand (AUGMENTS §5.4);
  - a role passes on at once by the card's own rule;
  - nothing a leaver held in flight (a rook, a carried crown, riders) is lost to the crew; each card says where it goes.
- **When a crewmate joins or comes back** [critique K16]:
  - a **returning** player (same kmp name) gets their bench back: their bond (if the partner is present and has not sworn to someone else), their Common Purse share (paid back into the pool, not into their purse), and nothing else; roles (Steward, Warden, rein, crown wearer) are never benched, because they pass on at once when the holder leaves;
  - a **new** joiner holds no bond, no role and no pool share. They add their 15 to the Common Purse capacity and no coins;
  - under One Crown Between Us a joiner arrives **crownless** (host `ForceCrownState(false, …)` once they are caught up), since the game would give them a crown and the card says one crown;
  - every count (`max(2, ⌈N/3⌉)`, ÷N caps) is re-read at the next sweep, so a join never retro-fails a latched condition.

### 2.3 Two to eight and beyond: scale sanely
- **"Any two", never "all":**
  - a condition counts as met with 2 monarchs, or with `max(2, ⌈N/3⌉)` where a crowd would make 2 trivial;
  - no card needs every monarch, so one idle player at 8 blocks nothing;
  - the old #54 and #65 ("every monarch") are reworked in §4.
- **One bonus per monarch:**
  - pair effects count at most one partner (or the printed max, e.g. Herd Instinct counts 2);
  - with 28 pairs at N = 8, nothing multiplies;
  - the sweep is O(N²) over at most 12 monarchs, which is trivial.
- **Caps:**
  - kingdom coin caps are ÷N rounded up (AUGMENTS §2.5);
  - transfers between purses create no coins and need no cap beyond anti-drain;
  - the gem cap of 4 per player per island holds.

### 2.4 Host authority and what syncs
- **Who owns what** (N-PLAYER, AUGMENTS §5.4, pass 2):
  - the host owns units, vagrants, walls, portals, pools, roles, bonds and the crown rule;
  - the owner owns its own purse, stash, steed fields and hits;
  - positions are the owner's and are relayed, so the host has every monarch's x from its Pk objects.
- **What the host decides from:** every co-op condition is decided by the host from its relayed copies (the crew sweep, VC1). The host tells owners what to apply.
- **Owner-local shortcut:** an owner may decide alone only where it reads relayed state on its own machine (puppet position, puppet stamina) and changes only its own monarch, as in Herd Instinct and Relay Stirrup. That costs no message.
- **Latency slack:** distances are ≥ 2 u and timing windows ≥ 0.4 s, so relay jitter (≤ 10 Hz positions) does not decide outcomes.
- **What the host already has** (pass 2 as built): every monarch's wallet count (the game syncs it; V2's top-ups read it on the host), and every hit through the damage hook that reads the purse around the game's hit handler by seat. The hit hook has **never run for a client's monarch in co-op** (STATUS pass-2 "Open"), so live check 10 decides whether `ALARM` needs a `HIT` message from the owner or none [critique K17].
- **Messages:** new messages ride `MOD_RELIABLE`, mod id `coinfall`, from kind 6 on (§5.1). Each body stays under 1 KB. Crew state (bonds, roles, reins, crown wearer) goes in one small `CREW` message on change and on every join, not in STATE.

### 2.5 No griefing vectors
- **Consent for anything that touches a crewmate:** an effect that moves a crewmate, takes their coins or uses their steed fires only on a two-sided act.
  - The general form is the **oath** (§2.7): one monarch offers, the other accepts.
  - Kingdom writs get consent from the crew vote, which already costs a coin and goes to the turn-holder on a tie.
- **A crewmate's crown is never at risk because of you.** No card moves a hit, a debt or crownlessness onto a crewmate's crown.
- **Pools can't be drained by one player:** every shared pool has a per-monarch daily draw limit beyond what that monarch put in.
- **Every link breaks from either side** (reins, bonds, roles) with one wordless act.
- **No leaving to dodge:** a player who leaves while a card holds their crown open (Run Them Down, Catch the Crown) ends the reign as a loss would. This turns a real disconnect in those few seconds into a loss for everyone; it is the price of closing the dodge (Open for Stephen, S4) [critique K12].

### 2.6 Pass-2 rules stay
- No flat coins outside the scarce windows.
- Top-ups at most 40.
- The gem cap holds, and Loud ≤ 3.
- No card shrinks waves or touches portal spawning.
- Stealers are never scaled (AUGMENTS §2.7).
- **Crown-loss cancellers:** AUGMENTS §7 Q4 asks Stephen whether a writ may soften the any-crown loss and recommends "allowed, at most one per run, never in the launch set". Stephen has not answered it (no DECISIONS entry), so this doc follows the recommendation and asks again (§10 S1). Every card that softens the any-crown loss joins one exclusion group, `crown_saver`:
  - Stand Together #50;
  - Catch the Crown;
  - Run Them Down (it slows the thief, so it softens the loss);
  - Spare Gold;
  - One Crown Between Us.

  At most one of these is held per reign, and all are `set = "later"`. Open question for the builder: Strongbox (pass 2 #139) also "changes the loss condition"; should it join the group? (§10 S5)

### 2.7 Two new scopes and the oath
| Scope | Screen | Holder of the copy | Seals | Tithe |
|---|---|---|---|---|
| **Crew (Cw)** | the crew screen (vote) | the kingdom | as any kingdom writ | kingdom weight, counted once |

Cw is K scope plus `multiplayer_only` and the Kin Banner; it adds no engine rule. A Cw writ's owner-side fields (steed stamina, speed) are applied by each game to its own monarch, as for any kingdom writ (AUGMENTS §5.4), so Herd Instinct stays Cw [critique K19]. One Crown Between Us is All.
| **Bond (B)** | personal screens | the picker, as a personal writ; it acts on the picker and one sworn partner | the picker's own | the picker's personal weight under the 1.5× carry guard; the partner books nothing |

**The oath (bonds).**
- **Swearing:** done in the draft overlay, which can be reopened any time by day (AUGMENTS §4.1). A holder of any Bond writ picks **Swear** in the overlay's action row; it targets the nearest crewmate within 4 u. That crewmate's badge shows a small crown-and-thread sigil, and they accept by holding pay in their own overlay within 10 s (`OATH {to}` / `OATH_OK {from}`, client→host). It is done through the overlay, not by a rear, because the rear already carries Changeling, the crown pass, Lead Rein and the castle roles (§2.8).
  - The pair is sworn for all of the holder's Bond writs: one partner per holder.
  - A monarch can be the partner of at most 2 holders.
  - The partner needs no writ of their own.
- **Breaking:** either one picks **Break oath** in the overlay (one-sided, no consent needed), or either one leaves.
- **Leave and return:** the bond goes to the bench under both kmp names. It returns when both are present again and the holder has not sworn to someone else.
- **Unsworn:** a Bond writ gives its **solo fallback** while unsworn, so an unsworn Bond is never dead.
- **Save and sync:** sidecar per slot `bond = <partner kmp name>`; the `CREW` message carries bonds.
- **Cue:** while a pair is sworn and both are on screen, a 1-game-pixel thread links them.
  - It is drawn in the holder's palette colour (the vote-pip colour, AUGMENTS §4.1), stepped on whole pixels, from steed saddle to steed saddle.
  - It is shown only within 24 u; past that it shows as a 3×3 knot on each monarch's off-screen marker.
  - It sags by 1-2 px in two frames as the distance changes. No anti-aliasing.

### 2.8 One button, many meanings: the signal (was "the rear") [critique K1]
**The draft's premise was wrong.** In the dump, `Player.Rear(bool force)` has three callers: `Player.TryToGallop` (on the branch after `Steed.get_IsTired` returns true, per the ISIL), `GlideMovementSteedAbility.Activate` and `TriggerRearing.OnTriggerEnter2D`. So a steed rears when you ask a **tired** steed to gallop, or from a glide ability or a level trigger. A fresh steed cannot rear on demand, and vanilla has no free "do something" button. Live check 0 confirms this. If the rear stayed the gesture:
- the gesture would only exist when the steed is exhausted;
- Herd Instinct and Hue and Cry (which stop the drain) would take it away;
- a tired steed refusing a gallop next to the castle or a crewmate would claim the Steward or hitch a rein by accident.

**The fix: the signal.** It is a mod-owned input in Coinfall's existing `Player.UpdateActionState` hook, like `reopen_key`:
- **Binding:** `[coinfall] signal_key`, default Q on the keyboard; the pad binding is to be picked when the overlay's pad map is checked (R3 is taken by reopen).
- **What the owner does:**
  - plays its monarch's rear through `Player.Rear(true)`, so every screen sees the steed rear by the game's own rear CRPC, art and sound, with no new animation;
  - sends `SIGNAL {}` (owner→host, a few bytes).
- **What the host does:** resolves the context from `SIGNAL` with this table, never from rear edges, so a vanilla tired rear never counts.
- **Cooldown:** 1 s per monarch.
- **Wording:** in every card rule below, "rear" means the signal. That fixes Answer the Horn, Steward's Exchequer and Warden's Rota, which could not trigger on a fresh steed [critique K18].

The signal is the only wordless "do something" a monarch has that spends nothing. Several cards read it, so each context is fixed and they never overlap:

| Context | What a rear means | Card |
|---|---|---|
| An `ALARM` is open, and you are not the victim | answer the horn (has priority over everything below for 3 s) | Answer the Horn |
| You were hit in the last 3 s, and Answer the Horn is in its solo fallback | ride home to the castle | Answer the Horn (solo) |
| A crewmate rears within 1 s, both within 2 u, one wears the shared crown | pass the crown | One Crown Between Us |
| A sworn partner rears within 0.6 s, partners **more than 12 u** apart | swap places | Changeling Crowns |
| You are a rein leader | shake off your followers | Lead Rein |
| Within 4 u of a payable that another monarch paid in full in the last 4 s | bless the build (the Raise the Roof fallback, K9) | Raise the Roof |
| Within 4 u of `castle_x`, by day, earlier than the last 30 s before dusk | claim the Steward | Steward's Exchequer |
| Within 4 u of `castle_x`, in the last 30 s before dusk | claim the watch | Warden's Rota |
| Within 3 u of an archer tower inside the walls (seal 2: or a wall), more than 4 u from `castle_x` | open the rook; drops then load it (#150) | Rook Post |
| Directly behind a walking crewmate (≤ 2 u, same facing) | hitch to their rein | Lead Rein |
| Past the outermost wall, no crewmate within 12 u, Changeling's fallback unused today | moved to the castle | Changeling Crowns (unsworn) |
| Outside the walls, no crewmate within 12 u | your steed walks itself home | Lead Rein (solo) |

The host resolves each `SIGNAL` with this table top to bottom and uses it once. **Paired signals come before position rows** [critique K24], so a keeper standing at the castle with Steward's Exchequer held can still swap with a Changeling partner: the card's stated use. A signal that could start a pair (its monarch holds One Crown Between Us or Changeling Crowns and an eligible partner exists) waits up to 1 s for its partner's before the position rows are tried. Within 4 u of the castle a lone signal is always the Steward or the watch, so a rein cannot be hitched at the castle gate. The paired windows (0.6 s, 1 s) are measured between the two `SIGNAL`s arriving at the host, so a gap between two clients' RTT shifts them. They are guesses until **live check 0**, which now reads:
- whether `Player.Rear(true)` rears a fresh, walking or galloping steed;
- how long it holds the monarch still (`rearingDuration`, and Proud Rearing lengthens it);
- the spread of `SIGNAL` arrival times across two clients doing a counted "three, two, one".

### 2.9 A co-op Banner: **Kin** (argued)
**The case for it:**
- Pass 2 put Common Purse in Saddle. Twenty co-op cards spread over the six Banners would bend their thresholds: Saddle Raised would come from "ride together" cards a solo player never sees.
- A Banner of its own gives the crew a build identity: "we went Kin".
- It gives a Raised and a Full bonus that only means something with a crew.

**The case against:**
- A seventh Banner thins the pull weights.
- It has no standing writs, because no standing writ may be crew-gated.

So: Kin is `multiplayer_only` as a whole, and some of its writs are **bridges** (Kin+Saddle, Kin+Bastion, Kin+Bounty, Kin+Sheaf, Kin+Yew, Kin+Camp), so they still feed the old Banners.

**Fewer Saddle bridges** [critique K5]. The draft bridged 10 of its writs to Saddle (Common Purse, Rook Post, Hue and Cry, Herd Instinct, Relay Stirrup, Lead Rein, Answer the Horn, Changeling, plus Kin's Raised bonus on stamina). That bent Saddle's thresholds by crew-only cards, which is the problem Kin was made to solve. Now:
- Saddle keeps only Common Purse (pass 2 put it there) and Hue and Cry;
- Rook Post becomes Kin+Sheaf;
- Herd Instinct, Relay Stirrup, Lead Rein, Answer the Horn and Changeling are pure Kin;
- Survey Both Shores is pure Kin with the `meta` tag. "Meta" is a tag, not a Banner (`card.rs` has six Banners).

**Engine work Kin needs:**
- a seventh `Banner` variant and its `default_axes`;
- Raised and Full in the threshold code;
- the tracker pip.

It is not "no engine rule".

| | Kin |
|---|---|
| Raised (3) | All Kin distances ×1.25, and every monarch gets Herd Instinct's first step (stamina ×0.9 within 8 u of a crewmate). |
| Full (5) | **Shoulder to shoulder:** the first Greed hit each night on each monarch with a crewmate within 6 u costs no coins. This holds only while that purse is not empty; an empty purse still loses the crown, so this is not a canceller. |
| Rank (per 6 Might) | Archers, knights and pikemen within 10 u of **two or more** monarchs deal +0.05 damage (soft axis, uncapped). Saddle ranks give +0.05 near one monarch. |
| Real cap and overflow | With one monarch present, a step that needs a crewmate goes to the Crown's Edge. |
| `threat_tags` | `monarch`, so the director weights Dusk Runners up (DIFFICULTY §3.4-3.5). They spawn late from the far side and go for dropped coins and wall-side purses there, never a monarch. The side is seeded, not chosen by where players stand (DIFFICULTY "no hunting the weak"). So the answer to a crew that huddles is a raid on whatever it left lying on the far wall. It does not follow the crew [critique K23]. |
| Standing supply | Unchanged. Kin has no standing writs, and its Might comes from sealed Kin writs. |
| Threshold count | Kingdom Kin writs plus the largest personal Kin count (AUGMENTS §2.5). |

Pip on the card: two crown sprites, 6×6 each, cut from `crowns_1` at runtime and offset by 3 px, in palette gold. No new drawing is needed.

---

## 3. The cards

New numbers start at **150** (pass 2 used 137-149). The Code column names the verbs from §5.

### 3.1 Economy

#### #142 Common Purse (pass 2; amended here)
- **id:** `shared_saddlebags`
- **Tier / scope / Banner:** Gem, All. Pass 2 put it in Saddle; it moves to **Saddle+Kin**, `multiplayer_only`.
- **Text:** "The crew's saddlebags are one."
- **Kept from pass 2:**
  - one pool of the summed stash capacity plus 15 per monarch;
  - overflow from any purse fills it;
  - refill feeds the emptiest purse first;
  - the pool lives on the host (C15);
  - purse checks count pool ÷ present monarchs.
- **Amendments:**
  1. **Anti-drain.** Each monarch draws at most `15 + 5·island` a day from the pool beyond what they put in that day. The host keeps `deposits[slot]` and `draws[slot]` per day. A player who buys everything in sight cannot empty the crew's bag.
  2. **Leave.** The leaver's share is `max(0, deposits − draws)` over the island, capped at pool ÷ present. It goes to the bench with the stash; the rest stays in the pool.
  3. **Solo fallback** (crew shrinks to one): +15 stash, as pass 2 says.
  4. **Night seal:** as for the stash (C2), there is no refill from dusk to dawn.
  5. **Batched refills** [critique K14]: the host pays each purse that is at 30 or less in **one** `PAY` of `min(35 − purse, draw room)`, not one PAY per coin every 0.3 s. The host reads the purse from the synced wallet (as V2's top-ups do). At 8 players, per-coin PAYs would be about 25 messages a second.
  6. **Precedence:** the pool replaces the holder's own stash, so Deep Pockets seals add to the pool capacity. Strongbox armour still spends only the holder's own deposits (pass 2 C7). Goldsmith's Press and Golden Thread take only what overflows the pool.
  7. **Joiners:** see §2.2.
  8. **The owner's mirror.** The built stash hooks decide on the owner, synchronously:
     - the `CoinFellFromBag` catch needs to know there is pool room;
     - Strongbox armour needs the holder's own deposit balance at the moment of the hit;
     - the HUD sack needs the pool count.

     So the host sends each owner its view, `POOL {count, cap, room, own_balance}`, on every change (debounced 0.5 s). The owner catches against `room` and decrements its mirror at once, as pass 2 C14 does for riders. When two owners overfill inside one round trip, the host takes what fits and answers the excess with a `PAY` back to the purse it came from; if that purse is full too, the coins drop at that monarch's feet. A coin or two can go round once; none is minted or lost.
  9. **The HUD sack sprite** is parked in pass 2 (`ui.rs`), so the cue below is new work too.
- **Cue:** the HUD sack (V4) gets a 2-px rope tie in the crew's colours, one pixel per monarch, up to 8.
- **Code:** V4, plus the piece pass 2 parked: an owner→host `STASH` message (overflow counts up, debounced) and the host-side pool with the per-slot ledgers. The stash is per machine today, so this is new work, not bookkeeping.

#### #150 Rook Post
- **id:** `rook_post`
- **Tier / scope / Banner:** Gem, P, Kin+Sheaf, seals 2 (was Kin+Saddle, K5).
- **Text:** "Send coins to a crewmate anywhere on the island by rook."
- **Rules:**
  - **Sending:** rear within 3 u of an archer tower inside the walls (seal 2: of any wall too) and a rook lands on your steed's head for 4 s. Every coin you **drop** in that time (the vanilla drop, `Player.TryDropCurrency`; hold-pay with no payable in reach) goes into the rook instead of onto the ground: an owner pre-hook on the drop. Up to **10 a send** (seal 2: 15). The rook leaves when the 4 s run out or it is full. The vanilla drop stays the loading gesture, so the hand-off players already do becomes the trigger.
  - **Recipient:** your sworn partner if you have one, else the nearest crewmate in the direction you face, else the nearest crewmate.
  - **Flight:** the rook flies at 14 u/s [guess] and pays on arrival straight into the purse (`PAY`; overflow goes to the stash).
  - **At night:** a rook flying outside the walls is taken by Greed 1 time in 4 and its coins are lost (seal 2: never inside the walls). You decide whether to post armour to a friend in the dark.
  - **Limits:** 1 send per 8 s, at most 40 coins sent a day. Away from a perch, a drop is a normal drop.
  - **Pauper's Dawn:** rooking your purse away at dusk to wake "broke" is already bounded by pass 2 C1, which reads the purse at dusk and at dawn and caps the card at 3-4 an island. Rook Post adds no new hole.
- **Solo / leave / crowd:**
  - **Solo:** the rook carries up to 10 coins a day into your own stash (a deposit from anywhere inside the walls), or drops them at the castle if you have no stash.
  - **Leave:** a rook in flight to a leaver turns back and pays the sender.
  - **Crowd:** per-sender limits; anyone may receive.
- **Hooks:** VC4 (`SEND` owner→host, `FLIGHT` host→all, `PAY` host→recipient).
- **Griefing:** none. You only ever give.
- **Cue:** the rook is a recolour of the game's crow or bird critter if one exists (live find), else a 7×5 px black bird. It has 2 wing frames at the game's critter frame rate and a 1-px coin glint under it while loaded. It flies a stepped path on whole pixels. The coin count shows in the counter's 3×5 digits over the rook while loading.
- **Code:** VC4.

#### #151 Raise the Roof
- **id:** `raise_the_roof`
- **Tier / scope / Banner:** Copper, Cw, Kin+Bastion, seals 2.
- **Text:** "A build two crowns pay for together rises at once."
- **Rules:**
  - **Trigger:** two different monarchs each put at least 1 coin into the **same payable** within 4 s of each other.
  - **Trigger fallback** [critique K9]: `Payable.interactingPlayer` is a single reference, so the game may let only one monarch pay into a payable at a time (live check 8). If so, the trigger becomes this: a payable is paid in full while a second crowned monarch within 4 u of it sends a signal within 4 s. "I pay, you bless it" is still two people at one scaffold.
  - **Effect:** when it completes, its construction is done at once (no builder walk or hammer time). If it is a wall, that wall instance gets `bonusHitPointsMultiplier` +0.2 (reapplied OnEnable; inside the writ wall cap of +60%).
  - **Limits:** 3 co-funded builds a day (seal 2: 5), whatever N. This is time, not coins, and it lands exactly in the dusk scramble.
- **Solo / leave / crowd:**
  - **Solo:** the first build you pay for in the last 40 s before dusk counts as co-funded, once a day.
  - **Leave:** nothing held.
  - **Crowd:** needs 2 payers; more payers add nothing.
- **Hooks:**
  - VC5 `pay_watch` (payer slot per payable, which `nplayer.rs` `h_recvpay` already resolves for clients; the **host's own** monarch pays locally and never goes through `RecvPay`, so VC5 also needs a host-local hook on the pay path, e.g. `Payable.TransactionStarted`);
  - the instant-finish path is a live find (the scaffold's work component, read live). Fallback: builders' work ×3 on that site.
- **Griefing:** none.
- **Cue:** while the 4 s window is open, the paying monarchs' crown pips (6×6 `crowns_1`, palette-recoloured per player) hover over the scaffold in a row. On completion the game's own build sparkle plays.
- **Code:** VC5.

#### #152 Even Keel
- **id:** `even_keel`
- **Tier / scope / Banner:** Copper, Cw, Kin+Sheaf.
- **Text:** "At every landfall and first snow, the crew's purses even out."
- **Rules:**
  - **When:** at `land` (V1) and `season_winter`, the two scarce windows where one monarch is often broke while another is full. The order against that window's top-ups (Landfall Purse on `land`; Winter Stores, which as built pays on a winter `day_start`) does not matter [critique K6]: a top-up fills to N, which is convex, so evening purses out never makes the top-ups pay more.
  - **How:** the host reads every present monarch's purse (the synced wallet, as V2's top-ups do, plus the stash from the owner's STASH once that exists) and takes the mean `m`. No read message is needed. Each monarch over `m` is asked to give `min(bag − m, 20)` (`LEVY` → `LEVIED`, which reports what was really taken). That total goes by `PAY` to those under `m`, poorest first.
  - **The one passive card:** Even Keel asks nothing of the players, which fails §2.1. It stays as cheap crew-screen filler because it pays exactly in the scarce windows and mints nothing.
  - **No-op:** nothing happens if every purse is within 5 of `m`.
  - **Coins:** none are created.
- **Solo / leave / crowd:**
  - **Solo:** at landfall, `top_up to 12`.
  - **Leave:** nothing held.
  - **Crowd:** 20 per giver bounds it at any N.
- **Consent:** it is a kingdom writ the crew voted for. A rich player who disagrees can spend before landfall.
- **Cue:** coins visibly hop from givers to receivers within 8 u: the game's coin sprite in a 3-frame arc on whole pixels, one coin drawn per 5 moved. Receivers farther away get the purse's upgrade sparkle.
- **Code:** VC4.

#### #153 Steward's Exchequer
- **id:** `stewards_exchequer`
- **Tier / scope / Banner:** Gem, Cw, Kin+Sheaf. Solo too.
- **Text:** "Whoever keeps the castle collects the realm's taxes from afar."
- **Rules:**
  - **Becoming Steward:** by day, rear within 4 u of `castle_x`.
  - **Losing it:** another monarch rears there, you ride past the outermost wall, or you leave.
  - **Collection:** while the Steward is inside the walls, at dawn and at dusk every unit inside the walls that carries coins (the wallet behind `Wallet.TryToPayTaxes`: archers' hunted coins, farmers) pays them to the Steward from any distance. Coins go by `PAY` into the Steward's purse, overflow to the stash.
  - **Everyone else:** other monarchs still collect the vanilla way when they pass.
  - **Coins:** none are created. The card is logistics: the explorer never has to ride a tax loop, and the keeper is fed.
- **Solo / leave / crowd:**
  - **Solo:** you are the Steward when you rear at the castle. It is useful solo, so it carries no players gate.
  - **Crowd:** one Steward.
- **Hooks:**
  - VC1 (rear at the castle, inside the walls);
  - VC12 `tax_route`: the host reads each unit's wallet, `RemoveCurrency` on the unit, and `PAY`s the Steward. Live check: how vanilla tax payment reaches a monarch (AUGMENTS #35 marks it I).
- **Griefing:** taking the role needs only a rear at the castle, so two players can trade it back and forth. Rate-limit it to one change per 20 s.
- **Cue:** a 5×5 px key glyph in palette iron over the Steward's crown. At each collection, a 1-frame coin glint over each paying unit.
- **Code:** VC1, VC12.

#### #168 Mirror Masonry *(weird)*
- **id:** `mirror_masonry`
- **Tier / scope / Banner:** Gem, Cw, Kin+Bastion, seals 2.
- **Text:** "Walls raised together on either side of the castle share their wounds."
- **Rules:**
  - **Twinning:** two wall payables of the same level, at mirrored distance from `castle_x` (±4 u) on opposite sides, completed within 10 s of each other by **different** payers become **twins**.
  - **Shared damage:** every hit on one twin passes **a third** of its damage to the other twin; the struck wall keeps the rest, rounded up [critique K8]. The draft split hits in half. Under a one-sided assault (most nights) that made the struck wall last twice as long: in effect +100% HP, past the +60% writ wall cap that every other wall card respects. A third gives the struck side +50%. The share also books against the `wall_bonus_hp` cap group, so with Mortared Stone and its kind already near +60% it shrinks to what the group leaves. A one-sided assault still wears both walls down together, and that is the picture the card is about.
  - **Breaking:** if either twin falls or is upgraded (an upgrade makes a new wall level, so the pair is no longer the same level), the twinning breaks. Upgrading both within 10 s twins them again.
  - **Limits:** 2 twin pairs an island (seal 2: 3). Twins are saved in the sidecar by position and level.
- **Solo / leave / crowd:**
  - **Solo:** one payer may twin by finishing both within 25 s (a ride across the castle).
  - **Crowd:** any two payers.
- **Hooks:**
  - VC5 (payer and completion);
  - VC13 `wall_share`: host pre-hook on `Damageable.ReceiveDamage` filtered to twinned walls. It applies half to the twin through the same method, with a re-entry guard so the twin's half is not split again.
- **Cue:** a 5×3 px sigil of two interlocked rings in palette stone grey at each twin's base. On a shared hit both sigils flash one frame in palette red.
- **Code:** VC5, VC13.

#### #169 Golden Thread *(weird)*
- **id:** `golden_thread`
- **Tier / scope / Banner:** Gem, B, Kin+Camp.
- **Text:** "Coins that spill from your full purse roll along the ground to your sworn crewmate, hiring any wanderer they pass."
- **Rules:**
  - **What rolls:** coins that would fall from a full purse are despawned on the owner (V4's pre-hook). The owner sends `SEND {to: partner, coins, roll: true}` (the draft named no owner→host message for this) [critique K7]. The host spawns them at the owner's feet as **rolling coins**: 6 u/s along the ground toward the partner, re-aimed every 0.25 s.
  - **Precedence for overflow** (one owner-side chain): the stash, or the Common Purse pool, takes coins first; then Goldsmith's Press (12 → 1 gem, up to its island cap); then Golden Thread; then the ground, where Sheaf Full keeps them out of the river. With a big stash Golden Thread rolls little until the bag ladder is full. That is the right order: it is the summer-surplus card.
  - **Raiders:** a rolling coin outside the walls at night is exactly what Pilferers and Dusk Runners hunt (DIFFICULTY). That is the gamble: don't let your purse overflow at night.
  - **Who can take them:** anyone or anything that touches a rolling coin takes it the vanilla way.
    - A vagrant is recruited by it, which is the joke and the point.
    - At night a Greed steals it.
    - Over water it sinks.
  - **Limits:** at most 12 rolling at once per pair; extra overflow waits in a queue.
- **Solo / leave / crowd:**
  - **Unsworn or solo:** spilled coins roll toward the castle instead.
  - **Leave:** rolling coins re-aim at the castle.
- **Hooks:**
  - V4 (overflow pre-hook);
  - VC14 `rolling_coin`: a host-spawned pool coin with its velocity driven each tick. It is synced through the game's soft-sim velocity, as ECOSYSTEM §2.5 notes for pool spawns. Live check 7.
- **Cue:** the game's own coin spin frames, plus a 1-px dust speck every 4th frame behind each rolling coin.
- **Code:** V4, VC14.

### 3.2 Defence

#### #154 Hue and Cry
- **id:** `hue_and_cry`
- **Tier / scope / Banner:** Copper, Cw, Kin+Saddle, seals 2.
- **Text:** "When a crown is struck, every other steed runs to help."
- **Rules:**
  - **Alarm:** when a monarch loses coins to a Greed hit, the owner sends `HIT`, and the host broadcasts `ALARM {victim, x}`.
  - **Answering:** for **10 s** (seal 2: 15 s), every other monarch whose steed moves toward the victim gets walk and run speed ×1.25 (seal 2: ×1.4) and no stamina drain.
  - **Marker:** the victim's off-screen marker flashes on every screen.
  - **Limits:** one alarm per victim per 20 s, and **for the whole crew, a new alarm opens only 8 s after the last one closed** [critique K13]. The gap is counted from the alarm's end, not its start, because a limit shorter than the 10-15 s alarm would still allow full uptime. That caps uptime at 10 of every 18 s (15 of 23 at seal 2). Without the crew limit, 8 monarchs taking hits in turn at night keep an alarm open almost all the time. The speed and no-drain would be always on, and every screen would flash without pause.
  - **Screens:** each screen flashes only the **nearest** open alarm's marker, not all of them.
- **Solo / leave / crowd:**
  - **Solo:** when you are hit, your steed gets the same boost while it runs toward the castle.
  - **Crowd:** with several alarms, each monarch answers the nearest.
  - **Leave:** the victim's alarm closes; boosts end.
- **Hooks:** VC3 (rides pass 2's built V7 hook on `Player.OnReceiveDamageHandler`, which reads the purse on the host by seat; if live check 10 shows it fires for a client's monarch there, `ALARM` needs no `HIT` message); owner-side steed fields in a window, as Fleet Hooves.
- **Cue:** a 3×7 px "!" in palette blood-moon red over the victim's crown for 2 frames on and 2 off. The victim's off-screen marker swaps to its red palette for the same frames (offscreen mod).
- **Code:** VC3.

#### #155 Back to Back
- **id:** `back_to_back`
- **Tier / scope / Banner:** Gem, B, Kin+Bastion.
- **Text:** "Sworn crowns standing together at night split every blow."
- **Rules:**
  - **When:** while the sworn pair are within 4 u at night.
  - **Split:** a Greed hit on either takes `ceil(L/2)` coins from the one hit and `floor(L/2)` from the partner, dropped at the partner's feet the vanilla way. `L` is what vanilla would have taken.
  - **Partner floor:** the partner's share is taken only down to **6 coins** in their purse (bag plus stash); below that the one hit pays the rest. The split can never leave the partner one hit away from losing their crown.
  - **Who decides, in order** [critique K10]:
    1. The victim's machine cuts its own drop to `ceil(L/2)` at once, in the hit pre-hook.
    2. The host reads the partner's synced purse and `LEVY`s `min(floor(L/2), purse − 6)` with `drop: true`.
    3. If `LEVIED` comes back short (coins moved in flight), the host `LEVY`s the shortfall from the **victim**, also dropped at their feet.

    The victim pays the shortfall about one round trip late, never the partner. Two hits inside one round trip can over-protect by a coin or two. Accept that, as pass 2 C14 does for riders.
  - **Live check 10 first:** which machine's hit handler takes a client monarch's coins. Pass 2's ledger reads the purse on the host, but Strongbox's armour works only for the local monarch. The cut in step 1 has to run where the coins actually leave.
  - **The crown:** the partner's crown is never at risk from the split. An empty purse on the one hit still loses that crown; the card shares coins, not crowns, so it is not a canceller.
- **Solo / leave / crowd:**
  - **Unsworn or solo:** hits at night take 1 coin fewer (at least 1).
  - **Crowd:** pair only.
- **Hooks:**
  - VC3 (`HIT` with the split amount);
  - VC4 `LEVY` on the partner, who drops the coins (`Wallet.DropCurrency`) so they can be picked up again.
  - The cut to the victim's own drop needs a new pre-hook on the hit path. The draft pointed at Ragged Riders' pre-hook, but V8 is parked and no drop-reducing hook exists yet. Pass 2's built hit hook (Strongbox armour, the ledger) is the place to add it.
- **Consent:** the oath.
- **Cue:** the oath thread turns palette red for 4 frames on each shared hit.
- **Code:** VC2, VC3, VC4.

#### #156 Two-Crown Siege (replaces #47 Sworn Errand)
- **id:** `two_crown_siege`
- **Tier / scope / Banner:** Gem, Cw, Kin+Bounty.
- **Text:** "Bring two crowns to a portal and it cracks faster; break it together and the crew drafts a Crown."
- **Rules:**
  - **Siege:** while `max(2, ⌈N/3⌉)` monarchs are within 15 u of a portal, knights' `_portalDamage` is ×1.5. This is a window on the field, inside the portal damage cap group ×3.0.
  - **Reward:** when that portal crumbles with the same count within 20 u, the crew gets a bonus Crown screen with gates waived, once per island.
- **Solo / leave / crowd:**
  - **Solo:** you within 15 u counts; the Crown screen comes once per island, as #47 did.
  - **Crowd:** the ⌈N/3⌉ count keeps it from being trivial at 8.
  - **Leave:** N is re-read at the next sweep.
- **Hooks:** VC1 (portal proximity), `portal_crumble` (exists), `open_screen`. **Engine work** [critique K21]: today `open_screen` on a later event must be `once = true` and fires once after the pick (`card.rs` validator), so "once per island" needs a repeating bonus screen with a per-island cap (`cap_per = "island"` on the action).
- **Cue:** while the siege counts, the counted monarchs' crown pips hover in a row over the portal, the same pips as Raise the Roof.
- **Code:** VC1.

#### #48 Warden's Rota (rework of Night Watch, number kept)
- **id:** `night_watch`
- **Tier / scope / Banner:** Gem, Cw, Kin+Yew.
- **Text:** "Whoever rings the castle at dusk keeps the watch."
- **Rules:**
  - **Claiming the watch:** the Warden is the first monarch to rear within 4 u of the castle in the last 30 s before dusk. If nobody claims it, it rotates as #48 did.
  - **Effect:** archers within 15 u of the Warden get `perfectArrowProbability` +0.2 (0.6 cap).
  - **Reward:** if no wall fell, the Warden gets **+1 free reroll** at the next draft. This replaces #48's 3 dawn coins, a flat reward pass 2 rules out.
- **Solo:** you are the Warden when you are inside the walls at dusk.
- **Leave:** a Warden who leaves passes the watch to the monarch nearest the castle at once.
- **Hooks:** VC1, VC11.
- **Cue:** a 3×5 px palette-gold torch flame over the Warden's crown, 3 frames at the game's fire rate.
- **Code:** VC1, VC11.

#### #49 Two Flanks (kept, re-bannered Kin+Yew)
- Now built on VC1. Rules unchanged.

#### #54 Muster Bell (rework to "k of N")
- **id:** `muster_bell`
- **Rule:** at dusk, if `max(2, ⌈N/2⌉)` monarchs are within the castle radius, knights and archers get the 40 s attack-cooldown buff. "Every crown" would let one idle player at 8 block it.
- **Solo:** you at the castle.

### 3.3 Mobility and steeds

#### #157 Herd Instinct
- **id:** `herd_instinct`
- **Tier / scope / Banner:** Copper, Cw (each game applies it to its own monarch), Kin (was Kin+Saddle, K5), seals 3. The weakest card here on §2.1: a proximity stat. It stays as cheap crew-screen filler.
- **Text:** "Steeds that ride together tire slower."
- **Rules:**
  - **Effect:** each monarch's walk and run stamina ×0.85 for every crewmate within 8 u, counting at most 2 (×0.72). Each seal adds ×0.95 more, inside the steed stamina cap group (×0.25).
  - **Who decides:** each owner computes it from the relayed puppets on its own machine. No message.
- **Solo:** ×0.9 inside the walls.
- **Crowd:** counts at most 2.
- **Leave:** re-read from the remaining puppets.
- **Cue:** when the bonus is on, a 1-px dust speck under each counted steed's hooves on its own footfall frames (the steed's own frame timing; reuse the game's dust frame if the steed has one).
- **Code:** VC9.

#### #158 Relay Stirrup
- **id:** `relay_stirrup`
- **Tier / scope / Banner:** Copper, Cw, Kin (was Kin+Saddle, K5).
- **Text:** "Pass a crewmate at a gallop and your steed takes their wind."
- **Rules:**
  - **Trigger:** two monarchs within 2 u, at least one galloping.
  - **Effect:** the steed with less stamina is set to the other's stamina. The fresher one loses nothing.
  - **Limits:** once per pair per 30 s.
  - **Who decides:** each owner reads the puppet's relayed stamina (the stamina CRPC already drives puppets, N-PLAYER §3.3) and raises only its own.
  - **Purpose:** a messenger relay across the island, with fresh steeds handed off at the wall.
- **Solo:** galloping past any of your archer towers refills 20% stamina, once per tower per day.
- **Leave:** nothing held.
- **Cue:** both steeds puff the game's own steed-breath or dust frame once.
- **Code:** VC9.

#### #159 Lead Rein *(weird)*
- **id:** `lead_rein`
- **Tier / scope / Banner:** Gem, Cw, Kin (was Kin+Saddle, K5).
- **Text:** "Rear behind a crewmate's steed and it leads yours on a rein."
- **Rules:**
  - **Hitching:** the follower is within 2 u behind the leader, both at a walk, and the follower rears.
  - **While led:**
    - the follower's own machine steers its monarch toward `leader_x − 1.5·facing`;
    - the follower's stamina does not drain;
    - **the follower's purse pays for the leader** [critique K20]: when the leader pays a payable, the host `LEVY`s the same coins from the follower and `PAY`s them back to the leader, as long as the follower holds more than 6. So "one steers, one pays" is literal. The draft had the follower paying as they passed, which a walking, input-driven follower can hardly do, and it left the follower with nothing but free stamina, a weak payoff for a Gem. Now it is a real pairing: the builder leads and the rich crewmate rides behind as the purse. The follower consents by hitching and can stop at once by unhitching;
    - the leader's stamina drain is ×1.15 per follower.
  - **Limits on the purse link:** at most 30 coins a day per follower, and only while both are inside the borders. No coins are created. It **reimburses**: the leader needs the coins to pay in the first place, so a broke leader cannot spend the follower's money. The pair learns to hand the leader a float first, which is one more hand-off.
  - **Limits:** at most 2 followers per leader, and no chains (a leader cannot be led). A follower the leader shook off cannot hitch to that leader again for 60 s, so the leader's extra stamina drain is always the leader's to refuse.
  - **Unhitching:** any of these breaks the rein:
    - the follower holds a direction 0.3 s;
    - the leader rears;
    - the distance goes past 6 u (lag, teleport);
    - either is hit;
    - dusk with either outside the walls.
- **Solo:** rear outside the walls with no crewmate in front of you and your steed walks itself home at walk pace. Any direction breaks it.
- **Leave:** a leaver's rein breaks; a follower whose leader leaves keeps walking 2 s, then stops.
- **Hooks:**
  - VC6 `tether`: owner-side input injection in the `Player.UpdateActionState` hook Coinfall already owns for the overlay. The unhitch test reads the follower's raw input before the injection overwrites it;
  - `REIN {leader, follower, on}` follower→host, then `CREW` to all;
  - VC5 (the leader's payments, host-side) and VC4 (`LEVY` the follower, `PAY` the leader).
- **Consent:** the follower hitches; the leader can always shake them off.
- **Cue:** a 1-px rope in palette leather brown from the follower's bridle to the leader's saddle. It is stepped, sags 1-2 px (2 frames by distance), and is never anti-aliased. When the follower's coins pay a build, the game's coin sprite hops back along the rope in a 3-frame arc.
- **Code:** VC6, VC5, VC4.

#### #160 Wagon Train (needs V8)
- **id:** `wagon_train`
- **Tier / scope / Banner:** Copper, Cw, Camp+Kin.
- **Text:** "Wanderers hop between steeds that ride side by side, and a column carries more."
- **Rules:**
  - **Extra seats:** every monarch with any riders gets **+2 seats** while a crewmate is within 6 u.
  - **Hopping:** two monarchs riding at a walk within 2 u: riders hop from the one farther from the castle to the one nearer, 1 per 0.5 s, up to the receiver's seats. Riders flow home through a relay chain: one rider fetches from the far camps, another ferries them in.
  - **Seat source:** a monarch without Ragged Riders gets 2 seats from this card.
- **Solo:** +1 seat.
- **Leave:** a leaver's riders are delivered at their position as on a hit (V8) and walk to the castle.
- **Hooks:** V8 (`RIDERS` reused), VC1.
- **Cue:** a rider sprite hops between the steeds in a 3-frame arc on whole pixels, with the passenger pickup sound.
- **Code:** V8, VC1. **Blocked:** V8 is parked in pass 2 (§12 there), so Wagon Train waits for Ragged Riders.

#### #51 Shared Charge (kept, made a Bond)
- **id:** `shared_charge`
- **Rule:** the echo fires only on the **sworn partner's** steed (oath = consent). An unconsented ability can launch a crewmate into a wave.
- **Unsworn:** `_cooldown` ×0.85 on your own steed ability.
- **Code:** VC2, VC10 (`ECHO` host→owner).

### 3.4 Rescue and the crown

#### #170 Answer the Horn
- **id:** `answer_the_horn`
- **Tier / scope / Banner:** Crown, Cw, Kin (was Kin+Saddle, K5), gate: Hue and Cry held. "Writ held" is a new GateCond (engine work).
- **Text:** "Once a night, a crewmate who hears the cry is at your side in an instant."
- **Rules:**
  - **Answering:** during an `ALARM`, a crewmate who rears within 3 s is moved to 2 u from the victim, steed and riders included.
  - **Limits:** once per night per monarch, and at most 2 answers per alarm.
  - **Exclusions:** not while carrying a crown, hitched or in the boat.
- **Solo:** when you are hit, rear within 3 s to be moved to the castle, once a night.
- **Leave:** an alarm whose victim leaves closes at once.
- **Hooks:** VC3, VC7 `teleport` (`MOVE {x}` host→owner; the owner moves its own monarch).
- **Cue:** a 4-frame puff at both points, a recolour of the game's own smoke or teleport puff (reuse first; live find).
- **Code:** VC3, VC7.

#### #161 Catch the Crown
- **id:** `catch_the_crown`
- **Tier / scope / Banner:** Gem, Cw, Kin. Group `crown_saver`; later.
- **Text:** "A crown knocked loose near a crewmate hangs in the air long enough to catch."
- **Rules:**
  - **Hover:** when a monarch's crown is knocked off with a **crowned** crewmate within 10 u, it hovers 2 u up for 3 s, using `Crown`'s own hover routine. A foe cannot take it while it hovers.
  - **Catching:** the first crewmate to touch it carries it, drawn over their own crown.
  - **Returning:** the carrier rides within 2 u of the owner, and the owner takes it back (`PickupCrown`, owner unchanged).
  - **Carrier hit:** if the carrier is hit, the carried crown drops and hovers again (3 s) if another crewmate is near.
  - **The owner meanwhile:** crownless; the Greed ignore them and they cannot pay, as vanilla co-op does.
  - **Limits:** once per monarch per night.
- **Loss rule:** `any_lost` treats a crown carried by a crewmate as not lost. A leaver's carried crown ends the reign (§2.5).
- **Solo:** not offered. If the crew shrinks to one: once per night your own knocked crown hovers 3 s and you may catch it back.
- **Hooks:**
  - VC8 `crown_rules` (LoseCrown post-hook, a foe-grab pre-hook that refuses during the hover, carry state);
  - `CREW` carries the carrier.
  - Live checks 1-3.
- **Cue:** two stacked 6×6 crowns over the carrier. The carried one blinks every 8 frames in its owner's colour, as a 1-px outline recolour of `crowns_1`.
- **Code:** VC8.

#### #162 Run Them Down
- **id:** `run_them_down`
- **Tier / scope / Banner:** Crown, Cw, Kin+Bounty. Group `crown_saver`; Tithe +5; later. Solo too.
- **Text:** "A stolen crown is marked for all to see, its thief is slowed, and if it falls, any crown can bring it home."
- **What vanilla already does, and what this adds:** N-PLAYER §4.1 runs the loss check inside the crown-carrying despawn routines, so the reign already ends only when a carrier reaches its portal, and a crown dropped un-held is not lost. The card does not move that line. It adds three things inside the existing window:
  1. **Slowed thief:** the carrying Greed's walk speed ×0.6 (a per-instance write on that one enemy while it holds a crown). Stealers are not made more or fewer, and not upgraded (AUGMENTS §2.7); this only slows one. This is the softening, which is why the card sits in `crown_saver`.
  2. **Sure drop:** if the carrier dies, the crown drops and hovers 5 s (Greed cannot grab it while it hovers), whatever vanilla does on that death path (live check 4).
  3. **Any crown can carry it home:** a crewmate who touches the hovering crown carries it to its owner, as in Catch the Crown.
  - **While it is carried off:** the crownless monarch is ignored by Greed and cannot pay (vanilla).
  - **Limits:** once per island; a second steal on the same island gets none of the three.
  - **Leaving:** a leaver whose crown is being carried off ends the reign.
- **Solo:** works. Your archers have to drop the stealer, so it is offered solo too (not `multiplayer_only`).
- **Crowd:** stealers are never scaled, and this does not change that.
- **Hooks:** VC8 (carrier speed write while `heldByFoe`; carrier-death post-hook that spawns the hovering crown; the carry state shared with Catch the Crown). `any_lost` is not changed. Live check 4: does a killed carrier drop the crown in vanilla?
- **Cue:** the stolen crown blinks over the carrier in its owner's colour outline. Every off-screen marker points at the carrier with a 3×3 crown pip.
- **Code:** VC8.

#### #163 Spare Gold
- **id:** `spare_gold`
- **Tier / scope / Banner:** Crown, Cw, Kin. Group `crown_saver`; Tithe +5; later.
- **Text:** "A crowned monarch can forge a fallen crewmate a new crown."
- **Rules:** this is vanilla co-op's reforge [web], once per island.
  - **Hold:** when a crown is lost for good while at least one other present monarch keeps theirs, the reign does not end.
  - **The crownless monarch:** stays crownless. Greed ignore them; they cannot pay; they can carry and hand off coins (live check 3).
  - **Reforging:** any crowned crewmate pays `8 + 4·island` coins standing on them. Vanilla's own reforge payable is used if it exists on the online path (live find); else our pay prompt on the crownless monarch, through the `PAY`-side payment code.
  - **Deadline:** if no reforge happens by the second dusk, the reign ends.
  - **Second loss** [critique K22]: the hold covers one crown at a time. A second crown lost while one is still unforged, or a second loss on the same island, ends the reign as usual.
  - **Overlap:** the solo fallback below is Strongbox's mechanic at a higher price. That is acceptable for a fallback that only shows when the crew shrinks, and it is one more reason Strongbox belongs in `crown_saver` (§10 S5).
- **Solo:** not offered. If the crew shrinks to one: once per island, a hit that would take your crown takes `8 + 4·island` coins from your stash instead, if the stash holds them (the crown bought back on the spot).
- **Hooks:** VC8. The crownless monarch's personal writs stay held; their owner-side fields stay on.
- **Cue:** a 6×6 empty palette-gold crown outline floats over the crownless monarch: the reforge target. The game's own crown-forge sound and the MoveToHead animation play on reforge.
- **Code:** VC8.

#### #167 One Crown Between Us *(weird)*
- **id:** `one_crown_between_us`
- **Tier / scope / Banner:** Crown, All, Kin. Group `crown_saver`; Tithe +5; later.
- **Text:** "The crew shares one crown. Pass it by rearing together."
- **Rules:**
  - **On the pick:** every monarch but the **wearer** is made crownless (`ForceCrownState(false, …)`). The wearer is whoever is the crew vote's turn-holder.
  - **Crownless monarchs:**
    - the Greed ignore them **while their purse is empty**. The wiki (§1) says crownless monarchs are ignored "unless they have any coins in their bag", and the draft's "untouchable couriers" missed that. A courier carrying coins can be robbed of the coins (never a crown: they have none). That is the courier's real risk, and it is why the coins have to reach the wearer quickly [critique K11];
    - they cannot pay;
    - they can still carry and hand off coins (live check 3), ride, and use steed abilities. Those are vanilla's "crownless kings very effective against greed hordes".
  - **Passing the crown:** the wearer and a crewmate are both at a walk within 2 u and **both** rear within 1 s (§2.8). Nobody is crowned without their own rear. The crown flies over with the game's MoveToHead.
  - **Building and the loss rule:** only the wearer builds. The reign ends when the one crown is lost.
  - **The trade:** a crew of couriers, untouchable only when their purses are empty, and one king. Every coin has to reach the wearer: Rook Post, Common Purse, Even Keel.
  - **Drafts:** crownless monarchs still pick and vote. The vote costs no coin; they may have none to spare. The overlay's "crown left the head → minimize" rule (AUGMENTS §4.1) must skip monarchs made crownless by this card, or their drafts would never stay open.
- **Solo / leave / crowd:**
  - **Solo:** not offered. If the crew shrinks to one, the last monarch wears it.
  - **Wearer leaves:** the crown goes at once to the nearest present monarch (host `ForceCrownState`).
  - **Crowd:** one crown at any N. At 8 that is 7 couriers; the Tithe +5 and the single builder are the price.
- **Hooks:**
  - VC8 (`any_lost` counts only the shared crown; crownless-by-writ monarchs are exempt);
  - `CROWN_PASS` owner→host, then `CREW`.
  - Live checks 2-3, 5.
- **Cue:** non-wearers wear a 1-px palette-gold circlet outline where the crown sits (cut from the `crowns_1` silhouette edge).
- **Code:** VC8.

### 3.5 Roles

#### #164 Keep and Road
- **id:** `keep_and_road`
- **Tier / scope / Banner:** Copper, Cw, Kin+Bastion.
- **Text:** "One keeps the walls and one rides the road, and both are stronger for it."
- **Rules:**
  - **Condition:** by day, at least 1 monarch is inside the walls **and within 6 u of a builder at work**, and at least 1 is **40 u or more** past the outermost wall. Both halves are real choices (one tends the work, one truly explores), so it is not on just because two people exist.
  - **Effect while it holds:**
    - builders' `workSpeedMultiplier` ×1.25 (host window, inside the work-speed cap group);
    - the outside monarchs' steeds walk and run ×1.15 (owner window).
  - **Timing:** checked each 2 s and held for 20 s, so a quick ride out still counts.
- **Solo:** inside the walls builders ×1.1; outside, your steed ×1.05.
- **Crowd:** any 1+1.
- **Leave:** re-read at the next sweep.
- **Cue:** none on the world. A 3×3 pip on each off-screen marker: a tower pip for keepers, a hoof pip for riders.
- **Code:** VC1, VC9.

#### #165 Survey Both Shores
- **id:** `survey_both_shores`
- **Tier / scope / Banner:** Gem, Cw, Kin, tag `meta` (Meta is a tag, not a Banner, K4). Solo too.
- **Text:** "Ride both ends of the island in one day and the crew's table widens."
- **Rules:**
  - **Condition:** if during one day monarchs got 40 u past the outermost wall **on both sides** (any monarchs, or one fast rider).
  - **Effect:** the next draft's crew screen shows 4 cards, and each of those riders' personal screens shows 4. A screen that already shows 4 (Wide Table: `screen_size` is a maximum, not a sum) gets **one free reroll** instead, so the card is never dead next to Wide Table [critique K4]. The same rule applies to Council at Dawn. Both need a per-draft `draft_rule` (VC11); today `screen_size` is a static switch.
  - **Limits:** latched per day, used by the next draft.
- **Solo:** it works and is hard. Hence no players gate.
- **Leave:** a latched day stays latched; a leaver's 4-card screen is benched with their hand.
- **Cue:** a 1-px flag pip on the overlay's badge (AUGMENTS §4.1) once the day is latched.
- **Code:** VC1, VC11.

#### #65 Council at Dawn (rework to "k of N")
- **id:** `council_at_dawn`
- **Rule:** if `max(2, ⌈N/2⌉)` monarchs are in the castle radius when a draft opens, personal screens show 4.
- **Solo:** you at the castle.
- **Code:** VC1, VC11.

### 3.6 More weird ones

#### #166 Changeling Crowns *(weird)*
- **id:** `changeling_crowns`
- **Tier / scope / Banner:** Gem, B, Kin (was Kin+Saddle, K5). Loud.
- **Text:** "Sworn crowns who rear at the same moment trade places."
- **Rules:**
  - **Trigger:** the sworn pair both start a rear within 0.6 s of each other while **more than 12 u apart** (§2.8). A voice call says "three, two, one, rear"; that is the fun.
  - **Swap:** the host sends each owner `MOVE {x}` with the other's position. Each owner moves its own monarch, steed and riders.
  - **Purpose:** the keeper at home and the rider at the portal trade places; the scout pops into the fight.
  - **Limits:** once per day and once per night per pair.
  - **Exclusions:** not within 5 s of a hit on either, not while carrying or missing a crown, not in the boat, not hitched.
  - **Stamina:** each keeps their own.
- **Solo / unsworn:** once per day, rear past the outermost wall with no crewmate within 12 u and you are moved to the castle.
- **Leave:** the oath breaks, so the fallback applies.
- **Hooks:** VC2, VC7. Live check 6: does `PositionSync` snap or slide 100 u on other screens?
- **Cue:** a 4-frame puff at both points (reuse the game's puff), one Loud sound.
- **Code:** VC2, VC7.

#### #52 Marked Gem, #55 Borrowed Writ (kept); #53 Swap Meet (retired)
- **#52 and #55:** kept as they are, re-bannered Kin.
- **#53 Swap Meet:** retired. It was "3 coins from the richest to the poorest at dawn", a flat transfer outside the scarce windows. Even Keel does it in the scarce windows, and Common Purse does it all day.

---

## 4. The existing crew writs, reviewed

| # | Name | Verdict |
|---|---|---|
| 47 | Sworn Errand | **Replaced** by #156 Two-Crown Siege: a ⌈N/3⌉ count and a siege half |
| 48 | Night Watch | **Rework** → Warden's Rota: the watch is claimed, and the reward is a reroll, not coins |
| 49 | Two Flanks | **Keep**, Kin+Yew, on VC1 |
| 50 | Stand Together | **Keep** in the `crown_saver` group |
| 51 | Shared Charge | **Keep** as a Bond (oath consent) |
| 52 | Marked Gem | **Keep** |
| 53 | Swap Meet | **Retire** |
| 54 | Muster Bell | **Rework** to `max(2, ⌈N/2⌉)` |
| 55 | Borrowed Writ | **Keep** |
| 65 | Council at Dawn | **Rework** to `max(2, ⌈N/2⌉)` |
| 142 | Common Purse | **Amend** (anti-drain, leave share, Kin bridge) |

### Pool after this pass
- **New writs:** 21 (#150-#170), all Kin-bannered.
  - Personal screens get 5: Rook Post, Back to Back, Golden Thread, Changeling Crowns, and Shared Charge as a Bond.
  - The crew screen gets the rest.
- **Crowns:** 4 new.
  - Answer the Horn is a normal Crown.
  - Run Them Down, Spare Gold and One Crown Between Us are `crown_saver` and later.
  - The live Crown count for crews rises by 1.
- **Kin:** about 27 writs counting bridges and reworks, all `multiplayer_only` except Steward's Exchequer, Run Them Down and Survey Both Shores. Bridges after K5: Saddle 2 (Common Purse, Hue and Cry), Sheaf 3, Bastion 4, Bounty 2, Yew 2, Camp 2.
- **Not in the pack yet:** none of the old crew writs (#47-#55, #65) has a TOML today; they were all `later` in AUGMENTS §3.7. The reworks here are their first real specs.
- **Loud:** 1 new (Changeling, personal).
- **Pack checks:** `summarize` and `standing_supply_issues` are untouched (no standing writs added).

---


## 5. New verbs, ordered by value against work

Pass 2's built verbs (V1-V7, its §12) come first, and these build on them. Message kinds start at 6, all on `MOD_RELIABLE` (`coinfall`), each body < 1 KB (§5.1).

| # | Verb | What it is (authority, hook, messages) | Work it needs | Cards |
|---|---|---|---|---|
| VC1 | **Crew sweep + signal + `CREW` (§2.8)** | **Signal:** `signal_key` in the existing `UpdateActionState` hook; the owner plays `Player.Rear(true)` and sends `SIGNAL`. **Sweep:** host, 4 Hz, over its relayed monarchs (P1, `playerTwo`, the Pk table). Per monarch: x, inside walls, past the outermost wall, side of the castle, walk or gallop, near portal. Derived: pairs within d, k at the castle, flanks. Raises events `crew_at_castle(k)`, `signal_at(p, context)`, `signal_pair(a,b)`, `flanks`, `both_shores`. New `CREW {bonds, roles, reins, carriers, wearer}` host→all on change, and to each joiner once it is caught up (K16). AUGMENTS §5.2 already plans the sweep. Crew-only offers use the existing `multiplayer_only` flag (K3). | one host tick, distance table, a few events, one input, two small messages | 15 cards: #48, #49, #54, #65, #151, #153, #156, #157, #160, #164, #165, all Bond cards, and every signal card |
| VC9 | **Owner-local crew windows** | Owner: reads relayed puppets (position, stamina) on its own machine and applies a window to its own steed fields. No message. | a helper over puppets; reuses `window` | Herd Instinct, Relay Stirrup, Keep and Road (rider half), Kin Raised |
| VC3 | **`ALARM` (and `HIT` if needed)** | The host raises `crew_hit(p)` from pass 2's built hit hook (purse read around the game's hit handler, by seat) and sends `ALARM {victim, x}` host→all. If live check 10 shows the hook does not fire on the host for a client's monarch, the owner sends `HIT {lost, purse_after}` instead. | small, rides the built V7 hook | Hue and Cry, Answer the Horn, Back to Back |
| VC2 | **Oath (bonds)** | Overlay rows **Swear** / **Break oath**; `OATH` and `OATH_OK` client→host; the host checks the 4 u distance and the 10 s window, writes sidecar `bond` per slot, benches it on leave, and sends it in `CREW`. | small after VC1; two overlay rows | Back to Back, Golden Thread, Changeling, Shared Charge, Rook Post (partner) |
| VC4 | **Purse-to-purse transfer** | `SEND {to, coins, roll}` owner→host (the owner removes the coins first, as ACT costs do); `LEVY {coins, drop}` host→owner; `LEVIED {n, taken}` owner→host; host pays with `PAY`; `FLIGHT {from_x, to, t}` host→all for the rook sprite. The host already reads every wallet (V2 as built), so no read message is needed. Refunds as in AUGMENTS §5.4 (a SEND the host refuses pays back). | medium: five kinds, refund path reused | Rook Post, Even Keel, Back to Back, Lead Rein, Golden Thread |
| VC0 | **Pooled stash** (pass 2's parked piece) | `STASH {delta, cap}` owner→host, debounced 1 s; `POOL {count, cap, room, own_balance}` host→owner on change, the owner's mirror for its synchronous catch, Strongbox and HUD; the host pool with per-slot `deposits`/`draws` per day; batched refill `PAY`s; the pool and ledgers in the sidecar. | medium: one message, a host pool, the refill moved from owner to host for pool holders | Common Purse |
| VC11 | **Draft-rule extensions** | A per-draft +1 card on a crew or personal screen (today `screen_size` is a static switch), "free reroll instead if already 4", plus a free reroll granted to one slot. | small, engine only | Survey, Council, Warden's Rota |
| VC5 | **`pay_watch`** | Host: post on the payment path that `nplayer.rs` `h_recvpay` already resolves to a payer slot for clients, **plus** a host-local hook for the host's own monarch (it never goes through `RecvPay`). Per payable: payers and times; event `co_funded(payable)`; completion event. Instant finish is a live find (fallback: work ×3 on the site). | medium; one live find | Raise the Roof, Mirror Masonry, Lead Rein |
| VC10 | **`ECHO`** | Post on `SteedAbility.Activate` (AUGMENTS #51), owner→host→partner owner. | small-medium | Shared Charge |
| VC6 | **`tether`** | Owner: steer own monarch toward a relayed leader x by input injection in the existing `UpdateActionState` hook; `REIN` follower→host → `CREW`. | medium; owner only | Lead Rein |
| VC7 | **`teleport`** | `MOVE {x}` host→owner; the owner moves its own monarch, steed, riders. Read the game's own `TeleporterExit.DoTeleport` first and reuse its path if it moves a monarch and steed cleanly [critique K15]. Live check 6 for how other screens see a jump. | small-medium, one live risk | Changeling, Answer the Horn |
| VC12 | **`tax_route`** | Host: read the unit wallets inside the walls at dawn and dusk, remove, `PAY` the Steward. | medium; tax path is INFERRED | Steward's Exchequer |
| VC13 | **`wall_share`** | Host pre-hook on wall `Damageable.ReceiveDamage` for twinned walls, with a re-entry guard; twins in the sidecar. | medium | Mirror Masonry |
| VC8 | **`crown_rules`** | Host: writ-provided exceptions to `any_lost` (rules.rs; Spare Gold, One Crown, Catch the Crown's carried crown); LoseCrown post-hook; foe-grab refusal during a hover; carrier speed write and carrier-death drop (Run Them Down); carried-crown state; `ForceCrownState` for One Crown; `CROWN_PASS` owner→host; the reforge payment. Every case answers a live check (§6). | **large and risky**: it touches the reign's loss rule. Build it once for all four cards. | Catch the Crown, Run Them Down, Spare Gold, One Crown Between Us |
| VC14 | **`rolling_coin`** | Host: a pool coin with velocity driven each tick toward a target, re-aimed at 4 Hz, max 12 per pair. | medium-large; physics sync live check 7 | Golden Thread |

Engine work outside the verbs [critique K3, K5, K21]: the Kin `Banner` variant with its axes and thresholds; a "writ held" GateCond (Answer the Horn); a per-island repeating `open_screen` (Two-Crown Siege).

**VC1 is the keystone:** it unlocks 15 cards, every signal card and the Kin Banner itself. **VC9 is nearly free.** **VC8 is the most valuable single mechanic for the co-op identity:** rescue is what Two Crowns co-op is known for. It is also the most risky, and AUGMENTS §7 Q4's recommendation (not yet answered) keeps it out of the launch set.

### 5.1 New messages

All on `MOD_RELIABLE`, mod id `coinfall`, body `version u8 | kind u8 | JSON` as today. Pass 2 built no new kinds, so these start at 6. Assign the numbers in build order; the order below is a suggestion. `RIDERS` and `RIDER_LOST` take the next free numbers when V8 is built. Every body is well under the 1 KB non-STATE cap; `CREW` is the largest at 8+ players.

| Kind | Name | Direction | Fields | Size at 12 players | Verb |
|---|---|---|---|---|---|
| 6 | `STASH` | owner → host | `delta` (coins put in since the last), `cap` | < 40 B | VC0 |
| 7 | `POOL` | host → owner | `count`, `cap`, `room`, `own_balance` | < 60 B | VC0 |
| 8 | `CREW` | host → all (on change, and to a joiner once caught up) | `bonds [[a,b]…]`, `steward`, `warden`, `reins [[leader,follower]…]`, `carried [[crown_owner,carrier]…]`, `wearer`, `twins` count | < 400 B | VC1 |
| 9 | `SIGNAL` | owner → host | (empty; the sender is the session's word) | < 10 B | VC1 |
| 10 | `ALARM` | host → all | `victim`, `x`, `until` | < 60 B | VC3 |
| 11 | `HIT` | owner → host | `lost`, `purse_after`; only if live check 10 needs it | < 60 B | VC3 |
| 12 | `OATH` | client → host | `to` (slot), or `break: true` | < 40 B | VC2 |
| 13 | `OATH_OK` | client → host | `from` (slot) | < 40 B | VC2 |
| 14 | `SEND` | owner → host | `n` (count-up id), `to` (slot or -1 = auto), `coins` (already removed), `roll` (Golden Thread) | < 70 B | VC4 |
| 15 | `LEVY` | host → owner | `n`, `coins`, `drop` (bool: drop at feet instead of hand over) | < 60 B | VC4 |
| 16 | `LEVIED` | owner → host | `n`, `taken` | < 40 B | VC4 |
| 17 | `FLIGHT` | host → all | `from_x`, `to` (slot), `t_ms`, `lost` (bool) | < 70 B | VC4 |
| 18 | `REIN` | follower → host | `leader`, `on` | < 40 B | VC6 |
| 19 | `MOVE` | host → owner | `x`, `why` (swap / horn / home) | < 50 B | VC7 |
| 20 | `ECHO` | host → owner | `ability` index | < 40 B | VC10 |
| 21 | `CROWN_PASS` | owner → host | `to` (slot) | < 40 B | VC8 |

Coins move only by `PAY` (exists) after the giver's owner has removed them (`SEND`, `LEVIED`), so a lost message refunds with the count-up rule (AUGMENTS §5.4) and never mints coins. Positions need no message: the host reads them on its Pk objects. Signals do need one (K1).

---

## 6. Live checks

Run with `kmp-rig`, 2-3 copies, on rig saves only.
0. **The signal** (was "the rear", K1):
   - Confirm that a fresh steed does not rear on any vanilla input; the dump shows `Rear` called only from `TryToGallop`'s tired branch, `GlideMovementSteedAbility` and `TriggerRearing`.
   - Does `Player.Rear(true)` rear a fresh, walking and galloping steed?
   - How long does it hold the monarch? Read the live `Steed.rearingDuration` (0x1A0) and `rearingCooldown` (0x1A4).
   - Does the rear show on every screen through the game's rear CRPC?
   - What is the spread of two clients' `SIGNAL` arrivals at the host on a counted "three, two, one"? It sets the 0.6 s and 1 s windows of §2.8.
1. **Crown pickup:** after `LoseCrown`, what object lies on the ground? Who may pick it up (`AttemptCrownCollect`, `PickupCrown(…, updateOwner)`), can a crewmate, and does `owningPlayer` change? (#161, #162)
2. **Foe grab:** how a foe takes a dropped crown (`heldByFoe` set where), and whether a pre-hook can refuse it for a few seconds. `knockedByPlayer` on `LoseCrown`: can one monarch knock another's crown off in vanilla? If so, it is a griefing path to guard. (#161, #167)
3. **Crownless monarchs:** can they pick up and drop coins online, and are they ignored by Greed only while their purse is empty? The two wiki pages disagree. Does `ForceCrownState(false, …)` give the vanilla crownless state (Greed ignore, no paying) on every machine? (#163, #167)
4. **Stealer death:** does a crown carrier killed before its portal drop the crown in vanilla, and where? (#162)
5. **Crown hand-over:** `ForceCrownState(true, …)` on a crewmate. Does the crown visual and `SendCrowned` follow on every client and puppet? (#167)
6. **Position jumps:** a 100 u position jump of a monarch and steed. Do other screens snap or slide (`PositionSync` interpolation)? Try `TeleporterExit.DoTeleport`'s path first. (#166, #170)
7. **Pooled coins:** can a pooled coin's velocity be driven by the host, and do clients follow it? (#169)
8. **Co-funded payables:** can two monarchs pay into one payable at once online (`Payable.interactingPlayer` is one reference)? Is there a construction component whose work can be finished at once? (#151)
9. **Unit taxes:** how a unit's taxes reach a monarch (`Wallet.TryToPayTaxes`), and whether a unit wallet can be read and emptied host-side. (#153)
10. **A client's hits** (K17): does pass 2's hit hook fire on the host for a client's monarch, and on which machine do that monarch's coins actually leave the wallet? It decides whether `HIT` exists (Hue and Cry) and where Back to Back's cut runs. Pass 2 never ran this in co-op.
11. **Puppet stamina:** can a game read a puppet steed's stamina from the relayed stamina CRPC, as a value on the puppet's `Steed`? Relay Stirrup and Kin Raised assume it can. If not, the owner sends its stamina in `CREW`-like debounced updates or the cards fall back to position only.

---

## 7. Open questions for Stephen

Moved to §10, together with the questions this critique adds.

---

## 8. The first 8 to build (re-picked by the critique)

Chosen on three tests: the card passes §2.1 (it asks players to coordinate or act for each other); its gesture works (no vanilla rear); and the work is named against what pass 2 actually built. Common Purse stays first and two weird ones stay. None needs VC8, so none touches the loss rule.

**What they need:**
- **Built in pass 2:** V1, the `PAY` path, the per-machine stash (V4) and the hit hook (V7).
- **New verbs:**
  - VC0, the pooled stash: pass 2's parked piece;
  - VC1 (sweep and signal), VC2, VC3, VC4, VC5, VC6 and VC7;
  - the per-island `open_screen`.

1. **Common Purse (#142, amended).** Stephen's favourite. It needs VC0, the `STASH` message plus the host pool pass 2 parked, then the anti-drain ledgers and batched refills. It is not "only V4": the stash is per machine today.
2. **Rook Post (#150).** Coin hand-off at a distance, the online version of the most common co-op habit. It needs VC4, the signal at a tower, and an owner pre-hook on `Player.TryDropCurrency`.
3. **Hue and Cry (#154).** Riding to a struck crewmate, the cheapest rescue card. It needs VC3 on the built hit hook and live check 10.
4. **Two-Crown Siege (#156).** *New in the top 8, replacing Herd Instinct.* Two crowns at a portal: the clearest "go together" card. It pays the scarcest thing in the pool, a Crown screen. It needs VC1 and a per-island `open_screen`. Herd Instinct fails §2.1 (a proximity stat) and drops to the next group, where it costs almost nothing.
5. **Even Keel (#152).** It pays in the scarce windows by moving coins, not minting them, and runs after the top-ups. It reuses VC4 from Rook Post and the host's wallet read, so it is nearly free once #150 is in.
6. **Raise the Roof (#151).** The dusk combo moment. It needs VC5 with the host-local pay hook. Live check 8 decides between co-paying and "pay plus a signal"; the work ×3 fallback covers the instant finish.
7. **Changeling Crowns (#166).** Weird. Sworn crowns swap places on a counted signal, and it brings in the oath. It needs VC2, VC7 and the signal.
8. **Lead Rein (#159), amended.** Weird. One leads and builds; the follower's purse pays for it. It needs VC6, VC5 and VC4. The draft's payoff (free stamina) was too weak for the tether work; the purse link fixes that.

**Next after these:**
- Herd Instinct and Relay Stirrup (VC9, no message);
- Back to Back (VC2, VC3, VC4, after live check 10), Keep and Road (VC1, VC9) and Steward's Exchequer (VC12, after live check 9);
- Mirror Masonry (VC13) and Golden Thread (VC14, after live check 7);
- Wagon Train, once pass 2's parked V8 (Ragged Riders) is built;
- then the VC8 rescue set (Catch the Crown, Run Them Down, Spare Gold, One Crown Between Us), once live checks 1-5 are done and Stephen answers S1.

---

## 9. Critique changes (adversarial review, 2026-12-13)

An adversarial pass over this draft, against the dump, the engine (`card.rs`, `engine.rs`), pass 2 as built (COINFALL-PASS-2 §12, STATUS) and N-PLAYER. No card was cut. Every card the draft had is still here. The edits above are tagged with these ids.

| Id | Change | Why |
|---|---|---|
| K1 | **"The rear" became "the signal"**: a mod-owned `signal_key` that plays `Player.Rear(true)` for the look and sends `SIGNAL` to the host. "Rear" in card rules now means the signal. | The dump shows three callers of `Player.Rear`: `TryToGallop` on its tired branch, a glide steed ability and a level trigger. A fresh steed cannot rear on demand. Seven cards (Rook Post, Steward, Warden, Lead Rein, Changeling, One Crown, Answer the Horn) depended on a gesture that does not exist. A vanilla tired rear would also have fired them by accident, and Hue and Cry's no-drain would have stopped Answer the Horn's own trigger. |
| K2 | The inputs now describe pass 2 **as built**: committed; V1-V7 built; no new messages (top-ups are PAY); the stash is per machine; Common Purse and V8 parked. New message kinds start at 6. | The draft assumed pass 2 was unbuilt and that `TOPUP`/`STASH`/`RIDERS`/`RIDER_LOST` would take kinds 6-9. |
| K3 | Crew-only cards use the engine's existing **`multiplayer_only`** flag, not a new `players>=2` GateCond. | `engine.rs` already refuses `multiplayer_only` cards when `players() == 1`. `Gate.any` is an OR, so a players gate would also be wrong on any card with a second gate. |
| K4 | Survey Both Shores is pure Kin with the `meta` tag. Survey and Council give a **free reroll** when a screen already shows 4. | Meta is a tag, not a Banner. `screen_size` is a maximum, so both cards were dead next to Wide Table. |
| K5 | Saddle bridges cut from 10 to 2. Rook Post → Kin+Sheaf. Herd, Relay, Lead Rein, Answer the Horn and Changeling are pure Kin. Kin is named as engine work (a seventh `Banner`). | The draft argued for Kin so that co-op cards would not bend Saddle's thresholds, then bridged half of them to Saddle. |
| K6 | Even Keel runs after the event's top-ups, reads the host's synced wallets (no read message), and is labelled the one passive card. | The order removes any question of top-up minting. The wallet read already exists (V2 as built). |
| K7 | Golden Thread: an owner→host `SEND {roll}` message; an overflow precedence chain (stash or pool → Press → Thread → ground); a note on night raiders. | The draft named no message from the owner's overflow hook to the host's spawn, and it never said who gets overflow when Goldsmith's Press is also held. |
| K8 | Mirror Masonry passes **a third** of a hit to the twin, not half, and books against `wall_bonus_hp`. An upgrade breaks the twinning. | A half split gives the struck wall double life under one-sided assault, past the +60% cap every other wall card respects. |
| K9 | Raise the Roof: a trigger fallback ("pay plus a crewmate's signal within 4 u"); VC5 also hooks the host's own payments. | `Payable.interactingPlayer` is one reference, so co-paying may be impossible. The host's monarch never goes through `RecvPay`. |
| K10 | Back to Back: who decides is now ordered (the victim cuts at once; the host levies the partner down to the floor of 6; the victim pays any shortfall late). Live check 10 comes first. | The victim's drop happens before the partner's `LEVIED` can return. The draft did not say who absorbs a shortfall. |
| K11 | One Crown Between Us: couriers are ignored only while their purse is empty. The draft overlay's crown-loss minimize skips them. | The doc's own §1 quotes the wiki: crownless monarchs are ignored "unless they have any coins in their bag". Without the overlay exception, a crownless monarch's draft would close itself at once. |
| K12 | "A leaver ends the reign" is kept, with its cost stated (S4). | A real disconnect in the few seconds a crown is in the air ends everyone's run. |
| K13 | Hue and Cry: for the whole crew, a new alarm opens only 8 s after the last one closed (at most 10 of every 18 s); each screen flashes only the nearest alarm. | At 8 players, victims hit in turn would keep it on all night, and every screen would flash without pause. |
| K14 | Common Purse: one batched `PAY` per refill; precedence with Deep Pockets, Strongbox, Press and Thread; a `POOL` mirror sent host→owner for the owner's synchronous catch, Strongbox and HUD, with an overfill rule; the code line names VC0 (the `STASH` message and host pool). | A per-coin PAY every 0.3 s per monarch is about 25 messages a second at 8 players. "Needs only V4" was wrong: pass 2 parked exactly this. |
| K15 | VC7 checks the game's `TeleporterExit.DoTeleport` first. | The game has its own teleport path; reuse first. |
| K16 | A rule for joiners and returning players (§2.2): bench returns, pool share, roles, and One Crown joiners arrive crownless. `CREW` is also sent to each joiner once caught up. | The draft had leave rules but none for a join. |
| K17 | VC3: the host may raise `ALARM` from the built hit hook with no `HIT` message. Live check 10 added. | Pass 2's hit hook reads purses on the host by seat, but it has never run for a client in co-op. |
| K18 | Answer the Horn, Steward and Warden fire on the signal. | Fixed by K1. They could not trigger before (Answer the Horn not at all inside Hue and Cry's no-drain window). |
| K19 | Herd Instinct is Cw everywhere (the draft said All in §2.7 and Cw on the card) and is marked the weakest on §2.1. | Consistency; a kingdom writ's owner-side fields already apply per machine. |
| K20 | **Redesign, not a fix.** Lead Rein: the follower's purse pays the leader's builds (LEVY → PAY, at most 30 a day, follower kept at 6 or more). "The follower pays as they pass" is dropped. | A walking follower whose input is injected can hardly pay, and free stamina alone was a weak payoff for the tether work. Now "one steers, one pays" is literal, with consent from the hitch. |
| K21 | Two-Crown Siege: named as engine work, because `open_screen` fires once after the pick today. | "Once per island" needs a repeating bonus screen. |
| K22 | Spare Gold: the "Crowns at the end" line rewritten as a clear "second loss" rule; the overlap of its solo fallback with Strongbox noted. | The old sentence contradicted the once-per-island hold. |
| K23 | Kin's `threat_tags`: Dusk Runners raid the seeded far side's dropped coins and wall purses. They do not "hit the side the crew left". | DIFFICULTY: "the Surge side is seeded, not chosen by where players stand". |
| K24 | The signal table (§2.8) now holds every signal use: the Raise the Roof fallback and the solo or unsworn fallbacks of Answer the Horn, Changeling and Lead Rein. **Paired signals outrank position rows**, and a signal that could pair waits up to 1 s for its partner. | The draft table missed four uses. Position rows above paired ones also meant a keeper at the castle with Steward's Exchequer held could never trigger Changeling, the very swap that card is for. |
| K25 | Back to Back's victim-side cut needs a new pre-hook on pass 2's built hit hook. Live check 11 added: can puppet stamina be read (Relay Stirrup, Kin Raised)? | The draft pointed at Ragged Riders' pre-hook, which is parked (V8). Puppet stamina was assumed readable without a check. |
| K26 | Top 8 re-picked: Two-Crown Siege in, Herd Instinct out; Lead Rein kept as amended. The dependency list now matches what pass 2 built (Hue and Cry also needs the V7 hook; Common Purse needs VC0). | Herd Instinct fails §2.1. The draft's "they need V1 and V4" missed V7, VC0 and the signal. |

**Checked and left alone:**
- **Rook Post and Pauper's Dawn:** sending your purse away at dusk is already bounded by pass 2 C1.
- **The 21 card numbers:** they are contiguous.
- **Even Keel and top-ups:** evening purses out never raises what a top-up pays, because a "fill to N" top-up is convex.
- **Back to Back:** it is not a canceller, because an empty purse still loses the crown.
- **Raise the Roof and Kin Full:** neither creates coins.
- **Message sizes:** they are as stated.

---

## 10. Open for Stephen

Only real decisions. Each has a recommendation; the build runs on the recommendation until you say otherwise.

1. **S1: May a writ soften "any lost crown ends the run"?** This is AUGMENTS §7 Q4, still unanswered; DECISIONS has no entry for it.
   - It decides whether five cards exist: Catch the Crown, Run Them Down, Spare Gold, One Crown Between Us and Stand Together.
   - If yes, the `crown_saver` group holds at most one of them per reign, and none is in the launch set.
   - If no, they leave the pool, and rescue rests on Hue and Cry, Answer the Horn and Back to Back.
   - [Yes, at most one per reign, never in the launch set. Vanilla co-op's reforge is the best-known co-op moment of the game. Nothing in the top 8 needs this answer.]
2. **S2: The Kin Banner.** A seventh Banner (about 27 writs, 15 of them bridges), or co-op cards spread over the six existing Banners with a `crew` tag?
   - [Kin. It gives the crew a build identity and keeps co-op cards from bending Saddle. It needs one new `Banner` variant.]
3. **S3: The signal key** (K1). Vanilla has no free "do something" input, so the cards need one of our own.
   - Options: a dedicated key (default Q; pad binding to pick), or an action row in the reopenable draft overlay.
   - [A key. An overlay row stops the monarch for a menu, and the synchronous cards (Changeling's "three, two, one", the crown pass, Answer the Horn inside 3 s) need a press while moving.]
4. **S4: Leaving while your crown is held open** (Catch the Crown, Run Them Down) ends the reign for everyone.
   - That closes the "leave to dodge the loss" hole, but a real disconnect in those seconds costs the whole crew the run.
   - [Keep it. The window is a few seconds, the cards are `later`, and the alternative is an exploit.]
5. **S5: Should Strongbox join `crown_saver`?** It turns stash coins into crown saves, up to 8 a night. Spare Gold's solo fallback is the same idea.
   - [Yes. It changes the loss condition, and it already prints Tithe +5 for that reason.]
6. **S6: One Crown Between Us.** It changes who can build. Is it in the pool (`crown_saver`, later), or a Greedmark-style dare taken with a Surge?
   - [A Greedmark-style dare. It changes the whole run's shape, and a price makes that a choice the crew makes on purpose.]

---

## 11. Built (2026-12-13, first co-op writs)

S1-S6 run on the recommendations; they are DECISIONS-2026-12-12 items 18-23. The pure rules are in `crates/kmp-coinfall/src/crew.rs`, with numbers and unit tests. The game side is in `crates/kmp-loader/src/coinfall/crew.rs`: the host sweep, the owner's own monarch and the cues.

**Engine.**
- `Banner::Kin` (axis Monarch). A Kin writ must be `multiplayer_only`, which the validator checks. Kin ranks count toward the Crown's Edge, like Saddle and Camp.
- One verb, `verb = "crew"` with `kind`. Its effects come from the loader, keyed by the kind. A crew writ cannot be endless.
- Field windows in `field_plans`:
  - Kin Raised near a crewmate (within 8 u): steed stamina ×0.9 in its cap groups.
  - Two-Crown Siege under way: knight portal damage ×1.5 in `knight_portal_damage`.
  - Hue and Cry while answering: steed speed ×1.25-1.4 and no run drain. This is outside the caps, like other short windows.
- `Reign::open_crew_crown` gives Two-Crown Siege its repeating crew Crown screen (K21).
- Common Purse alone: +15 stash, through `stash_plan`.

**Step 0: the host hit notice (K17/K25).** `Player.OnReceiveDamageHandler` runs only on the host for a client's monarch (run-1797208798).
- The client tells the host its stash count with `STASH`.
- In its pre-hook, the host spends that client's Strongbox armour into the host's copy of the wallet. That the hit then knocks out those coins is not proven live yet.
- The host then sends the owner `HIT {lost, armour}`. The owner books the armour and stops its own refill for 5 s, as a local hit does.
- Every hit the host sees also goes into a queue for Hue and Cry and Lead Rein.
- Kin Full ("shoulder to shoulder") is built in the same pre-hook. The first hit of a night, taken with coins in the purse and a crewmate within 6 u, skips the game's hit handler.

**The signal (S3, K1, K24).**
- Settings: `[coinfall] signal_key = "q"` and `signal_pad = "l3"`.
- The press checks, in order:
  - focus;
  - the Mods screen;
  - an open draft (the press is dropped);
  - a 1 s cooldown;
  - that the game is in play.
- The steed rears through `Player.Rear(true)`, the game's own animation on every screen. The owner sends `SIGNAL`; on the host it resolves locally.
- The host reads the context with `crew::resolve`. The order is: shake off followers, Raise the Roof, Rook Post at a perch, hitch behind a walking crewmate, walk home alone outside the walls, nothing.
- The paired 1 s wait of K24 is not needed yet: none of the paired cards (Changeling, Answer the Horn) is built.

**Messages.** These are new kinds on `MOD_RELIABLE`, all under the 1 KB limit except `CREW`, which a full crew can push past it and which may use the larger body. `POOL`, `CREW` and `STASH` are sent again every 5 s:

| Kind | Name | Direction | Purpose |
|---|---|---|---|
| 6 | `STASH` | client → host | stash coins, capacity, coins caught into the pool, coins that ever fell from the bag |
| 7 | `POOL` | host → owner | pool count, capacity, room, own balance |
| 8 | `CREW` | host → all | open alarm, perched rooks, rooks in flight, siege and roof crowns, reins, steeds walking home; sent on a change, once a second while a timer runs |
| 9 | `SIGNAL` | client → host | the signal was pressed |
| 10 | `HIT` | host → owner | coins lost, armour spent, and what the host left in the purse |
| 11 | `SEND` | client → host | a rook's load |
| 12 | `LEVY` | host → owner | coins to take from the owner's purse |
| 13 | `LEVIED` | owner → host | what was taken for a `LEVY`; the host takes it only from the seat it asked, up to what it asked |
| 14 | `LET` | owner → host | the follower let go of the rein |

`PAY` gained `sparkle`, which plays the bag's own `PlayUpgradeEffect`.

**Cards built** (`mods/coinfall/cards`, all `multiplayer_only`, launch set unless noted):

| # | Writ | What runs | Cue |
|---|---|---|---|
| 142 | Common Purse (`shared_saddlebags`) | Host pool in the camp's caps (sidecar). The pool's capacity is the sum of `stash_plan` capacities, so Deep Pockets counts. Catches go STASH up and POOL down, against the room the host sent; an overfill comes back by PAY. Refills are one batched PAY per purse at 30 or less, up to 35, within the draw limit `15 + 5·island` a day, never by night or within 5 s of a hit. Strongbox armour spends only the owner's own balance (deposits less draws). Press takes only what overflows the pool. A leaver's share goes to the bench under their name, and a returner brings it back. When the writ ends, the pool goes back to the purses. | The game's `coin_spin_0` sprite, the pool count in our 3×5 digits, and a 2-px tie with one copper pixel per monarch, in the bottom-left corner (the draft badge has the top-left one) |
| 150 | Rook Post | The signal at a tower (seal 2: a wall too) inside the borders, more than 4 u from the castle, opens a 4 s perch (10/15 coins, 40 a day, 8 s between sends). While it is open the rook takes a coin from the purse every 0.4 s (the game's pay cadence) as long as the monarch stands, and riding off more than 1.5 u sends it early. This changed from the draft's "drop coins into it" after the live run: every tower is a payable, so the pay key there pays the tower, not the rook. A coin dropped with nothing to pay still goes in (`Player.TryDropCurrency` pre-hook). The Common Purse does not refill a purse while a rook takes from it. The host flies them to the nearest crewmate ahead (`rook_to`) at 14 u/s. By night, outside the walls, 1 in 4 is lost to Greed. Alone, the coins go into the sender's own stash, with the rest at the castle. | Our own 7×5 rook (two wing frames at 8 fps, the dark text palette) over the steed with the coins in it in our digits, flying across at 70% of the screen with a copper glint; the bag's sparkle on arrival |
| 151 | Raise the Roof | Two crowned monarchs (one alone) within 4 u of a build under way, then a signal (found from its `Scaffolding`: the game switches the building itself off until it is done, so a search for live buildings misses it): `ForceComplete()` and `SendConstructionCompleteRPC()`, the pair the game's own last hammer blow runs (`ForceComplete` alone tells no client). Limit 3 a day (5 with seal 2). | The game's crown sprite, one per monarch at the build |
| 152 | Even Keel | At landfall and the winter turn, after that event's top-ups: levies the richest above the mean by at most 20 each (`LEVY`/`LEVIED`, 3 s wait) and pays the poorest up toward the mean. It mints nothing. Alone: a top-up to 12 at landfall. | The bag's sparkle on every purse paid |
| 154 | Hue and Cry | A hit that costs coins opens an alarm on the host: 10 s (15 with seal 2). There is a 20 s gap per victim and 8 s for the whole crew (K13). A crewmate moving toward the victim gets the speed window. | A 3×7 "!" in the gem's red, blinking at 2.5 Hz over the struck monarch |
| 156 | Two-Crown Siege | A host sweep counts monarchs within 15 u of a portal: `max(2, ⌈N/3⌉)`, or 1 alone. That crowd gets knight portal damage ×1.5. When the portal crumbles with the crowd within 20 u, the crew gets a Crown screen (`open_crew_crown`), once an island. | Crown pips over the portal, one per monarch counted |
| 159 | Lead Rein | A signal right behind a walking crewmate (2 u, at most 2 followers) hitches. The follower's input is steered from `UpdateActionState` toward 1.5 u behind the leader. A held direction of its own (300 ms) lets go, sending `LET`. The rein breaks past 6 u, on a hit, or outside the walls at night. The leader's signal shakes followers off for 60 s. A led steed does not tire. When the leader's purse drops and then stays quiet for 1.5 s, the follower's purse pays it back, as far as the purse really lost them (its net loss over the run), unless a spilling bag, a toss, a hit, a rook or a levy took the coins: `LEVY` then `PAY`, at most 30 a day, keeping the follower at 6 or more (K20). Alone, the signal outside the walls walks the steed home. | A 1-px stepped leather rope with 1-2 px of sag, from the follower to the leader |

**Parked, with reasons:**
- **#166 Changeling Crowns** (card written, `set = "later"`, `playable` refuses it): it needs the oath (sworn partners, §2.7), which is not built.
- **#143 Ragged Riders** (step 4): needs V8, which pass 2 parked. That is a host sweep that despawns and respawns vagrants, a `RIDERS` message and a rider sprite on the steed.
- **#144 Poorhouse** (step 4): needs V9 `promote` (turn a vagrant into a peasant), which is designed and not wired, and V8 to bring the vagrants in.
- **Raise the Roof's +0.2 wall bonus** (`bonusHitPointsMultiplier` per wall, not reapplied) is not built. The wall bonus we have is one number for every wall (the `Wall.GetTotalMaxHitPoints` hook). This needs a write to the one wall a finished site turns into, and nothing finds that wall yet.
- **Even Keel's coin arc** between purses: needs a message naming who gave and who got, and a coin sprite flown between two world points. Only the sparkle is shown.
- **The day caps of Rook Post and Lead Rein** are kept by seat, so a player who takes another's seat the same day takes over its caps. The Common Purse ledgers go by name.
- **Hue and Cry's flash on the off-screen markers:** the `offscreen` mod has no call through which another mod can flash a marker. Only the "!" over the struck monarch is shown.
- **Lead Rein's extra drain on the leader** (×1.15 a follower, `REIN_DRAIN`) is not applied: the field windows know nothing of who leads whom, so it needs a follower count in `Now`. Only the led steed's rest is built.
- **Golden Thread** (#169) is not built, so its place in the overflow chain is untested.
- **K24's paired-signal wait:** no paired card is built yet.
