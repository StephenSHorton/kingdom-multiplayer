//! coinfall-sim: offline distributions of Coinfall drafts over many simulated reigns
//! (AUGMENTS §5.6 `coinfall.sim`, build step C2). No game needed.
//!
//!   coinfall-sim [--runs N] [--players N] [--step 0-5] [--islands N] [--seed N] [--cards DIR]
//!                [--set all|launch|later]
//!
//! `key=value` works too (handy where a shell eats `--`). The crew policy is simple and
//! scripted: take a held-Banner writ when offered, use the free reroll on a card of an
//! unheld Banner half the time, gamble a gem now and then, take a Greedmark a third of the
//! time, skip only an empty screen. World facts (statues, portals, walls) are random.
//! `--set` drafts only that set (default all: every writ in the folder). Every pick is kept
//! for the reign (no hand cap since 2026-12-12); a held sealed writ drawn again gains a seal.
//! Per island the report shows how full screens are, how many picks were new writs versus
//! seals on held ones, and the power curve (`P_card`).

use kmp_coinfall::card::{Deity, FieldTable, SetKind};
use kmp_coinfall::engine::{Choice, Owner, Reign, ScreenTier, SlotKind, Threshold, World};
use kmp_coinfall::rng::Rng;
use kmp_coinfall::rules::{Branch, Rules, Step};
use std::collections::BTreeMap;

struct Args {
    runs: u64,
    players: usize,
    step: Step,
    islands: u32,
    seed: u64,
    cards: std::path::PathBuf,
    set: Option<SetKind>,
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args { runs: 2000, players: 2, step: Step::Dusk, islands: 3, seed: 1, cards: kmp_coinfall::default_cards_dir(), set: None };
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < raw.len() {
        let (k, v) = if let Some((k, v)) = raw[i].split_once('=') {
            (k.trim_start_matches('-').to_string(), v.to_string())
        } else {
            let k = raw[i].trim_start_matches('-').to_string();
            if k == "help" || k == "h" {
                return Err(String::new());
            }
            i += 1;
            (k, raw.get(i).cloned().ok_or_else(|| format!("missing value for {}", raw[i - 1]))?)
        };
        let bad = |what: &str| format!("bad {what}: {v}");
        match k.as_str() {
            "runs" => a.runs = v.parse().map_err(|_| bad("runs"))?,
            "players" => a.players = v.parse().ok().filter(|p| (1..=12).contains(p)).ok_or_else(|| bad("players (1-12)"))?,
            "step" => a.step = v.parse().ok().and_then(Step::from_index).ok_or_else(|| bad("step (0-5)"))?,
            "islands" => a.islands = v.parse().ok().filter(|n| (1..=40).contains(n)).ok_or_else(|| bad("islands (1-40)"))?,
            "seed" => a.seed = v.parse().map_err(|_| bad("seed"))?,
            "cards" => a.cards = v.into(),
            "set" => {
                a.set = match v.as_str() {
                    "all" => None,
                    o => Some(SetKind::parse(o).ok_or_else(|| bad("set (all, launch, later)"))?),
                }
            }
            _ => return Err(format!("unknown option {k}")),
        }
        i += 1;
    }
    Ok(a)
}

#[derive(Default)]
struct ScreenStats {
    screens: u64,
    offers: u64,
    short: u64,
    empty: u64,
    with_fill: u64,
}

impl ScreenStats {
    fn add(&mut self, offers: usize, size: usize, fills: usize) {
        self.screens += 1;
        self.offers += offers as u64;
        self.short += u64::from(offers < size);
        self.empty += u64::from(offers == 0);
        self.with_fill += u64::from(fills > 0);
    }
    fn line(&self, name: &str) {
        let n = self.screens.max(1) as f64;
        println!(
            "  {name:<16} {:>8} screens  {:>4.2} cards/screen  short {:>5.1}%  empty {:>5.1}%  with a fallback card {:>5.1}%",
            self.screens,
            self.offers as f64 / n,
            100.0 * self.short as f64 / n,
            100.0 * self.empty as f64 / n,
            100.0 * self.with_fill as f64 / n
        );
    }
}

#[derive(Default)]
struct Stats {
    // (island, draft index) -> [copper, gem, crown] counts of crew screens from regular drafts
    tiers: BTreeMap<(u32, u32), [u64; 3]>,
    personal: ScreenStats,
    crew: ScreenStats,
    // island -> personal / crew screens (Crown screens excluded) on that island
    personal_by_island: BTreeMap<u32, ScreenStats>,
    crew_by_island: BTreeMap<u32, ScreenStats>,
    crown: ScreenStats,
    bonus_screens: u64,
    greedmark_offered: u64,
    greedmark_eligible: u64,
    greedmark_taken: u64,
    gem_within_3: u64,
    islands: u64,
    max_copper_streak: BTreeMap<u32, u64>,
    picks: BTreeMap<String, u64>,
    rerolls: u64,
    reroll_coins: u64,
    gambles: u64,
    banishes: u64,
    skips: u64,
    director_events: u64,
    raised: BTreeMap<String, u64>,
    full: BTreeMap<String, u64>,
    // per island end: sums
    kingdom_weight: BTreeMap<u32, f64>,
    p_card: BTreeMap<u32, f64>,
    tithe_pips: BTreeMap<u32, f64>,
    kingdom_writs: BTreeMap<u32, f64>,
    personal_weight: BTreeMap<u32, f64>,
    personal_writs: BTreeMap<u32, f64>,
    personal_seals: BTreeMap<u32, f64>,
    kingdom_seals: BTreeMap<u32, f64>,
    // island -> (picks, picks that added a seal to a held writ, picks of a standing writ)
    pick_kinds: BTreeMap<u32, [u64; 3]>,
    // island -> (writ picks, sum of effect added in printed effects, sum of weight added);
    // Greedmarks (one-shot rewards, weight 0) are left out.
    pick_value: BTreeMap<u32, (u64, f64, f64)>,
    // island -> sums over reigns of the field power realized (after fade and cap groups) and of
    // the spill (what fields could not carry), in printed effects, at the island's end
    realized: BTreeMap<u32, f64>,
    spilled: BTreeMap<u32, f64>,
    // island -> (personal/crew screens, with a fallback card); Crown screens by island likewise
    fill_by_island: BTreeMap<u32, (u64, u64)>,
    // island -> sum of Might over every Banner and holder (power points)
    might: BTreeMap<u32, f64>,
    // Banner -> sum over reigns of the Banner rank at the reign's end (kingdom, or the best
    // player's for Saddle)
    ranks: BTreeMap<String, f64>,
    crown_by_island: BTreeMap<u32, (u64, u64)>,
}

fn main() {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            if !e.is_empty() {
                eprintln!("coinfall-sim: {e}");
            }
            eprintln!(
                "usage: coinfall-sim [--runs N] [--players N] [--step 0-5] [--islands N] [--seed N] [--cards DIR] [--set all|launch|later]"
            );
            std::process::exit(2);
        }
    };
    let pack = match kmp_coinfall::pack::load_dir(&args.cards, &FieldTable::builtin()) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("coinfall-sim: cannot read {}: {e}", args.cards.display());
            std::process::exit(2);
        }
    };
    for e in &pack.errors {
        eprintln!("coinfall-sim: invalid writ {e}");
    }
    if !pack.is_ok() {
        std::process::exit(1);
    }
    let pool = pack.cards.iter().filter(|c| args.set.is_none_or(|s| c.set == s)).count();
    for w in kmp_coinfall::pack::standing_supply_issues(&pack.cards, args.set) {
        eprintln!("coinfall-sim: warning: {w}");
    }
    let mut st = Stats::default();
    for run in 0..args.runs {
        simulate(&args, pack.cards.clone(), args.seed.wrapping_mul(1_000_003).wrapping_add(run), &mut st);
    }
    report(&args, pool, &st);
}

fn simulate(args: &Args, cards: Vec<kmp_coinfall::card::Card>, seed: u64, st: &mut Stats) {
    let mut r = Reign::new(cards, args.players, args.step, seed, Rules { set: args.set, ..Rules::default() });
    let mut world_rng = Rng::new(seed ^ 0x5EED_0F_C01F);
    let mut gems = vec![0u32; args.players + 1];
    let mut max_streak = 0;
    for _ in 0..args.islands {
        r.start_island();
        let mut world = World::default();
        // Statues already woken carry over; each island may wake more.
        world.statues = r.world.statues.clone();
        for d in [Deity::Archer, Deity::Farmer, Deity::Knight, Deity::Worker, Deity::Pike] {
            if world_rng.f64() < 0.15 {
                world.statues.insert(d);
            }
        }
        world.hermit_housed = r.world.hermit_housed || world_rng.f64() < 0.3;
        r.world = world;
        let drafts = 5 + world_rng.below(3) as u32;
        let mut gem_seen = false;
        for d in 0..drafts {
            if d >= 2 && world_rng.f64() < 0.25 {
                r.world.portal_destroyed = true;
            }
            for g in gems.iter_mut() {
                if world_rng.f64() < 0.25 {
                    *g += 1;
                }
            }
            let bonus = r.dawn(world_rng.f64() < 0.6);
            st.bonus_screens += bonus.len() as u64;
            let ids = r.open_draft();
            max_streak = max_streak.max(r.copper_streak());
            // The crew screen is the last id: record the draft's tier there.
            let crew = r.screen(*ids.last().unwrap()).unwrap();
            let t = match crew.tier {
                ScreenTier::Copper => 0,
                ScreenTier::Gem => 1,
                ScreenTier::Crown => 2,
            };
            if d < 3 && ids.iter().any(|id| r.screen(*id).unwrap().tier != ScreenTier::Copper) {
                gem_seen = true;
            }
            st.tiers.entry((r.island().min(3), d.min(6))).or_default()[t] += 1;
            resolve_all(&mut r, &mut world_rng, &mut gems, st);
        }
        st.islands += 1;
        st.gem_within_3 += u64::from(gem_seen);
        let i = r.island();
        let n = r.players() as f64;
        *st.personal_weight.entry(i).or_default() += (0..r.players()).map(|p| r.personal_weight(p) as f64).sum::<f64>() / n;
        *st.personal_writs.entry(i).or_default() += (0..r.players()).map(|p| r.hand(p).len() as f64).sum::<f64>() / n;
        *st.personal_seals.entry(i).or_default() += (0..r.players()).map(|p| r.player_seals(p) as f64).sum::<f64>() / n;
        *st.kingdom_seals.entry(i).or_default() += r.kingdom_seals_total() as f64;
        *st.kingdom_weight.entry(i).or_default() += r.kingdom_weight() as f64;
        *st.p_card.entry(i).or_default() += r.p_card();
        *st.tithe_pips.entry(i).or_default() += r.kingdom_tithe_pips(Branch::Band) as f64;
        *st.kingdom_writs.entry(i).or_default() += r.kingdom().len() as f64;
        *st.realized.entry(i).or_default() += r.realized_total();
        *st.spilled.entry(i).or_default() += r.spill_total();
        *st.might.entry(i).or_default() += r.might_total();
    }
    for b in kmp_coinfall::card::Banner::ALL {
        let rank = if *b == kmp_coinfall::card::Banner::Saddle {
            (0..r.players()).map(|p| r.rank(Owner::Player(p), *b) + r.rank(Owner::Crew, *b)).max().unwrap_or(0)
        } else {
            r.rank(Owner::Crew, *b) + (0..r.players()).map(|p| r.rank(Owner::Player(p), *b)).max().unwrap_or(0)
        };
        *st.ranks.entry(b.name().into()).or_default() += rank as f64;
    }
    *st.max_copper_streak.entry(max_streak).or_default() += 1;
    for b in kmp_coinfall::card::Banner::ALL {
        let count = if *b == kmp_coinfall::card::Banner::Saddle {
            (0..r.players()).map(|p| r.player_count(p, *b)).max().unwrap_or(0)
        } else {
            r.kingdom_wide(*b)
        };
        match r.threshold(count) {
            Threshold::Raised => *st.raised.entry(b.name().into()).or_default() += 1,
            Threshold::Full => {
                *st.raised.entry(b.name().into()).or_default() += 1;
                *st.full.entry(b.name().into()).or_default() += 1;
            }
            Threshold::None => {}
        }
    }
}

/// Plays every open screen until none is left (bonus screens opened on the way included).
fn resolve_all(r: &mut Reign, rng: &mut Rng, gems: &mut [u32], st: &mut Stats) {
    let island = r.island();
    let mut guard = 0;
    while let Some(s) = r.screens().first().cloned() {
        guard += 1;
        assert!(guard < 1000, "screens never closed");
        let gi = match s.owner {
            Owner::Player(p) => p,
            Owner::Crew => gems.len() - 1,
        };
        if s.tier != ScreenTier::Crown && !s.opening {
            st.greedmark_eligible += 1;
            st.greedmark_offered += u64::from(s.greedmark.is_some());
        }
        let size_stats = match (s.tier, s.owner) {
            (ScreenTier::Crown, _) => &mut st.crown,
            (_, Owner::Crew) => &mut st.crew,
            _ => &mut st.personal,
        };
        let fills = s.offers.iter().filter(|o| o.kind == SlotKind::Fill).count();
        size_stats.add(s.offers.len(), s.size, fills);
        let fb = if s.tier == ScreenTier::Crown { st.crown_by_island.entry(island).or_default() } else { st.fill_by_island.entry(island).or_default() };
        fb.0 += 1;
        fb.1 += u64::from(fills > 0);
        match (s.tier, s.owner) {
            (ScreenTier::Crown, _) => {}
            (_, Owner::Crew) => st.crew_by_island.entry(island).or_default().add(s.offers.len(), s.size, fills),
            _ => st.personal_by_island.entry(island).or_default().add(s.offers.len(), s.size, fills),
        }

        // Gamble a gem now and then on a non-Crown screen.
        if s.tier != ScreenTier::Crown && gems[gi] > 0 && rng.f64() < 0.3 && r.gamble(s.id).is_ok() {
            gems[gi] -= 1;
            st.gambles += 1;
        }
        let s = r.screen(s.id).unwrap().clone();
        let holds = |r: &Reign, card: usize| -> bool {
            r.card(card).banners.iter().any(|b| match s.owner {
                Owner::Player(p) => r.player_count(p, *b) > 0,
                Owner::Crew => r.kingdom_count(*b) > 0,
            })
        };
        // Free reroll on a card of an unheld Banner, half the time.
        if r.reroll_price(s.owner).coins == 0 && rng.f64() < 0.5 {
            if let Some(k) = s.offers.iter().position(|o| !holds(r, o.card)) {
                if let Ok(c) = r.reroll(s.id, k) {
                    st.rerolls += 1;
                    st.reroll_coins += c.coins as u64;
                }
            }
        }
        // Banish a card off-plan rarely.
        if gems[gi] > 1 && rng.f64() < 0.05 && !s.offers.is_empty() && r.banish(s.id, 0).is_ok() {
            gems[gi] -= 1;
            st.banishes += 1;
        }
        let s = r.screen(s.id).unwrap().clone();
        let choice = if s.greedmark.is_some() && rng.f64() < 0.33 {
            Some(Choice::Greedmark)
        } else if s.offers.is_empty() {
            None
        } else {
            let held: Vec<usize> = (0..s.offers.len()).filter(|k| holds(r, s.offers[*k].card)).collect();
            Some(Choice::Offer(if !held.is_empty() && rng.f64() < 0.7 {
                held[rng.below(held.len())]
            } else {
                rng.below(s.offers.len())
            }))
        };
        let Some(choice) = choice else {
            r.skip(s.id).unwrap();
            st.skips += 1;
            continue;
        };
        let res = r.pick(s.id, choice).expect("policy picks are valid");
        let kinds = st.pick_kinds.entry(island).or_default();
        kinds[0] += 1;
        kinds[1] += u64::from(res.seals > 1);
        kinds[2] += u64::from(r.card(res.card).seals.is_endless());
        let c = r.card(res.card);
        if c.tier != kmp_coinfall::card::Tier::Greedmark {
            let v = st.pick_value.entry(island).or_default();
            v.0 += 1;
            v.1 += c.seals.strength(res.seals) - c.seals.strength(res.seals - 1);
            v.2 += c.seals.seal_weight(c.power_weight, res.seals) as f64;
        }
        if choice == Choice::Greedmark {
            st.greedmark_taken += 1;
        }
        st.director_events += res.director.len() as u64;
        st.bonus_screens += res.opened.len() as u64;
        *st.picks.entry(r.card(res.card).id.clone()).or_default() += 1;
    }
}

fn pct(x: Option<&(u64, u64)>) -> f64 {
    x.map_or(0.0, |(n, k)| 100.0 * *k as f64 / (*n).max(1) as f64)
}

fn report(a: &Args, ncards: usize, st: &Stats) {
    let runs = a.runs.max(1) as f64;
    println!(
        "coinfall-sim: {} reigns, {} player(s), step {} ({}), {} island(s), seed {}, {} writs (set {}) from {}",
        a.runs,
        a.players,
        a.step as u8,
        a.step.name(),
        a.islands,
        a.seed,
        ncards,
        a.set.map_or("all", |s| s.name()),
        a.cards.display()
    );
    println!("\nDraft tier by island and draft (the shared roll as the crew screen saw it; draft 7 = 7th or later):");
    println!("  {:<10} {:>6} {:>8} {:>8} {:>8}", "island.draft", "n", "copper%", "gem%", "crown%");
    for ((i, d), c) in &st.tiers {
        let n = (c[0] + c[1] + c[2]).max(1) as f64;
        let island = if *i >= 3 { "3+".to_string() } else { i.to_string() };
        println!(
            "  {:<10} {:>8} {:>8.1} {:>8.1} {:>8.1}",
            format!("{island}.{}", d + 1),
            c[0] + c[1] + c[2],
            100.0 * c[0] as f64 / n,
            100.0 * c[1] as f64 / n,
            100.0 * c[2] as f64 / n
        );
    }
    println!(
        "  islands with a Gem-or-better screen in the first 3 drafts: {:.1}%",
        100.0 * st.gem_within_3 as f64 / st.islands.max(1) as f64
    );
    print!("  longest Copper streak per reign:");
    for (k, v) in &st.max_copper_streak {
        print!("  {k}: {:.1}%", 100.0 * *v as f64 / runs);
    }
    println!();

    println!("\nScreens:");
    st.personal.line("personal");
    st.crew.line("crew");
    st.crown.line("crown");
    for (i, p) in &st.personal_by_island {
        let c = &st.crew_by_island[i];
        let (pn, cn) = (p.screens.max(1) as f64, c.screens.max(1) as f64);
        println!(
            "  island {:<3} personal {:>4.2} cards/screen, empty {:>5.1}%   crew {:>4.2} cards/screen, empty {:>5.1}%",
            i,
            p.offers as f64 / pn,
            100.0 * p.empty as f64 / pn,
            c.offers as f64 / cn,
            100.0 * c.empty as f64 / cn
        );
    }
    println!("  bonus Crown screens: {:.2} per reign", st.bonus_screens as f64 / runs);
    println!(
        "  Greedmark offered on {:.1}% of eligible screens, taken {:.2} per reign; director events {:.2} per reign",
        100.0 * st.greedmark_offered as f64 / st.greedmark_eligible.max(1) as f64,
        st.greedmark_taken as f64 / runs,
        st.director_events as f64 / runs
    );
    println!(
        "  per reign: rerolls {:.2} (coins {:.2}), gambles {:.2}, banishes {:.2}, skips {:.2}",
        st.rerolls as f64 / runs,
        st.reroll_coins as f64 / runs,
        st.gambles as f64 / runs,
        st.banishes as f64 / runs,
        st.skips as f64 / runs
    );

    println!("\nEnd of island (mean). seal% / stand%: share of that island's picks that sealed a held writ again / were standing writs.");
    println!("eff/pick: nominal effect a writ pick added that island, in printed effects (seal strength, before cap groups); wt/pick: weight it added.");
    println!("field/pick: field power the island's picks really added (after fade and cap groups); spill/pick: what fields could not carry");
    println!("(Might since the spill rule, AUGMENTS §2.5); fb%: personal and crew screens with a fallback-tier card; crown fb%: Crown screens with a Gem or Copper fill.");
    println!(
        "  {:<7} {:>8} {:>8} {:>8} {:>9} {:>9} {:>8} {:>8} {:>8} {:>7} {:>7} {:>9} {:>8} {:>10} {:>10} {:>6} {:>9} {:>8}",
        "island", "k.writs", "k.seals", "k.weight", "p.writs", "p.seals", "p.weight", "P_card", "pips", "seal%", "stand%", "eff/pick", "wt/pick", "field/pick", "spill/pick", "fb%", "crown fb%", "Might"
    );
    let mut prev = (0.0, 0.0);
    for (i, w) in &st.kingdom_weight {
        let k = st.pick_kinds.get(i).copied().unwrap_or_default();
        let picks = k[0].max(1) as f64;
        let v = st.pick_value.get(i).copied().unwrap_or_default();
        let vn = v.0.max(1) as f64;
        println!(
            "  {:<7} {:>8.1} {:>8.1} {:>8.1} {:>9.1} {:>9.1} {:>8.1} {:>8.1} {:>8.1} {:>7.1} {:>7.1} {:>9.2} {:>8.2} {:>10.2} {:>10.2} {:>6.1} {:>9.1} {:>8.1}",
            i,
            st.kingdom_writs[i] / runs,
            st.kingdom_seals.get(i).copied().unwrap_or(0.0) / runs,
            w / runs,
            st.personal_writs[i] / runs,
            st.personal_seals.get(i).copied().unwrap_or(0.0) / runs,
            st.personal_weight[i] / runs,
            st.p_card[i] / runs,
            st.tithe_pips[i] / runs,
            100.0 * k[1] as f64 / picks,
            100.0 * k[2] as f64 / picks,
            v.1 / vn,
            v.2 / vn,
            (st.realized[i] - prev.0) / v.0.max(1) as f64,
            (st.spilled[i] - prev.1) / v.0.max(1) as f64,
            pct(st.fill_by_island.get(i)),
            pct(st.crown_by_island.get(i)),
            st.might.get(i).copied().unwrap_or(0.0) / runs
        );
        prev = (st.realized[i], st.spilled[i]);
    }

    println!("\nBanner thresholds at the end of the reign (kingdom-wide; Saddle = best player):");
    for b in kmp_coinfall::card::Banner::ALL {
        let r = st.raised.get(b.name()).copied().unwrap_or(0);
        let f = st.full.get(b.name()).copied().unwrap_or(0);
        let rank = st.ranks.get(b.name()).copied().unwrap_or(0.0) / runs;
        println!("  {:<8} Raised {:>5.1}%  Full {:>5.1}%  rank past Full (mean) {:>5.1}", b.name(), 100.0 * r as f64 / runs, 100.0 * f as f64 / runs, rank);
    }

    println!("\nPick rate per reign, by writ:");
    let mut picks: Vec<(&String, &u64)> = st.picks.iter().collect();
    picks.sort_by(|x, y| y.1.cmp(x.1).then(x.0.cmp(y.0)));
    for (id, n) in picks {
        println!("  {:<26} {:>5.1}%", id, 100.0 * *n as f64 / runs);
    }
}
