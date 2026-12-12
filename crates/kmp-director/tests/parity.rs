//! D3 parity: the Rust director-sim reproduces tools/sim/director_sim.py.
//! Fixtures come from `python -I tools/sim/dump_fixture.py` (see that script).

use kmp_director::config::E_REF_DEFAULT;
use kmp_director::sim::{self, Crew, SimCfg};

const ROWS: &str = include_str!("fixtures/sim_rows.txt");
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

#[test]
fn every_night_matches_python() {
    let cfg = SimCfg::cal(fixture_eref());
    let mut cache: std::collections::HashMap<(usize, &str, u32), Vec<sim::Row>> = Default::default();
    let mut checked = 0;
    for line in ROWS.lines().filter(|l| !l.starts_with('#')) {
        let f: Vec<&str> = line.split_whitespace().collect();
        let (tier, crew, np, n): (usize, &str, u32, usize) =
            (f[0].parse().unwrap(), f[1], f[2].parse().unwrap(), f[3].parse().unwrap());
        let rows = cache
            .entry((tier, crew, np))
            .or_insert_with(|| sim::run(&cfg, tier, Crew::from_name(crew).unwrap(), np, 1.0));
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
    // 24 runs at N=2 (6 tiers x 4 crews) + 8 runs over N, 80 nights each
    assert_eq!(checked, 32 * 80);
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
