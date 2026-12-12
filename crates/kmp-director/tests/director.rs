//! D2: unit and property tests for the planning code (DIFFICULTY.md §9.3 step 1 and the rules
//! it lists). Property tests are hand-rolled over seeded grids (no external crates).

use kmp_director::config::{self, e_n_default, tier, DirectorConfig, ERefCurve, TierId, E_REF_DEFAULT, E_REF_NO_CARD, E_REF_NO_CARD_NIGHTS, LADDER};
use kmp_director::night::{NightOutcome, NightType, Rhythm, Side};
use kmp_director::pips::{forecast_pips, tithe_pips, PIP_SIZE};
use kmp_director::power::{self, Army, Defence, Ema, Rarity};
use kmp_director::purchase::{self, Action, Axis, Kind, Modifier, PurchaseIn};
use kmp_director::rng::{Rng, Stream};
use kmp_director::threat::{self, Branch, Category, Dials, HeadcountRules, TargetIn};
use kmp_director::{plan_dawn, DawnIn};

fn cfg_at(t: TierId) -> DirectorConfig {
    DirectorConfig { tier: t, ..DirectorConfig::default() }
}

fn t0(cfg: &DirectorConfig, t: TierId, n: u32, players: u32, rd: f64, p_lag: f64) -> threat::Target {
    threat::target(cfg, tier(t), &E_REF_DEFAULT, TargetIn { n, e_n: e_n_default(players), rd, p_lag })
}

// ------------------------------------------------------------------ §9.3: d(T/P)/dP < 0

#[test]
fn more_power_is_always_relatively_easier() {
    for t in TierId::ALL {
        let cfg = cfg_at(t);
        for n in [1, 5, 11, 30, 61, 80, 120, 150, 200] {
            for players in [1, 2, 3, 6, 8] {
                let e = threat::expected_power(&E_REF_DEFAULT, n, e_n_default(players));
                let mut prev = f64::INFINITY;
                let mut prev_t = 0.0;
                // P from 0.05 E to 4 E: every follow branch, both kinks
                for i in 1..=400 {
                    let p = e * i as f64 / 100.0;
                    let tt = t0(&cfg, t, n, players, 1.0, p).t0;
                    let ratio = tt / p;
                    assert!(ratio < prev, "{t:?} n {n} N {players}: T/P rose at P {p}");
                    assert!(tt >= prev_t - 1e-12, "{t:?}: T fell as P rose");
                    prev = ratio;
                    prev_t = tt;
                }
            }
        }
    }
}

#[test]
fn every_follow_branch_has_slope_below_one() {
    for t in &LADDER {
        let cfg = cfg_at(t.id);
        for b in [Branch::Down, Branch::Floor, Branch::Up, Branch::Tail, Branch::Pinned] {
            let k = b.slope(&cfg, t);
            assert!((0.0..1.0).contains(&k), "{:?} {b:?} slope {k}", t.id);
        }
        // the band's slope is what DECISIONS 8 promised: 50-75% of a lucky build's extra power
        assert!((0.5..=0.75).contains(&t.k_up));
    }
}

// ------------------------------------------------------------------ §9.3: clamps

#[test]
fn follow_stays_in_its_clamps_and_is_continuous() {
    let mut rng = Rng::new(7);
    for t in &LADDER {
        let cfg = cfg_at(t.id);
        let mut prev = threat::follow(&cfg, t, 0.0).0;
        let mut r = 0.0;
        while r < 10.0 {
            r += 0.001;
            let (f, b) = threat::follow(&cfg, t, r);
            assert!(f >= t.floor - 1e-12 && f <= cfg.ceil_hard + 1e-12, "{:?} r {r}: follow {f}", t.id);
            assert!(f >= prev - 1e-12, "follow not monotone at r {r}");
            assert!(f - prev < 0.001 + 1e-9, "follow jumps at r {r} ({b:?})");
            prev = f;
        }
        // at r = 1 follow is exactly 1; at the knee it is ceil; far out it is ceil_hard
        assert_eq!(threat::follow(&cfg, t, 1.0), (1.0, Branch::Up));
        let knee = threat::r_knee(t);
        assert!((threat::follow(&cfg, t, knee).0 - t.ceil).abs() < 1e-12);
        assert_eq!(threat::follow(&cfg, t, 50.0), (cfg.ceil_hard, Branch::Pinned));
        assert_eq!(threat::follow(&cfg, t, 0.0), (t.floor, Branch::Floor));
        // random points land on the branch their r says
        for _ in 0..1000 {
            let r = rng.next_f64() * 8.0;
            let (_, b) = threat::follow(&cfg, t, r);
            let want = if r < 1.0 {
                if 1.0 + cfg.k_dn * (r - 1.0) < t.floor { Branch::Floor } else { Branch::Down }
            } else if r <= knee + 1e-12 {
                Branch::Up
            } else if t.ceil + cfg.k_tail * (r - knee) >= cfg.ceil_hard {
                Branch::Pinned
            } else {
                Branch::Tail
            };
            assert_eq!(b, want, "{:?} r {r}", t.id);
        }
    }
}

#[test]
fn director_spend_is_clamped() {
    let cfg = DirectorConfig::default();
    let mut rng = Rng::new(11);
    for _ in 0..10_000 {
        let t = rng.next_f64() * 2000.0;
        let w_v = rng.next_f64() * 4000.0 - 500.0; // includes a bad (negative) read
        let d = threat::director_spend(&cfg, t, w_v);
        assert!(d >= cfg.q_floor * t - 1e-9 && d <= 3.0 * t + 1e-9, "D {d} for T {t} W_v {w_v}");
    }
    // blood moon with W_v >= T still buys q_floor of quality
    assert_eq!(threat::director_spend(&cfg, 100.0, 500.0), 15.0);
    assert_eq!(threat::director_spend(&cfg, 100.0, 40.0), 60.0);
    assert_eq!(threat::director_spend(&cfg, 100.0, -1000.0), 300.0);
}

#[test]
fn pressure_slope_stops_at_n_cap_and_the_spine_keeps_following_e_ref() {
    let cfg = DirectorConfig::default();
    assert_eq!(cfg.n_cap, 80);
    for t in &LADDER {
        let slope = |n: u32| threat::s_tier(&cfg, t, &E_REF_DEFAULT, n) / config::e_ref_lookup(&E_REF_DEFAULT, n);
        // past n_cap only E_ref moves the spine: the slope part g^(n_cap - 1) is fixed
        for n in [80, 100, 150, 400, 540, 900] {
            assert!((slope(n) - slope(80)).abs() < 1e-9 * slope(80), "{n}");
        }
        assert!(slope(79) < slope(80) || t.g == 1.0);
        // and the spine keeps growing with a long reign's expected power
        assert!(threat::s_tier(&cfg, t, &E_REF_DEFAULT, 400) > threat::s_tier(&cfg, t, &E_REF_DEFAULT, 150));
        assert!(threat::s_tier(&cfg, t, &E_REF_DEFAULT, 900) > threat::s_tier(&cfg, t, &E_REF_DEFAULT, 540));
    }
}

// ------------------------------------------------------------------ §9.3: N counted once

#[test]
fn headcount_cancels_in_pressure() {
    for t in TierId::ALL {
        let cfg = cfg_at(t);
        for n in [3, 12, 30, 55, 80] {
            for r in [0.4, 0.8, 1.0, 1.3, 1.9, 3.0] {
                let base = {
                    let e = threat::expected_power(&E_REF_DEFAULT, n, e_n_default(2));
                    t0(&cfg, t, n, 2, 1.0, r * e).t0 / (r * e)
                };
                for players in 1..=8 {
                    let e = threat::expected_power(&E_REF_DEFAULT, n, e_n_default(players));
                    let x = t0(&cfg, t, n, players, 1.0, r * e);
                    let pressure = x.t0 / (r * e);
                    assert!((pressure / base - 1.0).abs() < 1e-12, "{t:?} n {n} r {r} N {players}");
                    assert!((x.r - r).abs() < 1e-12);
                }
            }
        }
    }
}

#[test]
fn e_n_curve() {
    assert_eq!(e_n_default(1), 0.69);
    assert_eq!(e_n_default(2), 1.0);
    assert!((e_n_default(6) - 1.92).abs() < 1e-12);
    assert!((e_n_default(8) - 2.38).abs() < 1e-12);
}

// ------------------------------------------------------------------ §9.3: cap_total and the bank cap

#[test]
fn cap_total_binds_the_whole_vanilla_product() {
    let cfg = DirectorConfig::default();
    let rules = HeadcountRules::default();
    let dials = Dials::default();
    for players in 1..=16 {
        for c in [Category::Regular, Category::Boss, Category::Stealer] {
            for t in &LADDER {
                for rampup in [0.2, 0.6, 1.0] {
                    let m = threat::count_mult(rampup, dials.get(c), rules.nf(c, players), t.tier_volume, cfg.cap_total);
                    assert!(m <= rampup * cfg.cap_total + 1e-12);
                }
            }
        }
    }
    // the §7 example: N=6 regular 2.0 x 2.0 = 4.0 is capped to 3.0
    assert_eq!(rules.nf(Category::Regular, 6), 2.0);
    assert_eq!(threat::count_mult(1.0, 2.0, 2.0, 1.0, 3.0), 3.0);
    // stealers: rate 0 and dial 1.0 (DECISIONS 16): never more than vanilla
    for players in 1..=16 {
        assert_eq!(threat::count_mult(1.0, dials.stealer, rules.nf(Category::Stealer, players), 1.0, 3.0), 1.0);
    }
    // Greed knights and archers scale at the boss rate (DECISIONS 12)
    assert_eq!(Kind::Knight.category(), Category::Boss);
    assert_eq!(Kind::Archer.category(), Category::Boss);
    assert!((rules.nf(Kind::Knight.category(), 4) - 1.3).abs() < 1e-12);
    // headcount off or solo: vanilla bodies only
    let off = HeadcountRules { enabled: false, ..rules };
    assert_eq!(off.nf(Category::Regular, 8), 1.0);
    assert_eq!(rules.nf(Category::Regular, 1), 1.0);
}

#[test]
fn nf_blend_is_credit_weighted() {
    let rules = HeadcountRules::default();
    let credits = [(Category::Regular, 80.0), (Category::Boss, 17.0), (Category::Stealer, 3.0)];
    // 0.80 x 2.0 + 0.17 x 1.6 + 0.03 x 1.0 (DIFFICULTY §7: about 1.90 at N=6)
    assert!((threat::nf_blend(&rules, 6, &credits) - 1.902).abs() < 1e-12);
    assert_eq!(threat::nf_blend(&rules, 2, &credits), 1.0);
    assert_eq!(threat::nf_blend(&rules, 6, &[]), 1.0);
}

fn random_nights(seed: u64, t: TierId, nights: u32, f: &mut dyn FnMut(&DirectorConfig, &mut Rhythm, u32, f64, f64, bool)) {
    let cfg = DirectorConfig { tier: t, seed, ..DirectorConfig::default() };
    let mut rh = Rhythm::new(&cfg, tier(t));
    let mut rng = Rng::new(seed);
    for n in 1..=nights {
        let t0 = 20.0 + rng.next_f64() * 500.0;
        let w_v = rng.next_f64() * t0 * 1.5;
        let blood = rng.chance(0.1);
        f(&cfg, &mut rh, n, t0, w_v, blood);
    }
}

#[test]
fn bank_never_exceeds_its_cap() {
    for t in TierId::ALL {
        for seed in 0..40 {
            random_nights(seed, t, 200, &mut |cfg, rh, n, t0, w_v, blood| {
                let p = rh.plan(cfg, tier(cfg.tier), n, t0, blood, w_v);
                let cap = cfg.bank_cap_for(tier(cfg.tier)) * t0;
                assert!(p.bank_out <= cap + 1e-9 && p.bank_out >= 0.0, "{t:?} n {n}: bank {} cap {cap}", p.bank_out);
                // a Surge is at most surge_spend x T on top of what Standard would give
                if p.spends_bank {
                    assert!(p.bank_in - p.bank_out <= cfg.surge_spend * t0 + 1e-9);
                }
                rh.bank_leftover(cfg, tier(cfg.tier), t0, 1e6);
                assert!(rh.bank <= cap + 1e-9);
                rh.dawn(cfg, n % 7 == 0, matches!(p.night, NightType::Surge { .. }));
            });
        }
    }
    assert_eq!(tier(TierId::LastLight).bank_cap, 2.0);
    assert_eq!(tier(TierId::HollowMoon).bank_cap, 1.5);
}

// ------------------------------------------------------------------ §9.3: continuity across a landing

#[test]
fn threat_is_continuous_across_an_island_change() {
    for t in TierId::ALL {
        let cfg = cfg_at(t);
        for (last, first) in [(18, 19), (36, 37), (54, 55)] {
            let p_lag = threat::expected_power(&E_REF_DEFAULT, last, 1.0);
            let before = t0(&cfg, t, last, 2, threat::rd(&cfg, 1.0), p_lag).t0;
            // vanilla rampup restarts at 0.2 on the new island; Rd floors it at 0.8
            let after = t0(&cfg, t, first, 2, threat::rd(&cfg, 0.2), p_lag).t0;
            let ratio = after / before;
            assert!(ratio >= cfg.rd_floor - 1e-9 && ratio <= 1.15, "{t:?} landing at {first}: T x{ratio}");
        }
    }
}

// ------------------------------------------------------------------ §9.3: same seed, same plan

fn sample_wave() -> Vec<(Kind, u32)> {
    vec![(Kind::TrollWeak, 30), (Kind::ToughTroll, 10), (Kind::Squid, 2), (Kind::Stealer, 2), (Kind::Boss, 1), (Kind::BossWithStealer, 1)]
}

fn purchase_in<'a>(t: TierId, n: u32, night: NightType, credits: f64, wave: &'a [(Kind, u32)], seen: &'a [Kind], seed: u64) -> PurchaseIn<'a> {
    PurchaseIn {
        tier: tier(t),
        n,
        night,
        credits,
        vanilla: wave,
        seen,
        next_surge: None,
        shares: [0.6, 0.1, 0.1, 0.1, 0.1, 0.0, 0.0],
        entity_room: 160 - wave.iter().map(|(_, c)| c).sum::<u32>(),
        weight_override: &[],
        seed,
    }
}

#[test]
fn same_seed_same_plan() {
    let wave = sample_wave();
    let seen = Kind::NEW.to_vec();
    for seed in 0..50u64 {
        for t in TierId::ALL {
            let a = purchase::plan_purchases(&purchase_in(t, 40, NightType::Surge { forced: false }, 600.0, &wave, &seen, seed));
            let b = purchase::plan_purchases(&purchase_in(t, 40, NightType::Surge { forced: false }, 600.0, &wave, &seen, seed));
            assert_eq!(a, b);
        }
        // the dawn plan and its Surge jitter too
        let run = |seed: u64| {
            let cfg = DirectorConfig { seed, tier: TierId::HollowMoon, ..DirectorConfig::default() };
            let mut rh = Rhythm::new(&cfg, tier(cfg.tier));
            let mut ema = Ema::default();
            (1..=60)
                .map(|n| {
                    let p = plan_dawn(&cfg, &mut rh, &mut ema, DawnIn { n, players: 3, rampup: 1.0, p_dawn: 10.0 + 3.0 * n as f64, blood: n % 9 == 0, w_v: 2.0 * n as f64, card_measured: true });
                    (p.night.night, p.night.side, p.pips, p.night.d.to_bits())
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(run(seed), run(seed));
    }
    // different seeds give different plans (at least somewhere)
    let a = purchase::plan_purchases(&purchase_in(TierId::Gloam, 40, NightType::Standard, 600.0, &wave, &seen, 1));
    let differs = (2..20u64).any(|s| purchase::plan_purchases(&purchase_in(TierId::Gloam, 40, NightType::Standard, 600.0, &wave, &seen, s)) != a);
    assert!(differs);
}

#[test]
fn rng_streams_are_independent_and_uniform() {
    let mut a = Rng::for_night(42, 7, Stream::Remainder);
    let mut b = Rng::for_night(42, 7, Stream::Purchase);
    assert_ne!(a.next_u64(), b.next_u64());
    let mut r = Rng::new(3);
    let mut buckets = [0u32; 10];
    for _ in 0..100_000 {
        let x = r.next_f64();
        assert!((0.0..1.0).contains(&x));
        buckets[(x * 10.0) as usize] += 1;
    }
    for c in buckets {
        assert!((9_400..=10_600).contains(&c), "bucket {c}");
    }
    for _ in 0..10_000 {
        assert!(r.below(3) < 3);
    }
    assert_eq!(r.pick_weighted(&[0.0, 0.0]), None);
    assert_eq!(r.pick_weighted(&[0.0, 2.0, 0.0]), Some(1));
}

// ------------------------------------------------------------------ §9.3: remainder roll distribution

#[test]
fn boss_remainder_matches_its_expected_distribution() {
    for x in [0.0, 0.25, 1.0, 1.5, 2.3, 4.9] {
        let mut extra = 0u32;
        let trials = 40_000u32;
        for n in 0..trials {
            let mut rng = purchase::remainder_rng(0xC0FFEE, n);
            let roll = purchase::boss_remainder(x, 35.0, &mut rng);
            assert_eq!(roll.whole, (x as f64).floor() as u32);
            assert!((roll.credits - x * 35.0).abs() < 1e-9, "charged at the expected value");
            extra += roll.extra as u32;
        }
        let frac = x - x.floor();
        let p = extra as f64 / trials as f64;
        // 5 sigma of a Bernoulli(frac) mean over 40k trials
        let tol = 5.0 * (frac * (1.0 - frac) / trials as f64).sqrt() + 1e-12;
        assert!((p - frac).abs() <= tol, "x {x}: extra rate {p} vs {frac}");
        // the mean count equals the float multiplier in expectation
    }
    // same run seed and night, same roll
    let a = purchase::boss_remainder(1.5, 35.0, &mut purchase::remainder_rng(9, 33));
    let b = purchase::boss_remainder(1.5, 35.0, &mut purchase::remainder_rng(9, 33));
    assert_eq!(a, b);
}

// ------------------------------------------------------------------ §9.3: overflow and the entity cap

#[test]
fn overflow_turns_into_elites() {
    let wave = vec![(Kind::TrollWeak, 100), (Kind::ToughTroll, 50)];
    let seen = Kind::NEW.to_vec();
    for t in TierId::ALL {
        for seed in 0..20 {
            let x = purchase_in(t, 70, NightType::Standard, 20_000.0, &wave, &seen, seed);
            let plan = purchase::plan_purchases(&x);
            assert!(plan.entity_cap_hit, "{t:?}: cap not hit");
            assert!(plan.added_bodies <= 10);
            let overflow_elites = plan.purchases.iter().filter(|p| p.overflow && matches!(p.action, Action::Elite { .. })).count();
            assert!(overflow_elites > 0, "{t:?}: rich night bought no overflow elites");
            // rich: no purchase under 5 credits while >= 6x the priciest was left
            for p in plan.purchases.iter().filter(|p| p.action == Action::Append) {
                assert!(p.kind.credits() >= 5.0, "{t:?}: cheap append {:?} on a rich night", p.kind);
            }
            assert!((plan.spent + plan.leftover - 20_000.0).abs() < 1e-6);
        }
    }
}

#[test]
fn worst_case_stays_under_entity_cap() {
    // VeryHard x N=6 x Last Light x max bank: the vanilla wave is at the capped product and the
    // director has T plus a full Surge spend
    let cfg = cfg_at(TierId::LastLight);
    let t = tier(TierId::LastLight);
    let rules = HeadcountRules::default();
    let m = threat::count_mult(1.0, 2.0, rules.nf(Category::Regular, 6), t.tier_volume, cfg.cap_total);
    let trolls = (40.0 * m) as u32;
    let wave = vec![(Kind::TrollWeak, trolls), (Kind::ToughTroll, 12), (Kind::Squid, 3), (Kind::Boss, 2), (Kind::Stealer, 1)];
    let vanilla: u32 = wave.iter().map(|(_, c)| c).sum();
    assert!(vanilla <= cfg.entity_cap);
    let e = threat::expected_power(&E_REF_DEFAULT, 150, e_n_default(6));
    let tt = t0(&cfg, TierId::LastLight, 150, 6, 1.0, 3.0 * e).t0;
    let credits = tt * (1.0 + cfg.surge_spend) + cfg.bank_cap_for(t) * tt;
    let seen = Kind::NEW.to_vec();
    for seed in 0..30 {
        let mut x = purchase_in(TierId::LastLight, 150, NightType::Surge { forced: false }, credits, &wave, &seen, seed);
        x.entity_room = cfg.entity_cap - vanilla;
        let plan = purchase::plan_purchases(&x);
        assert!(vanilla + plan.added_bodies <= cfg.entity_cap, "live Greed {}", vanilla + plan.added_bodies);
        // Splitter greedlings count against the cap too
        let splitters = plan.purchases.iter().filter(|p| p.kind == Kind::Splitter && !matches!(p.action, Action::Elite { .. })).count() as u32;
        assert!(plan.added_bodies >= 3 * splitters);
    }
}

// ------------------------------------------------------------------ §3.5 rules

#[test]
fn crown_carriers_stay_vanilla_and_no_boss_bodies_are_appended() {
    let wave = sample_wave();
    let seen = Kind::NEW.to_vec();
    for t in TierId::ALL {
        for seed in 0..40 {
            for credits in [30.0, 300.0, 3000.0, 30_000.0] {
                let plan = purchase::plan_purchases(&purchase_in(t, 60, NightType::Blood, credits, &wave, &seen, seed));
                for p in &plan.purchases {
                    assert!(!p.kind.is_crown_carrier(), "{t:?}: touched a crown carrier: {p:?}");
                    if p.action == Action::Append {
                        assert!(!p.kind.is_boss() && p.kind != Kind::Stealer, "appended {:?}", p.kind);
                    }
                    if let Action::BossLevels { levels } = p.action {
                        assert!((1..=purchase::BOSS_LEVEL_MAX).contains(&levels));
                    }
                    if let Action::Elite { mods } = &p.action {
                        assert!(!mods.is_empty() && mods.len() <= tier(t).max_mods as usize);
                        for m in mods {
                            assert!(m.from_tier() <= t, "{m:?} before its step");
                        }
                    }
                    assert!(p.credits >= 0.0);
                }
                assert!(plan.spent <= credits + 1e-9);
            }
        }
    }
}

#[test]
fn spend_order_first_contact_then_conversions_then_elites() {
    let wave = vec![(Kind::TrollWeak, 40), (Kind::ToughTroll, 10)];
    // night 14 at Dusk: Shieldbearer's intro; Sapper and Pilferer already met
    let seen = [Kind::Sapper, Kind::Pilferer];
    let x = purchase_in(TierId::Dusk, 14, NightType::Standard, 400.0, &wave, &seen, 5);
    let plan = purchase::plan_purchases(&x);
    assert_eq!(plan.first_contacts, vec![Kind::Shieldbearer]);
    let fc: f64 = plan.purchases.iter().filter(|p| p.action == Action::FirstContact).map(|p| p.credits).sum();
    assert!(fc <= 0.15 * 400.0 + 1e-9 && fc > 0.0);
    let first_other = plan.purchases.iter().position(|p| p.action != Action::FirstContact).unwrap();
    assert!(plan.purchases[..first_other].iter().all(|p| p.action == Action::FirstContact));
    let order: Vec<u8> = plan
        .purchases
        .iter()
        .map(|p| match p.action {
            Action::FirstContact => 0,
            Action::Convert { .. } => 1,
            Action::Elite { .. } | Action::BossLevels { .. } => 2,
            Action::Append => 3,
        })
        .collect();
    let non_overflow: Vec<u8> = order.iter().copied().zip(&plan.purchases).filter(|(_, p)| !p.overflow).map(|(s, _)| s).collect();
    assert!(non_overflow.windows(2).all(|w| w[0] <= w[1]), "spend order {non_overflow:?}");
    // conversions stay under convert_max of the trolls
    let conv = plan.purchases.iter().filter(|p| matches!(p.action, Action::Convert { .. })).count();
    assert!(conv <= (0.35 * 50.0) as usize);
}

#[test]
fn no_elites_before_their_night() {
    let wave = sample_wave();
    for (t, from) in [(TierId::Dusk, 6), (TierId::Gloam, 4)] {
        let plan = purchase::plan_purchases(&purchase_in(t, from - 1, NightType::Standard, 5000.0, &wave, &[], 1));
        assert!(plan.purchases.iter().all(|p| !matches!(p.action, Action::Elite { .. } | Action::BossLevels { .. })));
        let plan = purchase::plan_purchases(&purchase_in(t, from, NightType::Standard, 5000.0, &wave, &[], 1));
        assert!(plan.purchases.iter().any(|p| matches!(p.action, Action::Elite { .. })));
    }
}

#[test]
fn kind_eligibility_follows_the_ladder() {
    let dusk = tier(TierId::Dusk);
    let hollow = tier(TierId::HollowMoon);
    assert_eq!(purchase::intro_night(Kind::DuskRunner, dusk), None);
    assert_eq!(purchase::intro_night(Kind::DuskRunner, tier(TierId::Gloam)), Some(20));
    assert_eq!(purchase::intro_night(Kind::DuskRunner, hollow), Some(14));
    assert_eq!(purchase::intro_night(Kind::Pilferer, hollow), Some(2));
    assert_eq!(purchase::intro_night(Kind::Sapper, hollow), Some(1));
    // stat kinds keep their nights on Hollow Moon
    assert_eq!(purchase::intro_night(Kind::Shieldbearer, hollow), Some(14));
    assert_eq!(purchase::intro_night(Kind::Broodmother, hollow), Some(36));
    assert!(!purchase::eligible(Kind::Broodmother, dusk, 40, NightType::Standard));
    assert!(purchase::eligible(Kind::Broodmother, dusk, 40, NightType::Surge { forced: false }));
    assert!(purchase::eligible(Kind::Broodmother, dusk, 40, NightType::Blood));
    assert!(!purchase::eligible(Kind::Hookflyer, dusk, 23, NightType::Standard));
    assert!(purchase::eligible(Kind::Hookflyer, dusk, 24, NightType::Standard));
    // first contact waits for a Surge within 2 nights of the intro
    assert!(!purchase::first_contact_due(Kind::Shieldbearer, dusk, 14, NightType::Standard, Some(16)));
    assert!(purchase::first_contact_due(Kind::Shieldbearer, dusk, 16, NightType::Surge { forced: false }, None));
    assert!(purchase::first_contact_due(Kind::Shieldbearer, dusk, 14, NightType::Standard, Some(17)));
    // silhouettes
    assert_eq!(purchase::tag_silhouette(Axis::Archer, dusk, 13, NightType::Standard), None);
    assert_eq!(purchase::tag_silhouette(Axis::Archer, dusk, 14, NightType::Standard), Some(Kind::Shieldbearer));
    assert_eq!(purchase::tag_silhouette(Axis::Steed, dusk, 40, NightType::Standard), None);
    // modifiers by step
    assert_eq!(purchase::modifiers_for(dusk).len(), 4);
    assert!(purchase::modifiers_for(tier(TierId::LastLight)).contains(&Modifier::Bannerbearer));
    assert!(!purchase::modifiers_for(tier(TierId::Blackwater)).contains(&Modifier::Bannerbearer));
    assert_eq!(purchase::elite_mult(&[Modifier::Plated]), 4.0);
    assert_eq!(purchase::elite_mult(&[Modifier::Gilded]), 3.0);
    assert_eq!(purchase::elite_mult(&[Modifier::Plated, Modifier::Fleet]), 12.0);
    assert_eq!(purchase::elite_mult(&[Modifier::Plated, Modifier::Fleet, Modifier::Mending]), 30.0);
    assert!(Kind::Pilferer.no_crown() && Kind::DuskRunner.no_crown() && !Kind::Sapper.no_crown());
}

#[test]
fn counter_weight_reaches_its_cap_only_at_full_share() {
    let mut shares = [0.0; Axis::COUNT];
    assert_eq!(purchase::counter_weight(Kind::Shieldbearer, &shares), 1.0);
    shares[Axis::Archer as usize] = 0.5;
    assert_eq!(purchase::counter_weight(Kind::Shieldbearer, &shares), 1.375);
    shares[Axis::Archer as usize] = 1.0;
    assert_eq!(purchase::counter_weight(Kind::Shieldbearer, &shares), 1.75);
    shares[Axis::Archer as usize] = 3.0; // bad input clamps
    assert_eq!(purchase::counter_weight(Kind::Splitter, &shares), 1.75);
    assert_eq!(purchase::counter_weight(Kind::TrollWeak, &shares), 1.0);
}

// ------------------------------------------------------------------ night types (§4)

fn plain_cfg(t: TierId) -> DirectorConfig {
    DirectorConfig { tier: t, surge_jitter: false, ..DirectorConfig::default() }
}

#[test]
fn surge_rhythm_and_priorities() {
    let cfg = plain_cfg(TierId::Dusk);
    let t = tier(cfg.tier);
    let mut rh = Rhythm::new(&cfg, t);
    let mut types = Vec::new();
    for n in 1..=13 {
        let p = rh.plan(&cfg, t, n, 100.0, n == 6, 50.0);
        types.push(p.night);
        rh.dawn(&cfg, false, false);
    }
    // night 6 is a blood moon, so the due Surge slips to night 7; then every 6 nights
    assert_eq!(types[5], NightType::Blood);
    assert_eq!(types[6], NightType::Surge { forced: false });
    assert_eq!(types[12], NightType::Surge { forced: false });
    assert!(types[..5].iter().all(|x| *x == NightType::Standard));
}

#[test]
fn forced_surges_override_quiet_and_keep_the_timer() {
    let cfg = plain_cfg(TierId::Dusk);
    let t = tier(cfg.tier);
    let mut rh = Rhythm::new(&cfg, t);
    rh.plan(&cfg, t, 1, 100.0, false, 0.0);
    rh.dawn(&cfg, true, false); // high stress: tomorrow would be Quiet
    rh.force_surge(2);
    let p = rh.plan(&cfg, t, 2, 100.0, false, 0.0);
    assert_eq!(p.night, NightType::Surge { forced: true });
    assert!(p.spends_bank);
    assert_eq!(rh.surge_timer, 2, "a forced Surge does not move the Surge timer");
    // the Quiet night waits for the next night
    let p = rh.plan(&cfg, t, 3, 100.0, false, 0.0);
    assert_eq!(p.night, NightType::Quiet);
    assert_eq!(p.m_night, 0.75);
}

#[test]
fn portal_clears_the_bank_and_skips_one_scheduled_surge() {
    let cfg = plain_cfg(TierId::Dusk);
    let t = tier(cfg.tier);
    let mut rh = Rhythm::new(&cfg, t);
    for n in 1..=4 {
        rh.plan(&cfg, t, n, 100.0, false, 0.0);
        rh.dawn(&cfg, false, false);
    }
    assert!(rh.bank > 0.0);
    rh.portal_destroyed();
    assert_eq!(rh.bank, 0.0);
    rh.force_surge(6);
    rh.plan(&cfg, t, 5, 100.0, false, 0.0);
    // night 6: the scheduled Surge is skipped but the forced one still happens, on an empty bank
    let p = rh.plan(&cfg, t, 6, 100.0, false, 0.0);
    assert_eq!(p.night, NightType::Surge { forced: true });
    // the scheduled Surge that was due is skipped once
    let mut cfg2 = plain_cfg(TierId::Dusk);
    cfg2.seed = 1;
    let mut rh = Rhythm::new(&cfg2, t);
    rh.portal_destroyed();
    let types: Vec<NightType> = (1..=12).map(|n| rh.plan(&cfg2, t, n, 100.0, false, 0.0).night).collect();
    assert_eq!(types[5], NightType::Standard);
    assert_eq!(types[11], NightType::Surge { forced: false });
}

#[test]
fn surge_at_most_quarter_t_over_standard() {
    let cfg = plain_cfg(TierId::Dusk);
    let t = tier(cfg.tier);
    let mut rh = Rhythm::new(&cfg, t);
    rh.bank = 1000.0;
    rh.force_surge(1);
    let p = rh.plan(&cfg, t, 1, 100.0, false, 0.0);
    // D = T (W_v 0) plus at most 0.25 T from the bank: 1.25 T
    assert!((p.d - 125.0).abs() < 1e-9);
}

#[test]
fn bank_triggers_a_surge_at_1_2_t() {
    let cfg = plain_cfg(TierId::Dusk);
    let t = tier(cfg.tier);
    let mut rh = Rhythm::new(&cfg, t);
    rh.bank = 120.0;
    let p = rh.plan(&cfg, t, 1, 100.0, false, 0.0);
    assert_eq!(p.night, NightType::Surge { forced: false });
}

#[test]
fn toll_multiplies_every_night_until_landing() {
    let cfg = plain_cfg(TierId::Dusk);
    let t = tier(cfg.tier);
    let mut rh = Rhythm::new(&cfg, t);
    rh.start_toll();
    assert!((rh.plan(&cfg, t, 1, 100.0, false, 0.0).t - 115.0).abs() < 1e-9);
    assert!((rh.plan(&cfg, t, 2, 100.0, true, 0.0).t - 125.0 * 1.15).abs() < 1e-9);
    rh.land();
    assert_eq!(rh.plan(&cfg, t, 3, 100.0, false, 0.0).t, 100.0);
}

#[test]
fn stress_relief_rules() {
    let o = NightOutcome { wall_segments_lost: 2, units_lost: 3, coins_stolen: 10, crowns_dropped: 0, buildings_lost: 1 };
    assert!((o.stress() - (6.0 + 3.0 + 2.0 + 4.0)).abs() < 1e-12);
    let cfg = DirectorConfig::default();
    assert!(o.is_high(&cfg, 1.0));
    assert!(!o.is_high(&cfg, 1.5), "stress_hi scales with e_N");
    let crown = NightOutcome { crowns_dropped: 1, ..Default::default() };
    assert_eq!(crown.stress(), 8.0);

    // two high nights in a row push the next Surge back one night
    let cfg = plain_cfg(TierId::Dusk);
    let t = tier(cfg.tier);
    let mut rh = Rhythm::new(&cfg, t);
    for n in 1..=2 {
        rh.plan(&cfg, t, n, 100.0, false, 0.0);
        rh.dawn(&cfg, true, false);
    }
    assert_eq!(rh.surge_interval, 7);

    // Last Light: relief at most once per 12 nights
    let cfg = plain_cfg(TierId::LastLight);
    let t = tier(cfg.tier);
    let mut rh = Rhythm::new(&cfg, t);
    let mut quiet = Vec::new();
    for n in 1..=30 {
        let p = rh.plan(&cfg, t, n, 100.0, false, 0.0);
        if p.night == NightType::Quiet {
            quiet.push(n);
        }
        rh.dawn(&cfg, true, matches!(p.night, NightType::Surge { .. }));
    }
    assert!(quiet.windows(2).all(|w| w[1] - w[0] >= 12), "{quiet:?}");
    assert!(!quiet.is_empty());
}

#[test]
fn surge_sides() {
    let mut both = 0;
    for seed in 0..200 {
        let cfg = DirectorConfig { seed, tier: TierId::HollowMoon, ..DirectorConfig::default() };
        let t = tier(cfg.tier);
        let mut rh = Rhythm::new(&cfg, t);
        rh.force_surge(1);
        if rh.plan(&cfg, t, 1, 100.0, false, 0.0).side == Side::Both {
            both += 1;
        }
        let cfg = DirectorConfig { seed, tier: TierId::Blackwater, ..DirectorConfig::default() };
        let t = tier(cfg.tier);
        let mut rh = Rhythm::new(&cfg, t);
        rh.force_surge(1);
        assert_ne!(rh.plan(&cfg, t, 1, 100.0, false, 0.0).side, Side::Both, "both sides only from Hollow Moon");
    }
    assert!(both > 50 && both < 150);
}

#[test]
fn surge_jitter_is_plus_minus_one() {
    for seed in 0..300 {
        let cfg = DirectorConfig { seed, ..DirectorConfig::default() };
        let t = tier(cfg.tier);
        let mut rh = Rhythm::new(&cfg, t);
        let mut last = 0;
        for n in 1..=60 {
            let p = rh.plan(&cfg, t, n, 100.0, false, 0.0);
            rh.dawn(&cfg, false, false);
            if p.night == (NightType::Surge { forced: false }) {
                let gap = n - last;
                assert!((5..=7).contains(&gap), "seed {seed}: gap {gap}");
                last = n;
            }
        }
    }
}

// ------------------------------------------------------------------ pips (§3.4, §4.4)

#[test]
fn tithe_pips_match_the_doc() {
    let cfg = DirectorConfig::default();
    let dusk = tier(TierId::Dusk);
    let last = tier(TierId::LastLight);
    let w = |r| power::default_weight(r, false);
    let up = |t| Branch::Up.slope(&cfg, t);
    assert_eq!([Rarity::Copper, Rarity::Gem, Rarity::Crown].map(|r| tithe_pips(up(dusk), w(r), PIP_SIZE)), [1, 2, 3]);
    assert_eq!([Rarity::Copper, Rarity::Gem, Rarity::Crown].map(|r| tithe_pips(up(last), w(r), PIP_SIZE)), [2, 3, 5]);
    assert_eq!(tithe_pips(Branch::Tail.slope(&cfg, dusk), w(Rarity::Gem), PIP_SIZE), 1);
    assert_eq!(tithe_pips(Branch::Floor.slope(&cfg, dusk), w(Rarity::Crown), PIP_SIZE), 0);
    assert_eq!(tithe_pips(Branch::Pinned.slope(&cfg, dusk), w(Rarity::Crown), PIP_SIZE), 0);
    assert_eq!(power::default_weight(Rarity::Gem, true), 11.0);
}

#[test]
fn forecast_pip_thresholds() {
    for (x, p) in [(0.5, 1), (0.999, 1), (1.0, 2), (1.29, 2), (1.3, 3), (1.6, 4), (1.99, 4), (2.0, 5), (9.0, 5)] {
        assert_eq!(forecast_pips(x), p, "pi_f {x}");
    }
}

// ------------------------------------------------------------------ power (§3.3)

#[test]
fn power_terms() {
    assert_eq!(power::banner_points(2), 0.0);
    assert_eq!(power::banner_points(3), 4.0);
    assert_eq!(power::banner_points(5), 8.0, "Full replaces Raised");
    assert_eq!(power::banner_points(9), 8.0);
    // carry guard: personal weight clipped at 1.5x the crew mean
    let g = power::carry_guarded(&[30.0, 6.0, 6.0]);
    assert_eq!(g, vec![21.0, 6.0, 6.0]);
    assert_eq!(power::p_card(&[3.0, 6.0], &[3, 5, 1], &[30.0, 6.0, 6.0]), 9.0 + 12.0 + 33.0);
    let army = Army { archers: 4, pikemen: 2, knights: 1, berserkers: 1, ninjas: 1, javelins: 2, builders: 10, farmers: 5 };
    assert!((power::p_army(&army) - (4.0 + 3.0 + 4.0 + 2.0 + 2.0 + 3.0 + 3.0 + 1.0)).abs() < 1e-12);
    let def = Defence { wall_levels: vec![1, 2, 3, 4, 5], ballistas: 1, catapults: 1, tower_levels: vec![2] };
    assert_eq!(power::p_def(&def), 24.0 + 4.0 + 5.0 + 4.0);
    let mut ema = Ema::default();
    assert_eq!(ema.update(0.5, 10.0), 10.0, "first dawn takes P as is");
    assert_eq!(ema.update(0.5, 20.0), 15.0);
}

// ------------------------------------------------------------------ ladder (§6)

#[test]
fn ladder_climbs_one_rule_per_step() {
    for w in LADDER.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        assert!(b.g > a.g, "slope rises every step");
        assert!(b.k_up >= a.k_up && b.ceil >= a.ceil && b.floor >= a.floor);
        assert!(b.elite_share >= a.elite_share && b.max_mods >= a.max_mods && b.convert_max >= a.convert_max);
        assert!(b.surge_every <= a.surge_every);
        assert_eq!(b.id.index(), a.id.index() + 1);
    }
    let names: Vec<&str> = LADDER.iter().map(|t| t.name).collect();
    assert_eq!(names, ["Dusk", "Nightfall", "Gloam", "Blackwater", "Hollow Moon", "Last Light"]);
    let bw = tier(TierId::Blackwater);
    assert_eq!((bw.farm_payout, bw.merchant_payout, bw.reroll_extra, bw.skip_pay, bw.greedmark_share), (0.8, 0.75, 1, 1, 0.35));
    let ll = tier(TierId::LastLight);
    assert_eq!((ll.max_mods, ll.boss_start_levels, ll.day_length, ll.bank_cap, ll.relief_cooldown, ll.gem_pity, ll.skip_pay), (3, 1, 0.85, 2.0, 12, false, 0));
    assert!(tier(TierId::HollowMoon).both_sides_surge && !bw.both_sides_surge);
    assert!(LADDER.iter().all(|t| t.tier_volume == 1.0));
    // the doc's table
    let g: Vec<f64> = LADDER.iter().map(|t| t.g).collect();
    assert_eq!(g, [1.0015, 1.0030, 1.0038, 1.0045, 1.0050, 1.0052]);
}

#[test]
fn unlocks_need_island_3_on_the_step_below() {
    let mut best = [0u32; 6];
    assert!(config::is_unlocked(TierId::Dusk, &best, 3));
    assert!(!config::is_unlocked(TierId::Nightfall, &best, 3));
    best[0] = 2;
    assert!(!config::is_unlocked(TierId::Nightfall, &best, 3));
    best[0] = 3;
    assert!(config::is_unlocked(TierId::Nightfall, &best, 3));
    assert!(!config::is_unlocked(TierId::Gloam, &best, 3));
    assert_eq!(TierId::LastLight.next(), None);
    assert_eq!(TierId::Dusk.next(), Some(TierId::Nightfall));
}

#[test]
fn e_ref_lookup_keeps_growing_past_the_table() {
    assert_eq!(config::e_ref_lookup(&E_REF_DEFAULT, 0), 5.0);
    assert_eq!(config::e_ref_lookup(&E_REF_DEFAULT, 1), 5.0);
    assert!(E_REF_DEFAULT.windows(2).skip(1).all(|w| w[1] >= w[0]), "monotone");
    // 30 islands of 18 nights in the table, then the last island's slope for ever
    let last = E_REF_DEFAULT.len() - 1;
    assert_eq!(last, 540);
    let e = |n: u32| config::e_ref_lookup(&E_REF_DEFAULT, n);
    assert_eq!(e(540), E_REF_DEFAULT[540]);
    let per_island = E_REF_DEFAULT[540] - E_REF_DEFAULT[522];
    assert!(per_island > 0.0);
    assert!((e(558) - (E_REF_DEFAULT[540] + per_island)).abs() < 1e-9);
    assert!((e(900) - e(882) - per_island).abs() < 1e-6, "linear past the table");
    // a long reign is not flat: island 30 expects far more than island 5
    assert!(e(540) > 4.0 * e(90), "{} vs {}", e(540), e(90));
}

/// While no card power is measured (Coinfall absent or off), the director plans against the
/// table from before the long-reign refit, flat after night 80; the long table only with
/// measured card power.
#[test]
fn no_card_curve_is_the_old_table_flat_after_night_80() {
    // bit-exact old values at the nights the old table's report shows
    assert_eq!(E_REF_NO_CARD_NIGHTS.len(), 81);
    assert_eq!(E_REF_NO_CARD_NIGHTS[1], 5.0);
    assert_eq!(E_REF_NO_CARD_NIGHTS[21], 122.37532412560758);
    assert_eq!(E_REF_NO_CARD_NIGHTS[80], 365.650586486547);
    assert_eq!(&E_REF_NO_CARD[..81], &E_REF_NO_CARD_NIGHTS[..]);
    assert!(E_REF_NO_CARD.windows(2).skip(1).all(|w| w[1] >= w[0]), "monotone");
    let e = |n: u32| config::e_ref_lookup(&E_REF_NO_CARD, n);
    assert_eq!(e(0), 5.0);
    for n in [81, 150, 300, 540, 541, 900, 10_000] {
        assert_eq!(e(n), E_REF_NO_CARD_NIGHTS[80], "flat at night {n}");
    }
    // the curve choice
    assert_eq!(ERefCurve::for_card(false), ERefCurve::NoCard);
    assert_eq!(ERefCurve::for_card(true), ERefCurve::Long);
    assert_eq!(ERefCurve::NoCard.table(), &E_REF_NO_CARD[..]);
    assert_eq!(ERefCurve::Long.table(), &E_REF_DEFAULT[..]);
}

/// The regression: a crew on the follow floor (P_card 0, nothing measures it) must not see its
/// threat climb past night 80 on the no-card curve; on the long curve it does (x1.5 at 80,
/// several times that by night 540).
#[test]
fn no_card_threat_stays_flat_past_night_80_on_the_floor() {
    for t in TierId::ALL {
        let cfg = DirectorConfig { tier: t, surge_jitter: false, ..DirectorConfig::default() };
        let s0 = |n: u32, x: &[f64]| threat::target(&cfg, tier(t), x, TargetIn { n, e_n: 1.0, rd: 1.0, p_lag: 50.0 }).t0;
        let at80 = s0(80, &E_REF_NO_CARD);
        for n in [81, 120, 300, 540, 900] {
            assert_eq!(s0(n, &E_REF_NO_CARD), at80, "{t:?} night {n}: flat on the no-card curve");
        }
        // the same crew on the long table climbs (the bug this curve fixes)
        assert!(s0(540, &E_REF_DEFAULT) > 4.0 * at80, "{t:?}: long table at 540 vs no-card at 80");
        // nights before 80 follow the old table (what master planned before the refit)
        assert!(s0(40, &E_REF_NO_CARD) < at80);
    }
}

/// plan_dawn picks the curve from `card_measured`.
#[test]
fn plan_dawn_uses_the_no_card_curve_without_measured_card_power() {
    let cfg = DirectorConfig::default();
    let plan = |n: u32, card_measured: bool| {
        let mut rh = Rhythm::new(&cfg, tier(cfg.tier));
        let mut ema = Ema::default();
        plan_dawn(&cfg, &mut rh, &mut ema, DawnIn { n, players: 2, rampup: 1.0, p_dawn: 60.0, blood: false, w_v: 20.0, card_measured })
    };
    assert_eq!(plan(300, false).target.e, E_REF_NO_CARD_NIGHTS[80]);
    assert_eq!(plan(300, true).target.e, config::e_ref_lookup(&E_REF_DEFAULT, 300));
    assert_eq!(plan(80, false).target.t0, plan(540, false).target.t0);
    assert!(plan(540, true).target.t0 > plan(80, false).target.t0);
}

#[test]
fn plan_dawn_forecast() {
    let cfg = DirectorConfig::default();
    let mut rh = Rhythm::new(&cfg, tier(cfg.tier));
    let mut ema = Ema::default();
    let p = plan_dawn(&cfg, &mut rh, &mut ema, DawnIn { n: 10, players: 2, rampup: 1.0, p_dawn: 60.0, blood: false, w_v: 20.0, card_measured: true });
    let want = forecast_pips(p.night.t / (60.0 * cfg.par));
    assert_eq!(p.pips, want);
    assert_eq!(p.target.e, E_REF_DEFAULT[10]);

    // a Surge's pips include its bank spend (§4.1 m_night = 1.0 + bank spend; §4.4 "night type
    // included"), so the omen reads higher than the same night as a Standard one
    let cfg = DirectorConfig { surge_jitter: false, ..DirectorConfig::default() };
    let mut rh = Rhythm::new(&cfg, tier(cfg.tier));
    let mut ema = Ema::default();
    let x = DawnIn { n: 10, players: 2, rampup: 1.0, p_dawn: 60.0, blood: false, w_v: 20.0, card_measured: true };
    let t0 = plan_dawn(&cfg, &mut rh.clone(), &mut ema.clone(), x).target.t0;
    rh.bank = cfg.bank_surge_at * t0; // bank-triggered Surge tonight
    let p = plan_dawn(&cfg, &mut rh, &mut ema, x);
    assert!(matches!(p.night.night, NightType::Surge { forced: false }));
    assert!((p.night.bank_spend - cfg.surge_spend * t0).abs() < 1e-9);
    assert!((p.night.t_tonight() - 1.25 * t0).abs() < 1e-9);
    assert_eq!(p.pips, forecast_pips(1.25 * t0 / (60.0 * cfg.par)));
}

#[test]
fn first_contact_comes_on_the_intro_night_with_a_small_d() {
    // Dusk night 5, D about 7 credits (the sim's reference crew): a 4-credit Sapper still comes
    let wave = vec![(Kind::TrollWeak, 9)];
    let plan = purchase::plan_purchases(&purchase_in(TierId::Dusk, 5, NightType::Standard, 7.0, &wave, &[], 3));
    assert_eq!(plan.first_contacts, vec![Kind::Sapper]);
    let n = plan.purchases.iter().filter(|p| p.action == Action::FirstContact).count();
    assert_eq!(n, 1, "the second unit waits for 15% of D");
}

#[test]
fn every_kind_meets_the_reference_crew_near_its_intro_night() {
    // feed the sim's own per-night D and vanilla wave (as trolls and tough trolls, plus the
    // blood moon boss) through the purchase planner, Gloam so Dusk Runner is on the ladder
    use kmp_director::sim::{self, Crew};
    let cfg = sim::cal_default();
    let rows = sim::run(&cfg, TierId::Gloam.index(), Crew::Ref, 2, 1.0);
    let t = tier(TierId::Gloam);
    let mut seen: Vec<Kind> = Vec::new();
    let mut met = Vec::new();
    for r in &rows {
        let mut wave = vec![(Kind::TrollWeak, (r.w_v * 0.6) as u32), (Kind::ToughTroll, (r.w_v * 0.4 / 5.0) as u32)];
        if r.night == NightType::Blood {
            wave.push((Kind::Boss, 1));
        }
        let x = PurchaseIn { tier: t, n: r.n, night: r.night, credits: r.dd, vanilla: &wave, seen: &seen, next_surge: None, shares: [0.0; Axis::COUNT], entity_room: 100, weight_override: &[], seed: 9 };
        let plan = purchase::plan_purchases(&x);
        for k in plan.first_contacts {
            met.push((k, r.n));
            seen.push(k);
        }
    }
    eprintln!("first contact nights (Gloam, ref crew): {met:?}");
    for k in Kind::NEW {
        let intro = purchase::intro_night(k, t).unwrap();
        let n = met.iter().find(|(m, _)| *m == k).map(|(_, n)| *n).unwrap_or_else(|| panic!("{k:?} never met"));
        // Broodmother needs a Surge or blood moon with a vanilla boss in the wave
        let slack = if k == Kind::Broodmother { 12 } else { 0 };
        assert!(n >= intro && n <= intro + slack, "{k:?}: intro {intro}, met on {n}");
    }
}

#[test]
fn first_contact_waits_for_a_surge_within_two_nights_of_the_intro() {
    // §5.3: the kind comes on the next Surge if one falls within 2 nights of the intro point,
    // otherwise on the first night after the intro point
    let t = tier(TierId::Dusk);
    let intro = purchase::intro_night(Kind::Pilferer, t).unwrap();
    let std = NightType::Standard;
    let surge = NightType::Surge { forced: false };
    assert!(!purchase::first_contact_due(Kind::Pilferer, t, intro - 1, std, None), "before the intro");
    assert!(!purchase::first_contact_due(Kind::Pilferer, t, intro, std, Some(intro + 2)), "waits for the Surge");
    assert!(!purchase::first_contact_due(Kind::Pilferer, t, intro + 1, std, Some(intro + 2)));
    assert!(purchase::first_contact_due(Kind::Pilferer, t, intro + 2, surge, Some(intro + 2)), "comes on the Surge");
    assert!(purchase::first_contact_due(Kind::Pilferer, t, intro, std, Some(intro + 3)), "Surge too far: intro night");
    assert!(purchase::first_contact_due(Kind::Pilferer, t, intro, std, None));
    // the planner honours it
    let wave = vec![(Kind::TrollWeak, 20)];
    let mut x = purchase_in(TierId::Dusk, intro, std, 200.0, &wave, &[Kind::Sapper], 1);
    x.next_surge = Some(intro + 1);
    assert!(!purchase::plan_purchases(&x).first_contacts.contains(&Kind::Pilferer));
    x.next_surge = None;
    assert!(purchase::plan_purchases(&x).first_contacts.contains(&Kind::Pilferer));
}
