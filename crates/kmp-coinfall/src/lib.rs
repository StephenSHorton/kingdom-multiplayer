//! Coinfall: the draft-a-writ mode (docs/design/AUGMENTS.md, names per DECISIONS-2026-12-11).
//!
//! Pure Rust, no game code and no IO beyond reading writ files:
//! - [`toml`]: the small TOML subset writ files use;
//! - [`card`]: the writ schema and per-file validator (build step C1);
//! - [`pack`]: a folder of writs checked as a set;
//! - [`rng`], [`rules`], [`engine`]: the draft engine (build step C2): seeded RNG, tier
//!   sequences, pity, gates, pulled/wild slots, rerolls, gamble, banish, seals (writs kept
//!   for the whole reign, sealed writs stacking up to their cap groups, standing writs for
//!   ever), exclusions, banner counting and the Tithe pip maths.
//!
//! The `coinfall-sim` binary prints offer distributions over many simulated reigns.
//! Game hooks live elsewhere (C3 onward). Applying a `field_mul` to an int field (for
//! example `Wall.repairRate`) is the reapply service's job (C4); it should round half up.

pub mod card;
pub mod engine;
pub mod pack;
pub mod rng;
pub mod rules;
pub mod toml;

/// The repo's own launch pack, relative to this crate.
pub fn default_cards_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/coinfall/cards")
}

#[cfg(test)]
mod pack_tests {
    use crate::card::{Banner, FieldTable, Seals, SetKind, Tier};
    use crate::pack::{load_dir, summarize};

    /// Validates every file in mods/coinfall/cards and checks the pack's shape: the original
    /// 24 launch writs of AUGMENTS §3.9 plus the content pass of 2026-12-12 (§3.10).
    #[test]
    fn launch_pack_validates() {
        let pack = load_dir(&crate::default_cards_dir(), &FieldTable::builtin()).expect("read mods/coinfall/cards");
        for e in &pack.errors {
            eprintln!("error: {e}");
        }
        assert!(pack.is_ok(), "{} errors", pack.errors.len());
        assert_eq!(pack.cards.len(), 100);
        let s = summarize(&pack.cards, SetKind::Launch);
        assert_eq!(s.total, 91);
        assert_eq!(summarize(&pack.cards, SetKind::Later).total, 9);
        let b = |x: Banner| s.by_banner.get(&x).copied().unwrap_or(0);
        assert_eq!(
            (b(Banner::Yew), b(Banner::Sheaf), b(Banner::Bastion), b(Banner::Saddle), b(Banner::Camp), b(Banner::Bounty)),
            (10, 13, 10, 24, 7, 12)
        );
        assert_eq!(s.greedmarks, 12);
        assert_eq!(s.crowns, 7);
        assert_eq!(s.personal, 26);
        let crowns: Vec<&str> = pack.cards.iter().filter(|c| c.tier == Tier::Crown).map(|c| c.id.as_str()).collect();
        assert_eq!(
            crowns,
            vec![
                "ashen_vigil",
                "bowyers_charter",
                "oath_of_spear_and_shield",
                "royal_muster",
                "royal_stable",
                "siegebreakers_charter",
                "tithe_barn"
            ]
        );
        let w = |id: &str| pack.card(id).unwrap().power_weight;
        assert_eq!((w("tithe_barn"), w("slow_mend"), w("royal_muster"), w("greeds_wager")), (15, 11, 5, 0));
        assert_eq!(w("ashen_vigil"), 15);
        assert_eq!((w("fletchers_due"), w("glancing_shafts"), w("bowyers_charter")), (3, 6, 10));

        // Seals pass (2026-12-12): 18 standing writs (8 for personal screens, 10 for the crew),
        // 33 capped sealed writs, 35 unique, in the launch set. Spill pass: Busy Hearths stands,
        // and 5 new standing Gems (#132-136) give each screen class its own tier late on.
        let launch: Vec<_> = pack.cards.iter().filter(|c| c.set == SetKind::Launch).collect();
        let standing = launch.iter().filter(|c| c.seals.is_endless()).count();
        let capped = launch.iter().filter(|c| matches!(c.seals, Seals::Max(_))).count();
        assert_eq!((standing, capped, launch.len() - standing - capped), (24, 32, 35));
        assert_eq!(crate::pack::standing_supply(&pack.cards, Some(SetKind::Launch)), (11, 13));
        assert!(crate::pack::standing_supply_issues(&pack.cards, Some(SetKind::Launch)).is_empty());
        assert!(crate::pack::standing_supply_issues(&pack.cards, None).is_empty());
        let s = |id: &str| pack.card(id).unwrap().seals;
        assert_eq!((s("fletchers_due"), s("keen_blades"), s("dawn_alms")), (Seals::Max(2), Seals::Max(3), Seals::Max(3)));
        assert_eq!(s("stand_fast"), Seals::Endless { fade: 0.5 });
        assert!(pack.cards.iter().filter(|c| matches!(c.tier, Tier::Crown | Tier::Greedmark)).all(|c| c.seals.is_unique()));
    }
}
