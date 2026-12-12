//! Coinfall: the draft-a-writ mode (docs/design/AUGMENTS.md, names per DECISIONS-2026-12-11).
//!
//! Pure Rust, no game code and no IO beyond reading writ files:
//! - [`toml`]: the small TOML subset writ files use;
//! - [`card`]: the writ schema and per-file validator (build step C1);
//! - [`pack`]: a folder of writs checked as a set;
//! - [`rng`], [`rules`], [`engine`]: the draft engine (build step C2): seeded RNG, tier
//!   sequences, pity, gates, pulled/wild slots, rerolls, gamble, banish, hand cap,
//!   exclusions, banner counting and the Tithe pip maths.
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
    use crate::card::{Banner, FieldTable, SetKind, Tier};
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
        assert_eq!(pack.cards.len(), 95);
        let s = summarize(&pack.cards, SetKind::Launch);
        assert_eq!(s.total, 86);
        assert_eq!(summarize(&pack.cards, SetKind::Later).total, 9);
        let b = |x: Banner| s.by_banner.get(&x).copied().unwrap_or(0);
        assert_eq!(
            (b(Banner::Yew), b(Banner::Sheaf), b(Banner::Bastion), b(Banner::Saddle), b(Banner::Camp), b(Banner::Bounty)),
            (10, 13, 9, 21, 7, 11)
        );
        assert_eq!(s.greedmarks, 12);
        assert_eq!(s.crowns, 7);
        assert_eq!(s.personal, 23);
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
    }
}
