//! Coinfall: the draft-a-writ mode (docs/design/AUGMENTS.md, names per DECISIONS-2026-12-11).
//!
//! Pure Rust, no game code and no IO beyond reading writ files:
//! - [`toml`]: the small TOML subset writ files use;
//! - [`card`]: the writ schema and per-file validator (build step C1);
//! - [`pack`]: a folder of writs checked as a set;
//! - [`rng`], [`rules`], [`engine`]: the draft engine (build step C2): seeded RNG, tier
//!   sequences, pity, gates, pulled/wild slots, rerolls, gamble, banish, seals (writs kept
//!   for the whole reign, sealed writs stacking up to their cap groups, standing writs for
//!   ever), exclusions, banner counting and the Tithe pip maths;
//! - [`snapshot`]: a reign as plain data for the sidecar;
//! - [`vote`]: the crew's coin vote on a kingdom screen;
//! - [`effects`]: what the held writs, Banner thresholds and ranks add up to for one monarch
//!   right now, as one plan per game field and a list of event payouts (the loader applies it).
//!
//! The `coinfall-sim` binary prints offer distributions over many simulated reigns.
//! Game hooks live elsewhere (C3 onward). Applying a `field_mul` to an int field (for
//! example `Wall.repairRate`) is the reapply service's job (C4); it should round half up.

pub mod card;
pub mod crew;
pub mod effects;
pub mod engine;
pub mod fishing;
pub mod gold;
pub mod pack;
pub mod ragged;
pub mod rng;
pub mod rules;
pub mod snapshot;
pub mod toml;
pub mod vote;

/// The repo's own launch pack, relative to this crate.
pub fn default_cards_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/coinfall/cards")
}

#[cfg(test)]
mod pack_tests {
    use crate::card::{Banner, FieldTable, Seals, SetKind, Tier};
    use crate::pack::{load_dir, summarize};

    /// Validates every file in mods/coinfall/cards and checks the pack's shape: the original
    /// 24 launch writs of AUGMENTS §3.9, the content pass of 2026-12-12 (§3.10) and Coinfall
    /// pass 2 (docs/design/COINFALL-PASS-2.md: 21 cut, new coin writs).
    #[test]
    fn launch_pack_validates() {
        let pack = load_dir(&crate::default_cards_dir(), &FieldTable::builtin()).expect("read mods/coinfall/cards");
        for e in &pack.errors {
            eprintln!("error: {e}");
        }
        assert!(pack.is_ok(), "{} errors", pack.errors.len());
        assert_eq!(pack.cards.len(), 103);
        let s = summarize(&pack.cards, SetKind::Launch);
        assert_eq!(s.total, 98);
        assert_eq!(summarize(&pack.cards, SetKind::Later).total, 5);
        let b = |x: Banner| s.by_banner.get(&x).copied().unwrap_or(0);
        assert_eq!(
            (b(Banner::Yew), b(Banner::Sheaf), b(Banner::Bastion), b(Banner::Saddle), b(Banner::Camp), b(Banner::Bounty), b(Banner::Kin)),
            (10, 16, 9, 21, 8, 11, 8)
        );
        assert_eq!(s.greedmarks, 12);
        assert_eq!(s.crowns, 8);
        assert_eq!(s.personal, 31);
        let crowns: Vec<&str> = pack.cards.iter().filter(|c| c.tier == Tier::Crown).map(|c| c.id.as_str()).collect();
        assert_eq!(
            crowns,
            vec![
                "ashen_vigil",
                "bowyers_charter",
                "golden_grove",
                "oath_of_spear_and_shield",
                "royal_muster",
                "siegebreakers_charter",
                "strongbox",
                "tithe_barn"
            ]
        );
        let w = |id: &str| pack.card(id).unwrap().power_weight;
        assert_eq!((w("tithe_barn"), w("royal_muster"), w("greeds_wager")), (15, 5, 0));
        assert_eq!(w("ashen_vigil"), 15);
        assert_eq!((w("fletchers_due"), w("moonspoil"), w("bowyers_charter")), (3, 6, 10));

        // Seals pass (2026-12-12): 18 standing writs (8 for personal screens, 10 for the crew),
        // 33 capped sealed writs, 35 unique, in the launch set. Spill pass: Busy Hearths stands,
        // and 5 new standing Gems (#132-136) give each screen class its own tier late on.
        let launch: Vec<_> = pack.cards.iter().filter(|c| c.set == SetKind::Launch).collect();
        let standing = launch.iter().filter(|c| c.seals.is_endless()).count();
        let capped = launch.iter().filter(|c| matches!(c.seals, Seals::Max(_))).count();
        // Crew writs (COINFALL-COOP-CARDS, 2026-12-13): 3 capped (seals 2), 4 unique.
        assert_eq!((standing, capped, launch.len() - standing - capped), (23, 36, 39));
        assert_eq!(crate::pack::standing_supply(&pack.cards, Some(SetKind::Launch)), (10, 13));
        assert!(crate::pack::standing_supply_issues(&pack.cards, Some(SetKind::Launch)).is_empty());
        assert!(crate::pack::standing_supply_issues(&pack.cards, None).is_empty());
        let s = |id: &str| pack.card(id).unwrap().seals;
        assert_eq!((s("fletchers_due"), s("keen_blades"), s("dawn_alms")), (Seals::Max(2), Seals::Max(3), Seals::Max(2)));
        assert_eq!(s("stand_fast"), Seals::Endless { fade: 0.5 });
        assert!(pack.cards.iter().filter(|c| matches!(c.tier, Tier::Crown | Tier::Greedmark)).all(|c| c.seals.is_unique()));
    }

    /// Spill and Might (AUGMENTS §2.5) over a long reign with the launch pack: 30 islands at 1 and
    /// 4 players, no personal or crew screen ever needs a fallback-tier card (the standing supply
    /// holds), no screen is empty, Might rises on every island from island 4 and every pick adds
    /// a full printed effect's weight to `P_card` (it rises on every island too).
    #[test]
    fn launch_pack_keeps_growing_for_30_islands() {
        use crate::engine::{Choice, Owner, Reign, ScreenTier, SlotKind};
        use crate::rng::Rng;
        use crate::rules::{Rules, Step};
        let pack = load_dir(&crate::default_cards_dir(), &FieldTable::builtin()).expect("read mods/coinfall/cards");
        for players in [1usize, 4] {
            // One reign wobbles by a few percent: the pace is read over ten of them.
            let (mut early, mut late) = (0.0, 0.0);
            for seed in 0..10 {
                let mut r = Reign::new(pack.cards.clone(), players, Step::Dusk, 7 + seed, Rules { set: Some(SetKind::Launch), ..Rules::default() });
                let mut rng = Rng::new(11 + seed);
                let (mut might, mut p_card) = (Vec::new(), Vec::new());
                for _ in 0..30 {
                    r.start_island();
                    for _ in 0..6 {
                        r.dawn(true);
                        r.open_draft();
                        let mut guard = 0;
                        while let Some(s) = r.screens().first().cloned() {
                            guard += 1;
                            assert!(guard < 1000, "screens never closed");
                            assert!(!s.offers.is_empty(), "island {}: an empty screen", r.island());
                            if s.tier != ScreenTier::Crown {
                                assert!(
                                    s.offers.iter().all(|o| o.kind != SlotKind::Fill),
                                    "{players}p island {}: a {:?} screen needed a fallback card",
                                    r.island(),
                                    s.tier
                                );
                            }
                            let held: Vec<usize> = (0..s.offers.len())
                                .filter(|k| {
                                    r.card(s.offers[*k].card).banners.iter().any(|b| match s.owner {
                                        Owner::Player(p) => r.player_count(p, *b) > 0,
                                        Owner::Crew => r.kingdom_count(*b) > 0,
                                    })
                                })
                                .collect();
                            let k = if !held.is_empty() && rng.f64() < 0.7 { held[rng.below(held.len())] } else { rng.below(s.offers.len()) };
                            r.pick(s.id, Choice::Offer(k)).expect("valid pick");
                        }
                    }
                    might.push(r.might_total());
                    p_card.push(r.p_card());
                }
                for i in 1..30 {
                    assert!(p_card[i] > p_card[i - 1], "{players}p: P_card flat at island {}", i + 1);
                    // Might is what repeats spill. With 98 launch writs one reign in 20 still meets
                    // no repeat on island 3 (gold cards, 2026-12-15); from island 4 all do.
                    if i >= 3 {
                        assert!(might[i] > might[i - 1], "{players}p: Might flat at island {}", i + 1);
                    }
                }
                // linear, not converging: the last ten islands add at least as much as islands 6-15
                early += p_card[14] - p_card[4];
                late += p_card[29] - p_card[19];
            }
            assert!(late >= 0.9 * early, "{players}p: islands 21-30 add {late}, islands 6-15 {early}");
        }
    }
}
