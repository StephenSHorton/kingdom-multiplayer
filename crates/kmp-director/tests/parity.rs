//! D3 parity: the Rust director-sim reproduces tools/sim/director_sim.py.
//! Fixtures come from `python -I tools/sim/dump_fixture.py` (see that script).

use kmp_director::config::{E_REF_DEFAULT, E_REF_NO_CARD};
use kmp_director::sim::{self, Crew, SimCfg};

const ROWS: &str = include_str!("fixtures/sim_rows.txt");
const NO_CARD_EREF: &str = include_str!("fixtures/sim_no_card_eref.txt");
const NO_CARD_ROWS: &str = include_str!("fixtures/sim_no_card_rows.txt");
const EREF: &str = include_str!("fixtures/sim_eref.txt");
const REPORT: &str = include_str!("fixtures/sim_report.md");
const DIFFICULTY_MD: &str = include_str!("../../../docs/design/DIFFICULTY.md");

fn close(a: f64, b: f64) -> bool {
    a == b || (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1e-12)
}

fn fixture_eref() -> Vec<f64> {
    EREF.lines().map(|l| l.split_whitespace().nth(1).unwrap().parse().unwrap()).collect()
}

#[test]
fn e_ref_fit_matches_python() {
    let want = fixture_eref();
    let got = sim::fit_e_ref(1.0);
    assert_eq!(got.len(), want.len());
    for (k, (g, w)) in got.iter().zip(&want).enumerate() {
        assert!(close(*g, *w), "E_ref[{k}]: rust {g} python {w}");
    }
}

#[test]
fn default_e_ref_is_the_sim_fit() {
    let want = fixture_eref();
    assert_eq!(E_REF_DEFAULT.len(), want.len());
    for (k, (g, w)) in E_REF_DEFAULT.iter().zip(&want).enumerate() {
        assert_eq!(g, w, "E_REF_DEFAULT[{k}]");
    }
}

/// Every fixture row against the Rust sim over `nights` nights; returns how many were checked.
fn check_rows(fixture: &str, cfg: &SimCfg, nights: u32) -> usize {
    let mut cache: std::collections::HashMap<(usize, &str, u32), Vec<sim::Row>> = Default::default();
    let mut checked = 0;
    for line in fixture.lines().filter(|l| !l.starts_with('#')) {
        let f: Vec<&str> = line.split_whitespace().collect();
        let (tier, crew, np, n): (usize, &str, u32, usize) =
            (f[0].parse().unwrap(), f[1], f[2].parse().unwrap(), f[3].parse().unwrap());
        let rows = cache
            .entry((tier, crew, np))
            .or_insert_with(|| sim::run_nights(cfg, tier, Crew::from_name(crew).unwrap(), np, 1.0, nights));
        let r = &rows[n - 1];
        let ctx = format!("tier {tier} crew {crew} N {np} night {n}");
        assert_eq!(r.n as usize, n, "{ctx}");
        assert_eq!(r.night.as_str(), f[4], "{ctx}: night type");
        assert_eq!(r.state.as_str(), f[5], "{ctx}: follow branch");
        let got = [
            r.p, r.p_lag, r.p_night, r.r, r.follow, r.t0, r.t, r.w_v, r.dd, r.total, r.pi, r.peak, r.bodies, r.elites,
            r.overflow, r.army, r.dfn,
        ];
        const NAMES: [&str; 17] = [
            "P", "P_lag", "P_night", "r", "follow", "T0", "T", "W_v", "D", "total", "pi", "peak", "bodies", "elites",
            "overflow", "army", "dfn",
        ];
        for (i, name) in NAMES.iter().enumerate() {
            let want: f64 = f[6 + i].parse().unwrap();
            assert!(close(got[i], want), "{ctx}: {name} rust {} python {}", got[i], want);
        }
        checked += 1;
    }
    checked
}

#[test]
fn every_night_matches_python() {
    // 24 runs at N=2 (6 tiers x 4 crews) + 8 runs over N, 80 nights each
    assert_eq!(check_rows(ROWS, &SimCfg::cal(fixture_eref()), sim::NIGHTS), 32 * 80);
}

/// A crew without Coinfall on the no-card `E_ref` (what the loader plans while no card power is
/// measured): same table and same nights as the Python over a 30-island reign.
#[test]
fn no_card_nights_match_python() {
    let want: Vec<f64> = NO_CARD_EREF.lines().map(|l| l.split_whitespace().nth(1).unwrap().parse().unwrap()).collect();
    assert_eq!(want.len(), E_REF_NO_CARD.len());
    assert_eq!(&E_REF_NO_CARD[..], &want[..], "the no-card table, bit for bit");
    // 4 runs: nights 1-100, then every 10th and the rest of the last island (523-540)
    assert_eq!(check_rows(NO_CARD_ROWS, &SimCfg::no_card(), sim::LONG_NIGHTS), 4 * (100 + 44 + 16));
}

/// The regression, played through: without cards the threat of a 30-island reign only follows the
/// crew up to its army cap (at most 11% above night 80) and then stands still, while on the long
/// table the same crew's threat runs away.
#[test]
fn no_card_threat_stays_bounded_for_30_islands() {
    let peak = |rows: &[sim::Row], from: usize, to: usize| rows[from - 1..to].iter().map(|r| r.t0).fold(0.0, f64::max);
    for tier in 0..6 {
        for np in 1..=4 {
            let flat = sim::run_nights(&SimCfg::no_card(), tier, Crew::Ref, np, 1.0, sim::LONG_NIGHTS);
            assert!(flat.iter().all(|r| r.p_card == 0.0));
            let (early, late) = (peak(&flat, 1, 80), peak(&flat, 81, 540));
            assert!(late <= 1.15 * early, "tier {tier} N {np}: T0 {early} by night 80, {late} after");
            let (isl29, isl30) = (peak(&flat, 505, 522), peak(&flat, 523, 540));
            assert!(isl30 <= 1.01 * isl29, "tier {tier} N {np}: still climbing at the end: {isl29} -> {isl30}");
            let long = sim::run_nights(&SimCfg { cards: false, ..SimCfg::cal(E_REF_DEFAULT.to_vec()) }, tier, Crew::Ref, np, 1.0, sim::LONG_NIGHTS);
            assert!(peak(&long, 523, 540) > 3.0 * peak(&flat, 523, 540), "tier {tier} N {np}: the long table runs away");
        }
    }
}

#[test]
fn report_matches_python() {
    let got = sim::report();
    let want = REPORT.replace("\r\n", "\n");
    if got != want {
        for (i, (g, w)) in got.lines().zip(want.lines()).enumerate() {
            assert_eq!(g, w, "first differing report line {}", i + 1);
        }
        assert_eq!(got.lines().count(), want.lines().count(), "report line count");
    }
}

#[test]
fn checkpoint_table_is_difficulty_md_3_6() {
    let table = sim::checkpoint_table(&sim::cal_default());
    let doc = DIFFICULTY_MD.replace("\r\n", "\n");
    let start = doc.find("### 3.6").expect("§3.6 in DIFFICULTY.md");
    let section = &doc[start..start + doc[start..].find("\n## ").unwrap()];
    for line in table.lines() {
        assert!(section.lines().any(|l| l == line), "§3.6 row not in DIFFICULTY.md: {line}");
    }
    assert_eq!(table.lines().count(), 10);
}

/// DIFFICULTY-SIM check (e), long reigns: with every writ kept, over 30 islands the Dusk
/// reference crew at N=1-4 keeps standard nights (20+, the eased landing nights left out) at
/// most 1.6, no fought night at the 2.0 losing line, never reaches the knee, and threat per
/// standing power point stays level from island 5 to island 30.
#[test]
fn long_reigns_track_power_for_30_islands() {
    let cfg = SimCfg::cal(E_REF_DEFAULT.to_vec());
    for np in 1..=4 {
        let rows = sim::run_nights(&cfg, 0, Crew::Ref, np, 1.0, sim::LONG_NIGHTS);
        assert_eq!(rows.len(), 540);
        let std = rows[19..].iter().filter(|r| r.d > 5).map(|r| r.pi).fold(0.0, f64::max);
        assert!(std <= 1.6, "N {np}: standard night {std}");
        let peak = rows[4..].iter().map(|r| r.peak).fold(0.0, f64::max);
        assert!(peak < 2.0, "N {np}: fought night {peak}");
        assert!(
            rows.iter().all(|r| !matches!(r.state, kmp_director::threat::Branch::Pinned | kmp_director::threat::Branch::Tail)),
            "N {np}: a long reign read as a high roll"
        );
        let tp = |i: u32| {
            let sel: Vec<_> = rows.iter().filter(|r| r.island == i && r.d > 5).collect();
            sel.iter().map(|r| r.t0).sum::<f64>() / sel.iter().map(|r| r.p_night).sum::<f64>()
        };
        let ratio = tp(29) / tp(4);
        assert!((0.8..=1.25).contains(&ratio), "N {np}: T0/P island 30 / island 5 = {ratio}");
        // power keeps growing: P_card rises on every island
        for i in 1..30usize {
            assert!(rows[(i + 1) * 18 - 1].p_card > rows[i * 18 - 1].p_card);
        }
    }
}
