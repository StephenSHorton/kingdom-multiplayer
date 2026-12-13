//! The threat director mod (docs/design/DIFFICULTY.md, build steps D4, D5, D7 and D8).
//!
//! Off by default: `[mods] director = true` loads it, and then it acts only in a campaign that
//! opted in (`[director] opt_in_new = true` opts in a new campaign at its first day, or the ctl
//! command `director {set:{opt_in:true}}`). Outside an opted-in campaign every hook calls the game
//! unchanged and `coop-rules` stays the one applier of the player-count factor. Host or solo only:
//! a co-op client never plans.
//!
//! **Tied to Coinfall** (Stephen, 2026-12-12 item 11): `[mods] coinfall = true` loads this mod too
//! (`mods::wanted`), and a campaign that opted in to Coinfall is opted in here at the next poll,
//! new or already running. Its tier is then Coinfall's step. In such a campaign `[director]
//! enabled = false` is not used, opting out is refused, and the first plan waits until Coinfall has
//! read the campaign, so no night is planned without its writs. Without Coinfall nothing changes.
//!
//! - D4 power readers: `P_army` from the counter mod's reader of the `Kingdom` sets (one reader),
//!   `P_def` from `Kingdom._walls` / `_towers` levels and live ballistas and catapults. `P_card`
//!   is Coinfall's (`coinfall::card_power`, 0 while it does not act); `P_steed` is 0 until
//!   modded steeds exist.
//! - D5 hook glue (all through the hook multiplexer, owner `director`, priority -10 so it wraps
//!   `coop-rules`):
//!   - `EnemyManager.AddEnemies` prefix: the one applier of the whole capped count product
//!     `rampup x min(dial x Nf_c x tier_volume, cap_total)`; the dial is recovered from the game's
//!     multiplier (`dial x rampup`), stealers held at dial 1.0 (DECISIONS 16), Greed Knight and
//!     Archer on the boss rate (DECISIONS 12). Bosses get the seeded remainder roll. While the
//!     director applies the product, `coop-rules` skips its own multiply for that call
//!     ([`owns_add`]).
//!   - `EnemyManager.GetEnemies` wrap: the rampup for the product, and on tonight's scheduled
//!     wave the frozen plan's appends (vanilla kinds) go into the list the game spawns.
//!   - `EnemyBlueprint.Instantiate` postfix: director boss levels (`Boss.SetStartingLevel`), a
//!     side table of changed bosses restored when they go back to the pool, appended spawns
//!     counted. Purchases that need new kinds or modifiers (D6, not built) take DIFFICULTY §5.1's
//!     degraded path: the base kind or nothing, the difference refunded to the bank, logged.
//! - D7 tiers: the VeryHard `DifficultyData` values copied in memory onto the campaign's own row
//!   (and `EnemyManager`'s copies) with an undo list, never writing `difficultyLevel`; the tier is
//!   locked in the campaign's sidecar (core R4b, `sidecar.rs`); unlocks in a profile file.
//! - D8: `<home>/director.jsonl` (plan, wave and outcome lines), ctl `director` (state, set,
//!   dump_plan, probe, force_power, replan) and `wavecalc {director:{...}}`.
//!
//! The planning maths is the pure `kmp-director` crate (D2). Dawn is the first poll of a new
//! reign day: tonight's scheduled wave is read from `Director._events` and priced by a dry run of
//! `GetEnemies` (the director's product included, seeded rolls the same as at dusk), so the plan
//! knows the vanilla wave it tops up.

use crate::coop::{field_addr, invoke_inst, kingdom, lock, singleton, ACS};
use crate::ctl::{self, Command};
use crate::il2cpp::{Ptr, Runtime};
use crate::json::Json;
use crate::win::tick_ms;
use kmp_director::config::{DirectorConfig, ERefCurve, TierId};
use kmp_director::night::{NightOutcome, NightType, Rhythm};
use kmp_director::power::{Army, Defence, Ema, Power};
use kmp_director::purchase::{Action, Axis, AxisShares, Kind, PurchaseIn, PurchasePlan};
use kmp_director::threat::Category;
use kmp_director::DawnPlan;
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

pub const ID: &str = "director";

// ------------------------------------------------------------------ settings (pure)

/// `[director]` in kmp.toml (host side).
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// Master switch inside the mod (the mod itself is `[mods] director`).
    pub enabled: bool,
    /// A new campaign (no sidecar yet, reign day 1) opts in by itself at `tier`.
    pub opt_in_new: bool,
    /// Tier a campaign opts in at (locked for that campaign once it opted in).
    pub tier: TierId,
    /// Allow a tier that is not unlocked yet (tests).
    pub force_tier: bool,
    /// Copy the VeryHard dials in memory while an opted-in campaign runs (Dusk's base rule).
    pub very_hard: bool,
    /// Planner knobs (DIFFICULTY §9.1). `seed` 0 = derived from the campaign key.
    pub cfg: DirectorConfig,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { enabled: true, opt_in_new: false, tier: TierId::Dusk, force_tier: false, very_hard: true, cfg: DirectorConfig::default() }
    }
}

pub const DEFAULT_TEXT: &str = "\n[mods]\n\
# The threat director (docs/design/DIFFICULTY.md). Off unless turned on here, and then it acts\n\
# only in a campaign that opted in (opt_in_new below, or the ctl command director {set:{opt_in:true}}).\n\
director = false\n\
# Coinfall, the draft-a-writ mode (docs/design/AUGMENTS.md); settings under [coinfall]. On unless\n\
# false here. It turns the director on as well, in the same campaigns, whatever is written above.\n\
coinfall = true\n\
\n[director]\n\
# Not used in a campaign that plays Coinfall: the director always runs there.\n\
enabled = true\n\
opt_in_new = false\n\
# 0 Dusk .. 5 Last Light; locked for a campaign once it opted in.\n\
tier = 0\n";

fn num(v: &crate::config::Value) -> Option<f64> {
    match v {
        crate::config::Value::Int(i) => Some(*i as f64),
        crate::config::Value::Float(f) if f.is_finite() => Some(*f),
        _ => None,
    }
}

impl Settings {
    pub fn is_key(k: &str) -> bool {
        k.starts_with("director.")
    }

    /// One `director.key` (or a bare key from the ctl `set`); false = unknown key or bad value.
    pub fn apply(&mut self, k: &str, v: &crate::config::Value) -> bool {
        use crate::config::Value;
        let k = k.strip_prefix("director.").unwrap_or(k);
        let c = &mut self.cfg;
        let f = num(v);
        let rng = |lo: f64, hi: f64| f.filter(|x| (lo..=hi).contains(x));
        macro_rules! set {
            ($field:expr, $lo:expr, $hi:expr) => {
                match rng($lo, $hi) {
                    Some(x) => $field = x,
                    None => return false,
                }
            };
        }
        match (k, v) {
            ("enabled", Value::Bool(b)) => self.enabled = *b,
            ("opt_in_new", Value::Bool(b)) => self.opt_in_new = *b,
            ("force_tier", Value::Bool(b)) => self.force_tier = *b,
            ("very_hard", Value::Bool(b)) => self.very_hard = *b,
            ("tier", Value::Int(i)) => match TierId::from_index(*i as usize).filter(|_| *i >= 0) {
                Some(t) => self.tier = t,
                None => return false,
            },
            ("kappa", _) => set!(c.kappa, 0.01, 100.0),
            ("par", _) => set!(c.par, 0.01, 100.0),
            ("rd_floor", _) => set!(c.rd_floor, 0.0, 1.0),
            ("q_floor", _) => set!(c.q_floor, 0.0, 1.0),
            ("k_dn", _) => set!(c.k_dn, 0.0, 1.0),
            ("k_tail", _) => set!(c.k_tail, 0.0, 1.0),
            ("ceil_hard", _) => set!(c.ceil_hard, 1.0, 10.0),
            ("ema_alpha", _) => set!(c.ema_alpha, 0.0, 1.0),
            ("cap_total", _) => set!(c.cap_total, 0.1, 20.0),
            ("stress_hi", _) => set!(c.stress_hi, 0.0, 1000.0),
            ("surge_mult", _) => set!(c.surge_mult, 0.1, 10.0),
            ("surge_spend", _) => set!(c.surge_spend, 0.0, 5.0),
            ("spend_std", _) => set!(c.spend_std, 0.0, 1.0),
            ("spend_quiet", _) => set!(c.spend_quiet, 0.0, 1.0),
            ("quiet_mult", _) => set!(c.quiet_mult, 0.0, 10.0),
            ("blood_mult", _) => set!(c.blood_mult, 0.0, 10.0),
            ("bank_cap", _) => match rng(0.0, 20.0) {
                Some(x) => c.bank_cap = Some(x),
                None => return false,
            },
            ("n_cap", Value::Int(i)) if (1..=10_000).contains(i) => c.n_cap = *i as u32,
            ("entity_cap", Value::Int(i)) if (1..=2000).contains(i) => c.entity_cap = *i as u32,
            ("unlock_island", Value::Int(i)) if (1..=100).contains(i) => c.unlock_island = *i as u32,
            ("seed", Value::Int(i)) if *i >= 0 => c.seed = *i as u64,
            _ => return false,
        }
        true
    }

    pub fn json(&self) -> Json {
        let c = &self.cfg;
        Json::obj()
            .with("enabled", self.enabled)
            .with("opt_in_new", self.opt_in_new)
            .with("tier", self.tier.index())
            .with("force_tier", self.force_tier)
            .with("very_hard", self.very_hard)
            .with("kappa", c.kappa)
            .with("par", c.par)
            .with("n_cap", c.n_cap)
            .with("rd_floor", c.rd_floor)
            .with("q_floor", c.q_floor)
            .with("k_dn", c.k_dn)
            .with("k_tail", c.k_tail)
            .with("ceil_hard", c.ceil_hard)
            .with("ema_alpha", c.ema_alpha)
            .with("cap_total", c.cap_total)
            .with("entity_cap", c.entity_cap)
            .with("stress_hi", c.stress_hi)
            .with("bank_cap", c.bank_cap)
            .with("surge_mult", c.surge_mult)
            .with("surge_spend", c.surge_spend)
            .with("spend_std", c.spend_std)
            .with("quiet_mult", c.quiet_mult)
            .with("seed", c.seed)
            .with("unlock_island", c.unlock_island)
    }
}

// ------------------------------------------------------------------ kinds and categories (pure)

const ALL_KINDS: [Kind; 20] = [
    Kind::TrollWeak,
    Kind::ToughTroll,
    Kind::Squid,
    Kind::Stealer,
    Kind::Lurker,
    Kind::Crusher,
    Kind::Knight,
    Kind::Archer,
    Kind::Boss,
    Kind::BossWithStealer,
    Kind::Killer,
    Kind::Gauntlet,
    Kind::Sapper,
    Kind::Pilferer,
    Kind::Shieldbearer,
    Kind::Splitter,
    Kind::Hookflyer,
    Kind::Slinger,
    Kind::Broodmother,
    Kind::DuskRunner,
];

pub fn kind_name(k: Kind) -> String {
    format!("{k:?}")
}

pub fn kind_from_name(s: &str) -> Option<Kind> {
    ALL_KINDS.iter().copied().find(|k| kind_name(*k) == s)
}

/// The director's kind for a game `EnemyType` name (the vanilla wave priced in credits).
pub fn kind_of_enemy(name: &str) -> Option<Kind> {
    Some(match name {
        "TrollWeak" | "TrollMedium" => Kind::TrollWeak,
        "ToughTroll" | "Ogre" => Kind::ToughTroll,
        "Squid" => Kind::Squid,
        "Stealer" => Kind::Stealer,
        "Lurker" => Kind::Lurker,
        "Crusher" => Kind::Crusher,
        "Knight" => Kind::Knight,
        "Archer" => Kind::Archer,
        "Boss" => Kind::Boss,
        "BossWithStealer" => Kind::BossWithStealer,
        "KillerBoss" => Kind::Killer,
        "GauntletBoss" => Kind::Gauntlet,
        _ => return None,
    })
}

/// The game `EnemyType` name of a vanilla kind (what an append spawns).
pub fn enemy_of_kind(k: Kind) -> Option<&'static str> {
    Some(match k {
        Kind::TrollWeak => "TrollWeak",
        Kind::ToughTroll => "ToughTroll",
        Kind::Squid => "Squid",
        Kind::Stealer => "Stealer",
        Kind::Lurker => "Lurker",
        Kind::Crusher => "Crusher",
        Kind::Knight => "Knight",
        Kind::Archer => "Archer",
        Kind::Boss => "Boss",
        Kind::BossWithStealer => "BossWithStealer",
        Kind::Killer => "KillerBoss",
        Kind::Gauntlet => "GauntletBoss",
        _ => return None,
    })
}

/// Category of a game `EnemyType` for the count product (§7): stealers (dial held at 1.0),
/// bosses and crushers and Greed Knight/Archer on the boss rate (DECISIONS 12), the rest regular.
pub fn product_category(enemy: &str) -> Category {
    match enemy {
        "Stealer" | "BossWithStealer" => Category::Stealer,
        "Boss" | "KillerBoss" | "GauntletBoss" | "Crusher" | "Knight" | "Archer" => Category::Boss,
        _ => Category::Regular,
    }
}

/// Bosses that get the seeded remainder roll (§3.5): boss bodies and crushers, never a crown
/// carrier (they keep vanilla rounding).
pub fn remainder_kind(enemy: &str) -> bool {
    matches!(enemy, "Boss" | "KillerBoss" | "GauntletBoss" | "Crusher")
}

/// Enemy types whose `Boss` component takes director levels.
pub fn levelable(enemy: &str) -> bool {
    matches!(enemy, "Boss" | "KillerBoss" | "GauntletBoss")
}

/// The multiplier the director hands `AddEnemies`: `rampup x min(dial x nf x tier_volume, cap)`
/// with the dial recovered from the game's own multiplier (`dial x rampup`). Stealers use dial
/// 1.0 whatever the game's regular dial is. A zero rampup gives zero.
pub fn product_mult(game_mult: f64, rampup: f64, cat: Category, nf: f64, tier_volume: f64, cap_total: f64) -> f64 {
    if !(rampup > 0.0) || !game_mult.is_finite() {
        return 0.0;
    }
    let dial = if cat == Category::Stealer { 1.0 } else { game_mult / rampup };
    kmp_director::threat::count_mult(rampup, dial, nf, tier_volume, cap_total)
}

/// The boss remainder (§3.5, research/DIRECTOR-D1.md §1.1): the game rounds `curve x mult` with
/// banker's rounding, so the director picks the integer itself (whole part plus a seeded roll on
/// the fraction) and passes a multiplier that rounds to exactly that: `(k + 0.25) / curve`.
/// Returns (count, multiplier to pass).
pub fn remainder_mult(curve: f64, mult: f64, roll: f64) -> (u32, f64) {
    if !(curve > 0.0) || !(mult > 0.0) {
        return (0, 0.0);
    }
    let x = curve * mult;
    let whole = x.floor();
    let k = whole as u32 + u32::from(x - whole > 0.0 && roll < x - whole);
    if k == 0 {
        (0, 0.0)
    } else {
        (k, (k as f64 + 0.25) / curve)
    }
}

/// Seed of the per-call remainder roll: the run seed, the night, the enemy type and the build
/// index (the side of tonight's wave), so tonight's dry run at dawn and the real build agree.
pub fn roll_seed(run_seed: u64, ty: i32, idx: u32) -> u64 {
    run_seed ^ ((ty as u64 & 0xFFFF) << 40) ^ ((idx as u64 & 0xFF) << 56)
}

pub fn fnv64(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01B3);
    }
    h
}

// ------------------------------------------------------------------ planning (pure)

/// Everything one night's plan reads.
#[derive(Clone, Debug)]
pub struct NightIn {
    pub n: u32,
    pub players: u32,
    pub rampup: f64,
    pub power: Power,
    /// Whether `power.card` was measured (Coinfall on and read). Without it the director plans
    /// against the no-card `E_ref` curve (flat after night 80), never the long-reign table.
    pub card_measured: bool,
    pub blood: bool,
    /// The vanilla wave (all sides), by kind.
    pub vanilla: Vec<(Kind, u32)>,
    pub seen: Vec<Kind>,
    pub entity_room: u32,
    pub shares: AxisShares,
    pub weight_override: Vec<(Kind, f64)>,
}

/// Credit value of a vanilla wave (`W_v`).
pub fn w_v(vanilla: &[(Kind, u32)]) -> f64 {
    vanilla.iter().map(|(k, n)| k.credits() * *n as f64).sum()
}

/// Steps 1-4 of the dawn: measure (given), target, night type and bank, purchases.
pub fn plan_night(cfg: &DirectorConfig, rhythm: &mut Rhythm, ema: &mut Ema, x: &NightIn) -> (DawnPlan, PurchasePlan) {
    let dawn = kmp_director::plan_dawn(
        cfg,
        rhythm,
        ema,
        kmp_director::DawnIn { n: x.n, players: x.players, rampup: x.rampup, p_dawn: x.power.total(), blood: x.blood, w_v: w_v(&x.vanilla), card_measured: x.card_measured },
    );
    let t = kmp_director::config::tier(cfg.tier);
    let p = kmp_director::purchase::plan_purchases(&PurchaseIn {
        tier: t,
        n: x.n,
        night: dawn.night.night,
        credits: dawn.night.d,
        vanilla: &x.vanilla,
        seen: &x.seen,
        next_surge: None,
        shares: x.shares,
        entity_room: x.entity_room,
        weight_override: &x.weight_override,
        seed: cfg.seed,
    });
    (dawn, p)
}

/// What the game glue can carry out of a purchase plan today.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Applied {
    /// Vanilla kinds to append to tonight's wave.
    pub appends: Vec<Kind>,
    /// Director levels for tonight's vanilla bosses, in spawn order.
    pub boss_levels: Vec<u8>,
    /// Credits of degraded purchases returned to the bank.
    pub refund: f64,
    /// (kind, what, credits refunded) per degraded purchase.
    pub degraded: Vec<(Kind, &'static str, f64)>,
}

/// DIFFICULTY §5.1's degraded path while Route A kinds and modifiers (D6) are not built: a new
/// kind becomes its base kind (when that spawns here) and the price difference goes back to the
/// bank; conversions and elites change nothing and are refunded whole. Appends and boss levels
/// are carried out.
pub fn apply_routes(p: &PurchasePlan, spawnable: impl Fn(Kind) -> bool) -> Applied {
    let mut a = Applied::default();
    let body = |a: &mut Applied, k: Kind, credits: f64, what: &'static str| {
        let base = k.base();
        if k.is_new() {
            if base != Kind::Boss && spawnable(base) {
                a.appends.push(base);
                let back = (credits - base.credits()).max(0.0);
                a.refund += back;
                a.degraded.push((k, what, back));
            } else {
                a.refund += credits;
                a.degraded.push((k, what, credits));
            }
        } else if spawnable(k) {
            a.appends.push(k);
        } else {
            a.refund += credits;
            a.degraded.push((k, "not spawnable here", credits));
        }
    };
    for pu in &p.purchases {
        match &pu.action {
            Action::Append => body(&mut a, pu.kind, pu.credits, "new kind appended as its base (D6)"),
            Action::FirstContact => {
                if pu.kind == Kind::Broodmother {
                    a.refund += pu.credits;
                    a.degraded.push((pu.kind, "first contact conversion (D6)", pu.credits));
                } else {
                    body(&mut a, pu.kind, pu.credits, "first contact as its base (D6)");
                }
            }
            Action::Convert { .. } => {
                a.refund += pu.credits;
                a.degraded.push((pu.kind, "conversion (D6)", pu.credits));
            }
            Action::Elite { .. } => {
                a.refund += pu.credits;
                a.degraded.push((pu.kind, "elite modifiers (D6)", pu.credits));
            }
            Action::BossLevels { levels } => a.boss_levels.push(*levels),
        }
    }
    a
}

/// Whether a purchase of vanilla kind `k` can be appended tonight: a kind the glue spawns as an
/// extra blueprint and not zero-weighted for this wave (the same rule for the plan and wavecalc).
pub fn route_ok(k: Kind, weight_override: &[(Kind, f64)]) -> bool {
    matches!(k, Kind::TrollWeak | Kind::ToughTroll | Kind::Squid | Kind::Lurker | Kind::Crusher | Kind::Knight | Kind::Archer)
        && enemy_of_kind(k).is_some()
        && weight_override.iter().all(|w| w.0 != k || w.1 > 0.0)
}

/// The appends of build `idx` when tonight's wave is built `sides` times (once per side):
/// round-robin, so the sides differ by at most one.
pub fn side_share(appends: &[Kind], idx: usize, sides: usize) -> Vec<Kind> {
    let s = sides.max(1);
    appends.iter().enumerate().filter(|(i, _)| i % s == idx % s).map(|(_, k)| *k).collect()
}

/// Axis shares for counter-weighting, from the P breakdown (no writs yet: archers, towers, walls
/// and the rest of the army).
pub fn axis_shares(archers: f64, towers: f64, walls: f64, army_other: f64, total: f64) -> AxisShares {
    let mut s = [0.0; Axis::COUNT];
    if total > 0.0 && total.is_finite() {
        s[Axis::Archer as usize] = (archers / total).clamp(0.0, 1.0);
        s[Axis::Tower as usize] = (towers / total).clamp(0.0, 1.0);
        s[Axis::Wall as usize] = (walls / total).clamp(0.0, 1.0);
        s[Axis::Army as usize] = (army_other / total).clamp(0.0, 1.0);
    }
    s
}

/// The night's outcome from two dawn snapshots (§4.3): units and built wall segments lost.
pub fn outcome(before: &Snap, after: &Snap, crowns_dropped: u32) -> NightOutcome {
    let units_lost = before.units.iter().map(|(k, b)| b.saturating_sub(after.units.iter().find(|x| x.0 == *k).map(|x| x.1).unwrap_or(0))).sum();
    NightOutcome {
        wall_segments_lost: before.walls_built.saturating_sub(after.walls_built),
        units_lost,
        coins_stolen: 0,
        crowns_dropped,
        buildings_lost: 0,
    }
}

/// What a dawn snapshot keeps for the next dawn's outcome.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snap {
    pub units: Vec<(&'static str, u32)>,
    pub walls_built: u32,
}

fn fin(x: f64) -> Json {
    if x.is_finite() {
        Json::Num((x * 1e4).round() / 1e4)
    } else {
        Json::Null
    }
}

pub fn rhythm_json(r: &Rhythm) -> Json {
    Json::obj()
        .with("bank", fin(r.bank))
        .with("surge_timer", r.surge_timer)
        .with("surge_interval", r.surge_interval)
        .with("quiet_next", r.quiet_next)
        .with("high_streak", r.high_streak)
        .with("last_relief", r.last_relief)
        .with("forced", r.forced.iter().map(|x| Json::from(*x)).collect::<Vec<_>>())
        .with("skip_scheduled", r.skip_scheduled)
        .with("toll", r.toll)
}

pub fn rhythm_from(j: &Json, mut r: Rhythm) -> Rhythm {
    let u = |k: &str| j.num(k).filter(|x| *x >= 0.0).map(|x| x as u32);
    if let Some(b) = j.num("bank").filter(|x| x.is_finite() && *x >= 0.0) {
        r.bank = b;
    }
    if let Some(x) = u("surge_timer") {
        r.surge_timer = x;
    }
    if let Some(x) = u("surge_interval").filter(|x| *x >= 1) {
        r.surge_interval = x;
    }
    if let Some(b) = j.bool("quiet_next") {
        r.quiet_next = b;
    }
    if let Some(x) = u("high_streak") {
        r.high_streak = x;
    }
    r.last_relief = u("last_relief");
    if let Some(Json::Arr(a)) = j.get("forced") {
        r.forced = a.iter().filter_map(|v| if let Json::Num(n) = v { Some(*n as u32) } else { None }).collect();
    }
    if let Some(b) = j.bool("skip_scheduled") {
        r.skip_scheduled = b;
    }
    if let Some(b) = j.bool("toll") {
        r.toll = b;
    }
    r
}

// ------------------------------------------------------------------ runtime state

static SETTINGS: Mutex<Option<Settings>> = Mutex::new(None);

fn settings() -> Settings {
    lock(&SETTINGS).clone().unwrap_or_default()
}

/// The campaign the director is looking at.
#[derive(Clone, Debug)]
struct Campaign {
    key: String,
    opted_in: bool,
    tier: TierId,
    seed: u64,
    rhythm: Rhythm,
    ema: Ema,
    /// (rhythm, ema) before tonight's dawn plan, for `replan`.
    pre: Option<(Rhythm, Ema)>,
    seen: Vec<Kind>,
    last_n: u32,
    snap: Option<Snap>,
    dirty: bool,
    land: Option<i32>,
    /// `CampaignSaveData.reign` the counters belong to (a lost crown starts a new reign and its
    /// day count from 1 again).
    reign: i32,
}

/// Tonight's frozen plan and what happened to it.
#[derive(Clone, Debug)]
struct Frozen {
    n: u32,
    planned_at_ms: u64,
    how: &'static str,
    wave_name: String,
    wave: usize,
    td: i32,
    md: i32,
    days: i32,
    sides: u32,
    blood: bool,
    vanilla_side: Vec<Vec<(String, u32)>>,
    vanilla: Vec<(Kind, u32)>,
    applied: Applied,
    boss_levels_left: Vec<u8>,
    builds: Vec<Json>,
    appended_ptrs: Vec<usize>,
    appended_spawned: u32,
    boss_levelled: u32,
    line: Json,
}

#[derive(Default)]
struct State {
    camp: Option<Campaign>,
    plan: Option<Frozen>,
    /// Why the director is not acting (for `director` state).
    why: String,
    force_power: Option<f64>,
    unlock: [u32; 6],
    unlock_loaded: bool,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut g = lock(&STATE);
    f(g.get_or_insert_with(State::default))
}

/// Opted-in campaign, director on, this game has world authority: the hooks act.
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// Set while the director's `AddEnemies` link handed on its own product (coop-rules skips).
static OWNS_ADD: AtomicBool = AtomicBool::new(false);
/// Dry-run scope (dawn pricing, wavecalc): product applied, nothing appended or logged.
static DRY: AtomicBool = AtomicBool::new(false);
static DRY_IDX: AtomicU32 = AtomicU32::new(0);
/// The night a dry run prices (dawn runs before the plan exists, so `st.plan` is last night's).
static DRY_N: AtomicU32 = AtomicU32::new(0);
/// Tier a dry run prices with (`wavecalc {director:{tier}}`); `u32::MAX` = the campaign's.
static DRY_TIER: AtomicU32 = AtomicU32::new(u32::MAX);
static INSTALLED: AtomicBool = AtomicBool::new(false);

pub static C_ADD_APPLIED: AtomicU64 = AtomicU64::new(0);
pub static C_REMAINDER_ROLLS: AtomicU64 = AtomicU64::new(0);
pub static C_WAVES: AtomicU64 = AtomicU64::new(0);
pub static C_APPENDED: AtomicU64 = AtomicU64::new(0);
pub static C_INST: AtomicU64 = AtomicU64::new(0);
pub static C_BOSS_LEVELS: AtomicU64 = AtomicU64::new(0);
pub static C_BOSS_RESTORED: AtomicU64 = AtomicU64::new(0);

/// True while the director's `AddEnemies` link applies the product for the call in progress:
/// `coop-rules` then passes the multiplier through unchanged (one applier, DIFFICULTY §7.3).
pub fn owns_add() -> bool {
    OWNS_ADD.load(Ordering::Acquire)
}

/// The tier of the campaign the director is running now (Coinfall's draft step).
pub fn active_tier() -> Option<u8> {
    active().then(|| with_state(|st| st.camp.as_ref().map(|c| c.tier.index() as u8))).flatten()
}

pub fn active() -> bool {
    ACTIVE.load(Ordering::Acquire)
}

/// Runs `f` with the director's hooks in dry-run mode (no appends, no plan changes, no logs).
pub fn dry_scope<T>(idx: u32, n: u32, f: impl FnOnce() -> T) -> T {
    let prev = DRY.swap(true, Ordering::AcqRel);
    let prev_idx = DRY_IDX.swap(idx, Ordering::AcqRel);
    let prev_n = DRY_N.swap(n, Ordering::AcqRel);
    let r = f();
    DRY_N.store(prev_n, Ordering::Release);
    DRY_IDX.store(prev_idx, Ordering::Release);
    DRY.store(prev, Ordering::Release);
    r
}

/// A dry scope for a `GetEnemies` call made outside the director (coop-rules `wavecalc`): the
/// director's hooks then never take a side build of tonight's plan or start a late plan.
pub fn dry_scope_tonight<T>(f: impl FnOnce() -> T) -> T {
    let n = with_state(|st| st.plan.as_ref().map(|p| p.n).or(st.camp.as_ref().map(|c| c.last_n)).unwrap_or(1)).max(1);
    dry_scope(0, n, f)
}

fn jsonl(j: &Json) {
    use std::io::Write;
    let p = crate::log::home_dir().join("director.jsonl");
    match std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        Ok(mut f) => {
            let _ = writeln!(f, "{}", j.dump());
        }
        Err(e) => error!("director: cannot append {}: {e}", p.display()),
    }
}

// ------------------------------------------------------------------ game access (main thread)

/// EnemyType value <-> name, resolved at install.
static TYPES: Mutex<Vec<(i32, &'static str)>> = Mutex::new(Vec::new());
const TYPE_NAMES: [&str; 15] = ["TrollWeak", "TrollMedium", "ToughTroll", "Ogre", "Squid", "Boss", "KillerBoss", "Stealer", "BossWithStealer", "GauntletBoss", "Crusher", "Knight", "Archer", "Object", "Lurker"];

fn type_name(v: i32) -> &'static str {
    lock(&TYPES).iter().find(|t| t.0 == v).map(|t| t.1).unwrap_or("?")
}

fn type_value(name: &str) -> Option<i32> {
    lock(&TYPES).iter().find(|t| t.1 == name).map(|t| t.0)
}

unsafe fn managers_field(rt: &Runtime, name: &str) -> Option<Ptr> {
    let m = singleton(rt, "Managers")?;
    rt.get_field::<Ptr>(m, name).filter(|p| !p.is_null())
}

unsafe fn call_i32(rt: &Runtime, obj: Ptr, m: &str) -> Option<i32> {
    invoke_inst(rt, obj, m, &mut []).ok().and_then(|b| rt.unbox::<i32>(b))
}

unsafe fn call_bool(rt: &Runtime, obj: Ptr, m: &str) -> Option<bool> {
    invoke_inst(rt, obj, m, &mut []).ok().and_then(|b| rt.unbox::<u8>(b)).map(|v| v != 0)
}

unsafe fn static_bool(rt: &Runtime, class: &str, getter: &str) -> Option<bool> {
    rt.call_static(ACS, "", class, getter, &mut []).ok().and_then(|b| rt.unbox::<u8>(b)).map(|v| v != 0)
}

unsafe fn campaign_obj(rt: &Runtime) -> Option<Ptr> {
    rt.call_static(ACS, "", "CampaignSaveData", "get_current", &mut []).ok().filter(|p| !p.is_null())
}

unsafe fn rampup(rt: &Runtime, md: i32) -> Option<f64> {
    let d = managers_field(rt, "director")?;
    let mut x = md;
    invoke_inst(rt, d, "GetWaveRampupMultiplier", &mut [&mut x as *mut i32 as *mut c_void]).ok().and_then(|b| rt.unbox::<f32>(b)).map(|v| v as f64)
}

unsafe fn curve_at(rt: &Runtime, curve: Ptr, day: i32) -> Option<f64> {
    if curve.is_null() {
        return None;
    }
    let mut t = day as f32;
    invoke_inst(rt, curve, "Evaluate", &mut [&mut t as *mut f32 as *mut c_void]).ok().and_then(|b| rt.unbox::<f32>(b)).map(|v| v as f64)
}

unsafe fn list_items(rt: &Runtime, list: Ptr, max: usize) -> Vec<Ptr> {
    if list.is_null() {
        return vec![];
    }
    let size = rt.get_field::<i32>(list, "_size").unwrap_or(0).max(0) as usize;
    let items = rt.get_field::<Ptr>(list, "_items").unwrap_or(std::ptr::null_mut());
    crate::rules::array_items(rt, items, size.min(max))
}

/// (enemy type name, count) of a `List<EnemyBlueprint>`, sorted by name.
unsafe fn blueprint_counts(rt: &Runtime, list: Ptr) -> Vec<(String, u32)> {
    let mut per: Vec<(String, u32)> = Vec::new();
    for bp in list_items(rt, list, 5000) {
        let n = type_name(rt.get_field::<i32>(bp, "type").unwrap_or(-1)).to_string();
        match per.iter_mut().find(|x| x.0 == n) {
            Some(x) => x.1 += 1,
            None => per.push((n, 1)),
        }
    }
    per.sort();
    per
}

fn counts_json(v: &[(String, u32)]) -> Json {
    Json::Obj(v.iter().map(|(k, n)| (k.clone(), Json::from(*n))).collect())
}

fn total(v: &[(String, u32)]) -> u32 {
    v.iter().map(|x| x.1).sum()
}

/// Role for planning: only the game with world authority (solo or co-op host) plans.
unsafe fn has_authority(rt: &Runtime) -> bool {
    !crate::coop::is_client(rt) && static_bool(rt, "NetworkBigBoss", "get_HasWorldAuth") != Some(false)
}

// ---------------------------------------------------------------- D4 power readers

struct Measured {
    power: Power,
    /// Whether `power.card` is a reading of Coinfall's writs ([`card_power`]) and not just 0.
    card_measured: bool,
    army: Army,
    def: Defence,
    archers_pts: f64,
    towers_pts: f64,
    walls_pts: f64,
    snap: Snap,
    probes: Json,
}

unsafe fn levels_of_set(rt: &Runtime, k: Ptr, field: &str) -> Option<Vec<u8>> {
    let set = rt.get_field::<Ptr>(k, field)?;
    if set.is_null() {
        return Some(vec![]);
    }
    let items = crate::counter::set_items(rt, set)?;
    Some(items.into_iter().map(|o| rt.get_field::<i32>(o, "level").unwrap_or(0).clamp(0, 255) as u8).collect())
}

unsafe fn live_count(rt: &Runtime, class: &str) -> u32 {
    crate::rules::find_objects(rt, class).len() as u32
}

/// Coinfall's `P_card` read now: the writs held, weighed (AUGMENTS §2.7). `None` = Coinfall does
/// not act in this campaign. `Some` (0 writs held is `Some(0.0)`) moves the campaign from the
/// no-card `E_ref` table to the long one.
fn card_power() -> Option<f64> {
    crate::coinfall::card_power()
}

/// DIFFICULTY §3.3 `P_army + P_def` read now (host or solo), plus the D4 completeness probes:
/// the pikeman and worker sets against live objects (a client registers no pikemen, research
/// DIRECTOR-D1 §2.1). Towers have no hit points in this build (§2.2), so the tower term is levels.
unsafe fn measure(rt: &Runtime) -> Measured {
    let counts = crate::counter::counts_now(rt);
    let get = |k: &str| counts.iter().find(|c| c.0 == k).and_then(|c| c.1).unwrap_or(0).max(0) as u32;
    let army = Army {
        archers: get("archers"),
        pikemen: get("pikemen"),
        knights: get("knights") + get("squires"),
        berserkers: get("berserkers"),
        ninjas: get("ninjas"),
        javelins: get("javelin_throwers"),
        builders: get("builders"),
        farmers: get("farmers"),
    };
    let k = kingdom(rt);
    let walls = k.and_then(|k| levels_of_set(rt, k, "_walls")).unwrap_or_default();
    let towers = k.and_then(|k| levels_of_set(rt, k, "_towers")).unwrap_or_default();
    let def = Defence { wall_levels: walls.clone(), ballistas: live_count(rt, "Ballista"), catapults: live_count(rt, "Catapult"), tower_levels: towers.clone() };
    let walls_pts: f64 = walls.iter().map(|l| kmp_director::power::wall_points(*l)).sum();
    let towers_pts: f64 = towers.iter().map(|l| 2.0 * *l as f64).sum();
    let card = card_power();
    let power = Power { card: card.unwrap_or(0.0), army: kmp_director::power::p_army(&army), def: kmp_director::power::p_def(&def), steed: 0.0 };
    let snap = Snap {
        units: vec![
            ("archers", army.archers),
            ("pikemen", army.pikemen),
            ("knights", army.knights),
            ("berserkers", army.berserkers),
            ("ninjas", army.ninjas),
            ("javelins", army.javelins),
            ("builders", army.builders),
            ("farmers", army.farmers),
        ],
        walls_built: walls.iter().filter(|l| **l > 0).count() as u32,
    };
    let probes = Json::obj()
        .with("pikemen_set", army.pikemen)
        .with("pikemen_live", live_count(rt, "Pikeman"))
        .with("workers_set", army.builders)
        .with("workers_live", live_count(rt, "Worker"))
        .with("tower_hp", "none in this build: the tower term is levels only (DIRECTOR-D1 2.2)");
    Measured { power, card_measured: card.is_some(), army, def, archers_pts: army.archers as f64, towers_pts, walls_pts, snap, probes }
}

fn army_json(a: &Army) -> Json {
    Json::obj()
        .with("archers", a.archers)
        .with("pikemen", a.pikemen)
        .with("knights", a.knights)
        .with("berserkers", a.berserkers)
        .with("ninjas", a.ninjas)
        .with("javelins", a.javelins)
        .with("builders", a.builders)
        .with("farmers", a.farmers)
}

fn def_json(d: &Defence) -> Json {
    Json::obj()
        .with("wall_levels", d.wall_levels.iter().map(|l| Json::from(*l as u32)).collect::<Vec<_>>())
        .with("tower_levels", d.tower_levels.iter().map(|l| Json::from(*l as u32)).collect::<Vec<_>>())
        .with("ballistas", d.ballistas)
        .with("catapults", d.catapults)
}

fn power_json(p: &Power) -> Json {
    Json::obj().with("P_card", fin(p.card)).with("P_army", fin(p.army)).with("P_def", fin(p.def)).with("P_steed", fin(p.steed)).with("P", fin(p.total()))
}

// ---------------------------------------------------------------- D7 VeryHard override

/// DifficultyData fields copied from the VeryHard row (never `difficultyLevel`, the name or the
/// achievement flag).
const DIFF_FIELDS: [&str; 12] = [
    "difficultyMultiplier",
    "difficultyMultiplierBosses",
    "difficultyMultiplierBBBCrushers",
    "retaliationMultiplier",
    "portalDefenseMultiplier",
    "eventMultiplier",
    "portalHealthAddition",
    "levelSizeAddition",
    "maskedTrollHealthAddition",
    "BerryBushCount",
    "FallingStoneToughTrollChance",
    "BBBDefenseCooldown",
];
/// `EnemyManager` copies made in its `Awake`.
const EM_FIELDS: [&str; 3] = ["difficultyMultiplier", "difficultyMultiplierBosses", "difficultyMultiplierBBBCrushers"];
const VERY_HARD: i32 = 4;

/// One 4-byte write to undo: (object, address, old bytes, is the object a scene object).
#[derive(Clone, Copy, Debug)]
struct Undo {
    obj: usize,
    addr: usize,
    old: [u8; 4],
    scene: bool,
}

static UNDO: Mutex<Vec<Undo>> = Mutex::new(Vec::new());
static OVERRIDE_INFO: Mutex<String> = Mutex::new(String::new());

unsafe fn write4(obj: Ptr, addr: usize, new: [u8; 4], scene: bool) -> bool {
    let cur = *(addr as *const [u8; 4]);
    if cur == new {
        return false;
    }
    let mut u = lock(&UNDO);
    if !u.iter().any(|x| x.addr == addr) {
        u.push(Undo { obj: obj as usize, addr, old: cur, scene });
    }
    *(addr as *mut [u8; 4]) = new;
    true
}

unsafe fn difficulty_rows(rt: &Runtime) -> Vec<Ptr> {
    let Some(bh) = singleton(rt, "BiomeHolder") else { return vec![] };
    let Some(list) = rt.get_field::<Ptr>(bh, "_difficultyLevels").filter(|p| !p.is_null()) else { return vec![] };
    list_items(rt, list, 16)
}

/// Copies the VeryHard row's dials onto the campaign's own row and the live `EnemyManager`
/// (each changed 4-byte field once on the undo list). Returns the number of fields written.
unsafe fn apply_very_hard(rt: &Runtime) -> Result<usize, String> {
    let cs = campaign_obj(rt).ok_or("no campaign")?;
    let level = rt.get_field::<i32>(cs, "difficultyLevel").ok_or("CampaignSaveData.difficultyLevel unreadable")?;
    let rows = difficulty_rows(rt);
    let row = |lv: i32| rows.iter().copied().find(|r| rt.get_field::<i32>(*r, "difficultyLevel") == Some(lv));
    let vh = row(VERY_HARD).ok_or("no VeryHard DifficultyData row")?;
    let cur = row(level).ok_or_else(|| format!("no DifficultyData row for level {level}"))?;
    let mut n = 0;
    if cur != vh {
        for f in DIFF_FIELDS {
            let (Some(src), Some(dst)) = (field_addr(rt, vh, f), field_addr(rt, cur, f)) else { continue };
            if write4(cur, dst, *(src as *const [u8; 4]), false) {
                n += 1;
            }
        }
    }
    if let Some(em) = managers_field(rt, "enemies") {
        for f in EM_FIELDS {
            let (Some(src), Some(dst)) = (field_addr(rt, vh, f), field_addr(rt, em, f)) else { continue };
            if write4(em, dst, *(src as *const [u8; 4]), true) {
                n += 1;
            }
        }
    }
    let vhv = |f: &str| field_addr(rt, vh, f).map(|a| *(a as *const f32) as f64);
    let info = format!(
        "campaign difficulty {level}; VeryHard dials regular {:?} boss {:?} crusher {:?}; undo entries {}",
        vhv("difficultyMultiplier"),
        vhv("difficultyMultiplierBosses"),
        vhv("difficultyMultiplierBBBCrushers"),
        lock(&UNDO).len()
    );
    if n > 0 {
        info!("director: VeryHard override wrote {n} fields ({info})");
    }
    *lock(&OVERRIDE_INFO) = info;
    Ok(n)
}

/// Puts every overridden field back. Scene objects (`EnemyManager`) are restored only while the
/// same object is still the live one; a destroyed scene object is skipped (its successor read the
/// restored asset values in its own `Awake`).
unsafe fn undo_very_hard(rt: Option<&Runtime>, why: &str) {
    let list = std::mem::take(&mut *lock(&UNDO));
    if list.is_empty() {
        return;
    }
    let em = rt.and_then(|rt| managers_field(rt, "enemies")).map(|p| p as usize);
    let mut done = 0;
    for u in list.iter().rev() {
        if u.scene && Some(u.obj) != em {
            continue;
        }
        *(u.addr as *mut [u8; 4]) = u.old;
        done += 1;
    }
    info!("director: VeryHard override undone ({why}): {done} of {} fields restored", list.len());
    lock(&OVERRIDE_INFO).clear();
}

// ---------------------------------------------------------------- sidecar (campaign state)

fn camp_json(c: &Campaign) -> Json {
    Json::obj()
        .with("v", 1)
        .with("key", c.key.clone())
        .with("opted_in", c.opted_in)
        .with("tier", c.tier.index())
        .with("tier_name", c.tier.name())
        .with("seed", format!("{:016x}", c.seed))
        .with("last_n", c.last_n)
        .with("reign", c.reign)
        .with("ema", c.ema.value.map(fin))
        .with("rhythm", rhythm_json(&c.rhythm))
        .with("seen", c.seen.iter().map(|k| Json::from(kind_name(*k))).collect::<Vec<_>>())
}

fn camp_from(j: &Json, key: &str, s: &Settings) -> Campaign {
    let tier = j.num("tier").and_then(|t| TierId::from_index(t as usize)).unwrap_or(s.tier);
    let seed = j.str("seed").and_then(|h| u64::from_str_radix(h, 16).ok()).unwrap_or_else(|| derive_seed(s, key));
    let base = Rhythm::new(&cfg_for(s, tier, seed), kmp_director::config::tier(tier));
    Campaign {
        key: key.to_string(),
        opted_in: j.bool("opted_in").unwrap_or(false),
        tier,
        seed,
        rhythm: j.get("rhythm").map(|r| rhythm_from(r, base.clone())).unwrap_or(base),
        ema: Ema { value: j.num("ema").filter(|x| x.is_finite()) },
        pre: None,
        seen: match j.get("seen") {
            Some(Json::Arr(a)) => a.iter().filter_map(|v| if let Json::Str(s) = v { kind_from_name(s) } else { None }).collect(),
            _ => vec![],
        },
        last_n: j.num("last_n").map(|x| x.max(0.0) as u32).unwrap_or(0),
        snap: None,
        dirty: false,
        land: None,
        reign: j.num("reign").map(|x| x as i32).unwrap_or(REIGN_UNKNOWN),
    }
}

fn derive_seed(s: &Settings, key: &str) -> u64 {
    if s.cfg.seed != 0 {
        s.cfg.seed
    } else {
        fnv64(key) | 1
    }
}

/// The planner config for a campaign: the settings with its locked tier and seed.
fn cfg_for(s: &Settings, tier: TierId, seed: u64) -> DirectorConfig {
    let mut c = s.cfg.clone();
    c.tier = tier;
    c.seed = seed;
    c
}

/// A state with no reign number (an old sidecar, or one just made): it takes the game's. Reigns
/// count from 0, so 0 must not mean this: the first reign's file, written when its crown was lost,
/// was taken for the next reign's after a relaunch, night counter and all.
const REIGN_UNKNOWN: i32 = -1;

fn new_campaign(key: &str, s: &Settings, tier: TierId) -> Campaign {
    let seed = derive_seed(s, key);
    let c = cfg_for(s, tier, seed);
    Campaign {
        key: key.to_string(),
        opted_in: true,
        tier,
        seed,
        rhythm: Rhythm::new(&c, kmp_director::config::tier(tier)),
        ema: Ema::default(),
        pre: None,
        seen: vec![],
        last_n: 0,
        snap: None,
        dirty: true,
        land: None,
        reign: REIGN_UNKNOWN,
    }
}

/// A sidecar whose counters are ahead of the game's (a later reign, or the same reign further on
/// than today). Campaign keys are per-campaign ids now (sidecar.rs registry), so this is only a
/// backstop: a campaign replaced in its slot while the mod was off, on the same day of the year
/// and in the same biome, keeps the old id; the old campaign's file is then kept as `-prev`.
/// Nights a sidecar may be ahead of the game and still belong to it: it is written at dawn as
/// well as after a game save, so a reloaded save can be a little behind it.
pub const STALE_SLACK: u32 = 3;

pub fn stale_sidecar(saved_reign: i32, saved_n: u32, reign: i32, n: u32) -> bool {
    saved_reign > reign || (saved_reign == reign && saved_n > n + STALE_SLACK)
}

/// No per-campaign fingerprint exists in the save: island 0's `IslandSaveData.realStartDateTime`
/// looked like one but is stamped when the island is loaded (review run: it changed when the host
/// started its session and again on every reload), so it must never decide which campaign a file
/// belongs to.

const PROFILE_KEY: &str = "profile";

fn unlock_json(best: &[u32; 6]) -> Json {
    Json::obj().with("best_island_cleared", best.iter().map(|x| Json::from(*x)).collect::<Vec<_>>())
}

fn load_unlocks(st: &mut State) {
    if st.unlock_loaded {
        return;
    }
    st.unlock_loaded = true;
    if let Ok(Some(j)) = crate::sidecar::load(ID, PROFILE_KEY) {
        if let Some(Json::Arr(a)) = j.get("best_island_cleared") {
            for (i, v) in a.iter().take(6).enumerate() {
                if let Json::Num(n) = v {
                    st.unlock[i] = n.max(0.0) as u32;
                }
            }
        }
    }
}

/// Writes the campaign's sidecar now (host only: callers checked authority).
fn flush_now(c: &mut Campaign, why: &str) {
    if crate::sidecar::key_deleted(&c.key) {
        // The game deleted or replaced this campaign: its files went with it (R4b).
        c.dirty = false;
        info!("director: sidecar {} not written ({why}): the campaign was deleted", c.key);
        return;
    }
    if crate::sidecar::save(ID, &c.key, &camp_json(c)).is_ok() {
        c.dirty = false;
        info!("director: sidecar {} written ({why}): tier {} n {} bank {:.2}", c.key, c.tier.name(), c.last_n, c.rhythm.bank);
    }
}

/// Core sidecar flusher: after the game saved, write dirty campaign state.
fn flush_after_save(why: &str) {
    with_state(|st| {
        if let Some(c) = st.camp.as_mut().filter(|c| c.opted_in && c.dirty) {
            if ACTIVE.load(Ordering::Acquire) {
                flush_now(c, why);
            }
        }
    });
}

// ---------------------------------------------------------------- hooks

macro_rules! tramp {
    ($slot:ident, $ty:ty) => {
        std::mem::transmute::<usize, $ty>($slot.load(Ordering::Acquire))
    };
}

static T_ADD: AtomicUsize = AtomicUsize::new(0);
static T_GETEN: AtomicUsize = AtomicUsize::new(0);
static T_INST: AtomicUsize = AtomicUsize::new(0);
type AddFn = unsafe extern "C-unwind" fn(Ptr, i32, Ptr, i32, f32, Ptr, *mut Ptr, *const c_void);
type GetEnFn = unsafe extern "C-unwind" fn(Ptr, Ptr, i32, i32, i32, u8, *const c_void) -> Ptr;
type InstFn = unsafe extern "C-unwind" fn(Ptr, *const [f32; 3], Ptr, *const c_void) -> Ptr;

/// The wave `GetEnemies` is building, for the nested `AddEnemies` calls.
#[derive(Clone, Debug)]
struct WaveCtx {
    dry: bool,
    rampup: f64,
    seed: u64,
    n: u32,
    idx: u32,
    tier_volume: f64,
    cap_total: f64,
    /// Tonight's planned wave, built for the idx-th time.
    tonight: bool,
    /// (type, curve count, game mult, our mult, rolled count) per AddEnemies call.
    adds: Vec<(i32, f64, f32, f32, Option<u32>)>,
}

static CTX: Mutex<Option<WaveCtx>> = Mutex::new(None);

unsafe fn before_geten(rt: &Runtime, wave: Ptr, td: i32, md: i32) -> Option<WaveCtx> {
    if !ACTIVE.load(Ordering::Acquire) {
        return None;
    }
    let s = settings();
    let ramp = rampup(rt, md).unwrap_or(1.0);
    let dry = DRY.load(Ordering::Acquire);
    let dry_tier = TierId::from_index(DRY_TIER.load(Ordering::Acquire) as usize).filter(|_| dry);
    let (seed, n, tier, idx, tonight) = with_state(|st| {
        if dry && st.camp.is_none() {
            // wavecalc before any campaign was seen: settings tier, a fixed seed.
            return Some((derive_seed(&s, "wavecalc"), DRY_N.load(Ordering::Acquire), dry_tier.unwrap_or(s.tier), DRY_IDX.load(Ordering::Acquire), false));
        }
        let c = st.camp.as_ref()?;
        let (idx, tonight) = match st.plan.as_ref() {
            _ if dry => (DRY_IDX.load(Ordering::Acquire), false),
            Some(p) if p.wave == wave as usize && p.td == td && (p.builds.len() as u32) < p.sides => (p.builds.len() as u32, true),
            _ => (0, false),
        };
        // The roll seed's night: the night a dry run prices, else tonight's plan (the same n, so
        // the dawn pricing and the dusk build roll alike).
        let n = if dry { DRY_N.load(Ordering::Acquire) } else { st.plan.as_ref().map(|p| p.n).unwrap_or(c.last_n) };
        Some((c.seed, n, dry_tier.unwrap_or(c.tier), idx, tonight))
    })?;
    let t = kmp_director::config::tier(tier);
    Some(WaveCtx { dry, rampup: ramp, seed, n, idx, tier_volume: t.tier_volume, cap_total: s.cfg.cap_total, tonight, adds: vec![] })
}

unsafe extern "C-unwind" fn h_add(this: Ptr, ty: i32, curve: Ptr, day: i32, mult: f32, list: Ptr, log: *mut Ptr, mi: *const c_void) {
    let ours = catch_unwind(AssertUnwindSafe(|| {
        let ctx = lock(&CTX).clone()?;
        let s = crate::shared()?;
        let name = type_name(ty);
        let cat = product_category(name);
        let pc = match cat {
            Category::Regular => crate::players::Cat::Regular,
            Category::Boss => crate::players::Cat::Boss,
            Category::Stealer => crate::players::Cat::Stealer,
        };
        let nf = crate::players::players().wave_factor(pc);
        let m = product_mult(mult as f64, ctx.rampup, cat, nf, ctx.tier_volume, ctx.cap_total);
        let c = curve_at(&s.rt, curve, day).unwrap_or(0.0);
        let (out, rolled) = if remainder_kind(name) && c > 0.0 && m > 0.0 {
            let mut rng = kmp_director::purchase::remainder_rng(roll_seed(ctx.seed, ty, ctx.idx), ctx.n);
            let (k, mm) = remainder_mult(c, m, rng.next_f64());
            C_REMAINDER_ROLLS.fetch_add(1, Ordering::Relaxed);
            (mm, Some(k))
        } else {
            (m, None)
        };
        if let Some(cx) = lock(&CTX).as_mut() {
            cx.adds.push((ty, c, mult, out as f32, rolled));
        }
        Some(out as f32)
    }));
    match ours {
        Ok(Some(m)) => {
            C_ADD_APPLIED.fetch_add(1, Ordering::Relaxed);
            // Cleared on drop, so a managed exception unwinding through the trampoline cannot
            // leave coop-rules passing every later call through unscaled.
            let _own = Flag::set(&OWNS_ADD);
            tramp!(T_ADD, AddFn)(this, ty, curve, day, m, list, log, mi);
        }
        _ => {
            OWNS_ADD.store(false, Ordering::Release);
            tramp!(T_ADD, AddFn)(this, ty, curve, day, mult, list, log, mi)
        }
    }
}

/// Sets an atomic flag for a scope; clears it on drop (unwinding included).
struct Flag(&'static AtomicBool);

impl Flag {
    fn set(f: &'static AtomicBool) -> Flag {
        f.store(true, Ordering::Release);
        Flag(f)
    }
}

impl Drop for Flag {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// Puts the outer `GetEnemies` context back on drop (unwinding included), so a throw inside the
/// game's build never leaves a stale context for the next `AddEnemies` call.
struct CtxScope(Option<WaveCtx>);

impl Drop for CtxScope {
    fn drop(&mut self) {
        *lock(&CTX) = self.0.take();
    }
}

unsafe extern "C-unwind" fn h_geten(this: Ptr, wave: Ptr, td: i32, md: i32, days: i32, logs: u8, mi: *const c_void) -> Ptr {
    let ctx = catch_unwind(AssertUnwindSafe(|| crate::shared().and_then(|s| before_geten(&s.rt, wave, td, md)))).ok().flatten();
    let on = ctx.is_some();
    // Always set (None when the director is not acting), restored when this call ends.
    let outer = std::mem::replace(&mut *lock(&CTX), ctx);
    let scope = CtxScope(outer);
    let r = tramp!(T_GETEN, GetEnFn)(this, wave, td, md, days, logs, mi);
    if on {
        let ctx = lock(&CTX).take();
        drop(scope);
        let _ = catch_unwind(AssertUnwindSafe(|| {
            if let (Some(c), Some(s)) = (ctx, crate::shared()) {
                after_geten(&s.rt, c, wave, td, md, days, r);
            }
        }));
    }
    r
}

unsafe fn wave_name(rt: &Runtime, wave: Ptr) -> String {
    invoke_inst(rt, wave, "get_name", &mut []).ok().and_then(|s| rt.read_string(s)).unwrap_or_default()
}

fn adds_json(adds: &[(i32, f64, f32, f32, Option<u32>)]) -> Json {
    Json::Arr(
        adds.iter()
            .filter(|a| a.1 > 0.0)
            .map(|(ty, c, gm, om, k)| Json::obj().with("type", type_name(*ty)).with("curve", fin(*c)).with("game_mult", fin(*gm as f64)).with("mult", fin(*om as f64)).with("rolled", *k))
            .collect(),
    )
}

/// Builds a new blueprint like `template` but of enemy type `ty`.
unsafe fn new_blueprint(rt: &Runtime, template: Ptr, ty: i32) -> Option<Ptr> {
    let k = rt.class(ACS, "", "EnemyBlueprint")?;
    let o = rt.new_object(k).ok()?;
    for f in ["trollRetreatAtDawn", "waveID", "waveType"] {
        if let (Some(src), Some(dst)) = (field_addr(rt, template, f), field_addr(rt, o, f)) {
            let w = if f == "trollRetreatAtDawn" { 1 } else { 4 };
            std::ptr::copy_nonoverlapping(src as *const u8, dst as *mut u8, w);
        }
    }
    *(field_addr(rt, o, "type")? as *mut i32) = ty;
    Some(o)
}

unsafe fn after_geten(rt: &Runtime, ctx: WaveCtx, wave: Ptr, td: i32, md: i32, days: i32, list: Ptr) {
    if ctx.dry || list.is_null() {
        return;
    }
    C_WAVES.fetch_add(1, Ordering::Relaxed);
    let vanilla = blueprint_counts(rt, list);
    let name = wave_name(rt, wave);
    if !ctx.tonight {
        // A wave the plan was not made for (portal defence, events, or a night planned late):
        // only the product applies. A scheduled wave with no plan yet gets a late plan.
        let wtype = rt.get_field::<i32>(wave, "type").unwrap_or(-1);
        let late = (1..=3).contains(&wtype) && with_state(|st| st.plan.is_none() || st.plan.as_ref().map(|p| p.n) != st.camp.as_ref().map(|c| reign_n_cached(c)));
        info!("director: wave '{name}' day {td} (mult day {md}, island day {days}) rampup {:.2}: product only -> {} enemies {:?}; adds {}", ctx.rampup, total(&vanilla), vanilla, adds_json(&ctx.adds).dump());
        if late && late_plan(rt, wave, &name, td, md, days, wtype, &vanilla) {
            // The late plan treats this build as side 0 of tonight's wave.
            apply_to_build(rt, list, wave, &name, td, 0, vanilla, &ctx);
        }
        return;
    }
    apply_to_build(rt, list, wave, &name, td, ctx.idx, vanilla, &ctx);
}

/// The last planned reign day (set by `plan_now`); a late plan is wanted when it is not today.
fn reign_n_cached(c: &Campaign) -> u32 {
    TODAY_N.load(Ordering::Acquire).max(c.last_n)
}

static TODAY_N: AtomicU32 = AtomicU32::new(0);

/// Tonight's wave, build `idx`: appends this side's share, records what was built.
unsafe fn apply_to_build(rt: &Runtime, list: Ptr, wave: Ptr, name: &str, td: i32, idx: u32, vanilla: Vec<(String, u32)>, ctx: &WaveCtx) {
    let share = with_state(|st| {
        let p = st.plan.as_ref()?;
        if p.wave != wave as usize || p.td != td {
            return None;
        }
        Some((side_share(&p.applied.appends, idx as usize, p.sides as usize), p.vanilla_side.get(idx as usize).cloned(), p.n))
    });
    let Some((share, planned, n)) = share else { return };
    let template = list_items(rt, list, 1).first().copied();
    let mut added: Vec<usize> = Vec::new();
    let mut failed = 0;
    for k in &share {
        let ty = enemy_of_kind(*k).and_then(type_value);
        match (template, ty) {
            (Some(t), Some(ty)) => match new_blueprint(rt, t, ty) {
                Some(bp) if invoke_inst(rt, list, "Add", &mut [bp]).is_ok() => added.push(bp as usize),
                _ => failed += 1,
            },
            _ => failed += 1,
        }
    }
    C_APPENDED.fetch_add(added.len() as u64, Ordering::Relaxed);
    let after = blueprint_counts(rt, list);
    let planned_total = planned.as_ref().map(|p| total(p));
    let matches = planned.as_ref().map(|p| *p == vanilla);
    let line = Json::obj()
        .with("event", "wave")
        .with("n", n)
        .with("side_build", idx)
        .with("wave", name)
        .with("td", td)
        .with("rampup", fin(ctx.rampup))
        .with("players", crate::players::players().wave_players())
        .with("planned_vanilla", planned.as_ref().map(|p| counts_json(p)))
        .with("planned_vanilla_total", planned_total)
        .with("actual_vanilla", counts_json(&vanilla))
        .with("actual_vanilla_total", total(&vanilla))
        .with("vanilla_matches_plan", matches)
        .with("appends_planned", share.iter().map(|k| Json::from(kind_name(*k))).collect::<Vec<_>>())
        .with("appended", added.len())
        .with("append_failed", failed)
        .with("final", counts_json(&after))
        .with("final_total", total(&after))
        .with("adds", adds_json(&ctx.adds));
    info!(
        "director: night {n} wave '{name}' build {idx}: vanilla {} (planned {:?}, match {:?}), appended {} of {} planned -> {} enemies {:?}",
        total(&vanilla),
        planned_total,
        matches,
        added.len(),
        share.len(),
        total(&after),
        after
    );
    jsonl(&line);
    with_state(|st| {
        if let Some(p) = st.plan.as_mut() {
            p.builds.push(line);
            p.appended_ptrs.extend(added);
        }
    });
}

/// Side table of director-levelled bosses: (GC handle of the boss component, level before). The
/// handle keeps the managed object alive, so the table never holds a freed pointer after a scene
/// change (a destroyed Unity object is still a valid managed object; calls on it fail cleanly).
static LEVELLED: Mutex<Vec<(usize, i32)>> = Mutex::new(Vec::new());

unsafe fn boss_component(rt: &Runtime, enemy: Ptr) -> Option<Ptr> {
    let k = rt.class(ACS, "", "Boss")?;
    let t = rt.type_object(k)?;
    invoke_inst(rt, enemy, "GetComponent", &mut [t]).ok().filter(|p| !p.is_null())
}

unsafe fn set_level(rt: &Runtime, boss: Ptr, level: i32) -> bool {
    let mut l = level;
    invoke_inst(rt, boss, "SetStartingLevel", &mut [&mut l as *mut i32 as *mut c_void]).is_ok()
}

unsafe fn after_instantiate(rt: &Runtime, bp: Ptr, enemy: Ptr) {
    C_INST.fetch_add(1, Ordering::Relaxed);
    let ty = rt.get_field::<i32>(bp, "type").unwrap_or(-1);
    let name = type_name(ty);
    let lv = with_state(|st| {
        let p = st.plan.as_mut()?;
        if p.appended_ptrs.contains(&(bp as usize)) {
            p.appended_spawned += 1;
        }
        if levelable(name) && !p.boss_levels_left.is_empty() {
            p.boss_levelled += 1;
            Some(p.boss_levels_left.remove(0))
        } else {
            None
        }
    });
    if !levelable(name) {
        return;
    }
    let Some(boss) = boss_component(rt, enemy) else { return };
    // A pooled boss spawned again before the tick restored it: restore first.
    let prev = {
        let mut t = lock(&LEVELLED);
        t.iter().position(|e| (rt.api.il2cpp_gchandle_get_target)(e.0) == boss).map(|i| t.remove(i))
    };
    if let Some((h, orig)) = prev {
        set_level(rt, boss, orig);
        (rt.api.il2cpp_gchandle_free)(h);
        C_BOSS_RESTORED.fetch_add(1, Ordering::Relaxed);
    }
    let Some(add) = lv else { return };
    let orig = rt.get_field::<i32>(boss, "level").unwrap_or(0);
    if set_level(rt, boss, orig + add as i32) {
        C_BOSS_LEVELS.fetch_add(1, Ordering::Relaxed);
        lock(&LEVELLED).push(((rt.api.il2cpp_gchandle_new)(boss, false), orig));
        info!("director: {name} levelled {orig} -> {} (+{add})", orig + add as i32);
    }
}

unsafe extern "C-unwind" fn h_inst(this: Ptr, pos: *const [f32; 3], parent: Ptr, mi: *const c_void) -> Ptr {
    let r = tramp!(T_INST, InstFn)(this, pos, parent, mi);
    if ACTIVE.load(Ordering::Acquire) && !r.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            if let Some(s) = crate::shared() {
                after_instantiate(&s.rt, this, r);
            }
        }));
    }
    r
}

/// Restores bosses that went back to the pool (inactive) to the level they had before.
unsafe fn restore_pooled(rt: &Runtime) {
    let entries: Vec<(usize, i32)> = lock(&LEVELLED).clone();
    for (h, orig) in entries {
        let b = (rt.api.il2cpp_gchandle_get_target)(h);
        let alive = if b.is_null() { None } else { invoke_inst(rt, b, "get_gameObject", &mut []).ok().filter(|g| !g.is_null()).and_then(|g| call_bool(rt, g, "get_activeInHierarchy")) };
        if alive != Some(true) {
            if !b.is_null() {
                set_level(rt, b, orig);
            }
            lock(&LEVELLED).retain(|e| e.0 != h);
            (rt.api.il2cpp_gchandle_free)(h);
            C_BOSS_RESTORED.fetch_add(1, Ordering::Relaxed);
            info!("director: pooled boss restored to level {orig}");
        }
    }
}

// ---------------------------------------------------------------- dawn planning

struct TonightWave {
    wave: Ptr,
    name: String,
    td: i32,
    md: i32,
    days: i32,
    sides: u32,
    wtype: i32,
    from: &'static str,
    today: i32,
}

/// Every `DirectorEvent` (type, startDay, side, target days, wave).
unsafe fn director_events(rt: &Runtime) -> Vec<(i32, i32, i32, i32, i32, i32, Ptr)> {
    let Some(d) = managers_field(rt, "director") else { return vec![] };
    let Some(list) = invoke_inst(rt, d, "get_events", &mut []).ok().filter(|p| !p.is_null()) else { return vec![] };
    list_items(rt, list, 4000)
        .into_iter()
        .map(|e| {
            let g = |f: &str| rt.get_field::<i32>(e, f).unwrap_or(-1);
            let w = invoke_inst(rt, e, "get_wave", &mut []).unwrap_or(std::ptr::null_mut());
            (g("type"), g("startDay"), g("side"), g("waveTargetDay"), g("multiplierDay"), g("crownStealerTargetDay"), w)
        })
        .collect()
}

const EV_SPAWN_WAVE: i32 = 2;
const EV_SCHEDULE_WAVE: i32 = 4;

/// Tonight's scheduled wave: the `SpawnWave` events of today if `ScheduleWaveToday` already ran,
/// else today's `ScheduleWave` events with the arguments `ScheduleWaveToday` will use.
unsafe fn tonight_wave(rt: &Runtime) -> Result<TonightWave, String> {
    let d = managers_field(rt, "director").ok_or("no Director")?;
    let sched = call_i32(rt, d, "get_CurrentSchedulerDay");
    let island = call_i32(rt, d, "get_CurrentIslandDays");
    let evs = director_events(rt);
    for today in [sched, island].into_iter().flatten() {
        for (ty, from) in [(EV_SPAWN_WAVE, "SpawnWave"), (EV_SCHEDULE_WAVE, "ScheduleWave")] {
            let hits: Vec<_> = evs.iter().filter(|e| e.0 == ty && e.1 == today && !e.6.is_null()).collect();
            let Some(first) = hits.first() else { continue };
            let wave = first.6;
            let sides = hits.iter().filter(|e| e.6 == wave).count() as u32;
            let (td, md, days) = if ty == EV_SPAWN_WAVE {
                (first.3, first.4, first.5)
            } else {
                (
                    call_i32(rt, d, "get_CurrentDayForSpawning").ok_or("CurrentDayForSpawning")?,
                    call_i32(rt, d, "get_CurrentDaysSinceFirstLandingThisReign").ok_or("CurrentDaysSinceFirstLandingThisReign")?,
                    island.ok_or("CurrentIslandDays")?,
                )
            };
            return Ok(TonightWave { wave, name: wave_name(rt, wave), td, md, days, sides, wtype: rt.get_field::<i32>(wave, "type").unwrap_or(-1), from, today });
        }
    }
    Err(format!("no wave event for today (scheduler day {sched:?}, island day {island:?})"))
}

/// Dry run of `GetEnemies` (product and seeded rolls as at dusk), counts by type name.
unsafe fn dry_build(rt: &Runtime, w: &TonightWave, idx: u32, n: u32) -> Result<Vec<(String, u32)>, String> {
    let em = managers_field(rt, "enemies").ok_or("Managers.enemies is null")?;
    let (mut td, mut md, mut days, mut logs) = (w.td, w.md, w.days, 0u8);
    let r = dry_scope(idx, n, || {
        invoke_inst(
            rt,
            em,
            "GetEnemies",
            &mut [w.wave, &mut td as *mut i32 as *mut c_void, &mut md as *mut i32 as *mut c_void, &mut days as *mut i32 as *mut c_void, &mut logs as *mut u8 as *mut c_void],
        )
    })?;
    Ok(blueprint_counts(rt, r))
}

unsafe fn spawnable(rt: &Runtime, k: Kind) -> bool {
    let Some(ty) = enemy_of_kind(k).and_then(type_value) else { return false };
    let Some(em) = managers_field(rt, "enemies") else { return false };
    let mut t = ty;
    invoke_inst(rt, em, "GetPrefab", &mut [&mut t as *mut i32 as *mut c_void]).map(|p| !p.is_null()).unwrap_or(false)
}

fn to_kinds(v: &[(String, u32)]) -> Vec<(Kind, u32)> {
    let mut out: Vec<(Kind, u32)> = Vec::new();
    for (name, n) in v {
        if let Some(k) = kind_of_enemy(name) {
            match out.iter_mut().find(|x| x.0 == k) {
                Some(x) => x.1 += n,
                None => out.push((k, *n)),
            }
        }
    }
    out
}

fn purchases_json(p: &PurchasePlan) -> Json {
    Json::Arr(
        p.purchases
            .iter()
            .map(|pu| {
                let (action, mods, levels) = match &pu.action {
                    Action::FirstContact => ("first_contact", None, None),
                    Action::Convert { .. } => ("convert", None, None),
                    Action::Elite { mods } => ("elite", Some(mods.iter().map(|m| Json::from(format!("{m:?}"))).collect::<Vec<_>>()), None),
                    Action::BossLevels { levels } => ("boss_levels", None, Some(*levels as u32)),
                    Action::Append => ("append", None, None),
                };
                let route = match &pu.action {
                    Action::Append if !pu.kind.is_new() => "A",
                    Action::BossLevels { .. } => "A",
                    _ => "degraded",
                };
                Json::obj().with("kind", kind_name(pu.kind)).with("action", action).with("mods", mods).with("levels", levels).with("credits", fin(pu.credits)).with("route", route).with("overflow", pu.overflow)
            })
            .collect(),
    )
}

/// Everything a plan needs that comes from the game.
struct Inputs {
    m: Measured,
    p_used: Power,
    players: u32,
    rampup: f64,
    live: u32,
    weight_override: Vec<(Kind, f64)>,
    island: i32,
}

unsafe fn inputs(rt: &Runtime, md: i32, vanilla: &[(Kind, u32)], force_power: Option<f64>) -> Inputs {
    let m = measure(rt);
    let mut p_used = m.power;
    if let Some(fp) = force_power {
        p_used = Power { card: fp - m.power.army - m.power.def, ..m.power };
    }
    // Appends only of kinds that spawn here: the always-present trolls and squids, and kinds the
    // vanilla wave itself fields tonight (their prefab is known to work in this biome).
    let mut wo = Vec::new();
    for k in kmp_director::purchase::Kind::APPENDABLE_VANILLA {
        let in_wave = vanilla.iter().any(|v| v.0 == k);
        let ok = (matches!(k, Kind::TrollWeak | Kind::ToughTroll | Kind::Squid) || in_wave) && spawnable(rt, k);
        if !ok {
            wo.push((k, 0.0));
        } else if k == Kind::Lurker {
            wo.push((k, 1.0));
        }
    }
    let island = campaign_obj(rt).and_then(|c| call_i32(rt, c, "get_CurrentLand")).unwrap_or(-1);
    Inputs { p_used, players: crate::players::players().wave_players().max(1) as u32, rampup: rampup(rt, md).unwrap_or(1.0), live: live_count(rt, "Enemy"), weight_override: wo, island, m }
}

/// Plans tonight for the campaign in `st`. `vanilla_side` = the vanilla wave per side (dry runs
/// or, for a late plan, the one build seen).
#[allow(clippy::too_many_arguments)]
fn freeze(st: &mut State, s: &Settings, n: u32, how: &'static str, w: (&str, usize, i32, i32, i32, u32, i32), vanilla_side: Vec<Vec<(String, u32)>>, inp: Inputs, blood: bool) {
    let Some(c) = st.camp.as_mut() else { return };
    let (wname, wptr, td, md, days, sides, wtype) = w;
    // Outcome of last night from the two dawn snapshots, then the stress verdict.
    let mut outcome_line = None;
    if let (Some(before), Some(prev)) = (c.snap.clone(), st.plan.as_ref()) {
        let lost = lost_game();
        let o = outcome(&before, &inp.m.snap, 0);
        let e_n = kmp_director::config::e_n_default(inp.players);
        let cfg = cfg_for(s, c.tier, c.seed);
        let high = o.is_high(&cfg, e_n);
        let surge = matches!(prev.line.str("night_type"), Some("surge"));
        c.rhythm.dawn(&cfg, high, surge);
        outcome_line = Some(
            Json::obj()
                .with("event", "outcome")
                .with("n", prev.n)
                .with("walls_lost", o.wall_segments_lost)
                .with("units_lost", o.units_lost)
                .with("coins_stolen", Json::Null)
                .with("crowns_dropped", o.crowns_dropped)
                .with("buildings_lost", Json::Null)
                .with("stress", fin(o.stress()))
                .with("high_stress", high)
                .with("run_lost", lost)
                .with("appended_spawned", prev.appended_spawned)
                .with("boss_levelled", prev.boss_levelled),
        );
    }
    let cfg = cfg_for(s, c.tier, c.seed);
    let vanilla = {
        let mut all: Vec<(String, u32)> = Vec::new();
        for side in &vanilla_side {
            for (k, v) in side {
                match all.iter_mut().find(|x| x.0 == *k) {
                    Some(x) => x.1 += v,
                    None => all.push((k.clone(), *v)),
                }
            }
        }
        to_kinds(&all)
    };
    let vanilla_bodies: u32 = vanilla.iter().map(|v| v.1).sum();
    let room = cfg.entity_cap.saturating_sub(inp.live + vanilla_bodies);
    let shares = axis_shares(inp.m.archers_pts, inp.m.towers_pts, inp.m.walls_pts, inp.m.power.army - inp.m.archers_pts, inp.p_used.total());
    let x = NightIn { n, players: inp.players, rampup: inp.rampup, power: inp.p_used, card_measured: inp.m.card_measured, blood, vanilla: vanilla.clone(), seen: c.seen.clone(), entity_room: room, shares, weight_override: inp.weight_override.clone() };
    c.pre = Some((c.rhythm.clone(), c.ema));
    let (dawn, purch) = plan_night(&cfg, &mut c.rhythm, &mut c.ema, &x);
    let applied = apply_routes(&purch, |k| route_ok(k, &inp.weight_override));
    let t = kmp_director::config::tier(c.tier);
    let bank_before_leftover = c.rhythm.bank;
    c.rhythm.bank_leftover(&cfg, t, dawn.night.t0, purch.leftover + applied.refund);
    c.last_n = n;
    c.snap = Some(inp.m.snap.clone());
    c.dirty = true;
    // Dawn write as well as with the game's save (sidecar.rs hooks GlobalSaveData.SaveAsync): a
    // fresh rig profile made no game save in 17 in-game days, so the state is also written once
    // per planned night.
    flush_now(c, "dawn");
    let nf = crate::players::players().wave_factors();
    let p_total = inp.p_used.total();
    let line = Json::obj()
        .with("event", "plan")
        .with("how", how)
        .with("run", c.key.clone())
        .with("seed", format!("{:016x}", c.seed))
        .with("tier", c.tier.index())
        .with("tier_name", c.tier.name())
        .with("island", inp.island)
        .with("n", n)
        .with("N", inp.players)
        .with("Nf", Json::obj().with("regular", fin(nf.regular)).with("boss", fin(nf.boss)).with("stealer", fin(nf.stealer)))
        .with("e_N", fin(kmp_director::config::e_n_default(inp.players)))
        .with("measured", power_json(&inp.m.power))
        .with("forced_P", st.force_power.map(fin))
        .with("P_card", fin(inp.p_used.card))
        .with("card_measured", inp.m.card_measured)
        .with("E_ref_curve", ERefCurve::for_card(inp.m.card_measured).as_str())
        .with("P_army", fin(inp.p_used.army))
        .with("P_def", fin(inp.p_used.def))
        .with("P_steed", fin(inp.p_used.steed))
        .with("P", fin(p_total))
        .with("P_lag", c.ema.value.map(fin))
        .with("E", fin(dawn.target.e))
        .with("r", fin(dawn.target.r))
        .with("follow", fin(dawn.target.follow))
        .with("branch", dawn.target.branch.as_str())
        .with("S_tier", fin(dawn.target.s_tier))
        .with("rampup", fin(inp.rampup))
        .with("Rd", fin(kmp_director::threat::rd(&cfg, inp.rampup)))
        .with("m_night", fin(dawn.night.m_night))
        .with("night_type", dawn.night.night.as_str())
        .with("forced_surge", matches!(dawn.night.night, NightType::Surge { forced: true }))
        .with("side", format!("{:?}", dawn.night.side))
        .with("T0", fin(dawn.night.t0))
        .with("T", fin(dawn.night.t))
        .with("T_tonight", fin(dawn.night.t_tonight()))
        .with("W_v", fin(dawn.night.w_v))
        .with("D", fin(dawn.night.d))
        .with("bank_in", fin(dawn.night.bank_in))
        .with("bank_after_night", fin(bank_before_leftover))
        .with("bank_out", fin(c.rhythm.bank))
        .with("purchases", purchases_json(&purch))
        .with("spent", fin(purch.spent))
        .with("leftover", fin(purch.leftover))
        .with("refund_degraded", fin(applied.refund))
        .with("degraded", Json::Arr(applied.degraded.iter().map(|(k, w, cr)| Json::obj().with("kind", kind_name(*k)).with("why", *w).with("refund", fin(*cr))).collect()))
        .with("appends", applied.appends.iter().map(|k| Json::from(kind_name(*k))).collect::<Vec<_>>())
        .with("boss_levels", applied.boss_levels.iter().map(|l| Json::from(*l as u32)).collect::<Vec<_>>())
        .with("added_bodies_planned", purch.added_bodies)
        .with("entity_cap", cfg.entity_cap)
        .with("live_at_plan", inp.live)
        .with("entity_room", room)
        .with("entity_cap_trimmed", purch.entity_cap_hit)
        .with("pips", dawn.pips as u32)
        .with("pressure_T_over_P", if p_total > 0.0 { fin(dawn.night.t / p_total) } else { Json::Null })
        .with("wave", Json::obj().with("name", wname).with("type", wtype).with("td", td).with("md", md).with("island_day", days).with("sides", sides).with("blood", blood))
        .with("vanilla_per_side", Json::Arr(vanilla_side.iter().map(|v| counts_json(v)).collect()))
        .with("vanilla_total", vanilla_bodies)
        .with("army", army_json(&inp.m.army))
        .with("defence", def_json(&inp.m.def))
        .with("probes", inp.m.probes.clone());
    if let Some(o) = outcome_line {
        jsonl(&o);
        info!("director: night {} outcome {}", o.num("n").unwrap_or(0.0), o.dump());
    }
    jsonl(&line);
    info!(
        "director: plan night {n} ({how}) tier {} N {}: P {:.1} (P_lag {:.1}, E {:.1}, r {:.2}, follow {:.2} {}), T {:.1} ({}), W_v {:.1}, D {:.1}, bank {:.1} -> {:.1}; buys {} (appends {:?}, boss levels {:?}, refund {:.1}); wave '{wname}' x{sides} vanilla {vanilla_bodies}",
        c.tier.name(),
        inp.players,
        p_total,
        c.ema.value.unwrap_or(0.0),
        dawn.target.e,
        dawn.target.r,
        dawn.target.follow,
        dawn.target.branch.as_str(),
        dawn.night.t,
        dawn.night.night.as_str(),
        dawn.night.w_v,
        dawn.night.d,
        dawn.night.bank_in,
        c.rhythm.bank,
        purch.purchases.len(),
        applied.appends.iter().map(|k| kind_name(*k)).collect::<Vec<_>>(),
        applied.boss_levels,
        applied.refund
    );
    let boss_levels_left = applied.boss_levels.clone();
    st.plan = Some(Frozen {
        n,
        planned_at_ms: tick_ms(),
        how,
        wave_name: wname.to_string(),
        wave: wptr,
        td,
        md,
        days,
        sides: sides.max(1),
        blood,
        vanilla_side,
        vanilla,
        applied,
        boss_levels_left,
        builds: vec![],
        appended_ptrs: vec![],
        appended_spawned: 0,
        boss_levelled: 0,
        line,
    });
}

unsafe fn lost_game_rt(rt: &Runtime) -> Option<bool> {
    managers_field(rt, "game").and_then(|g| call_bool(rt, g, "get_HasLost"))
}

fn lost_game() -> Option<bool> {
    crate::shared().and_then(|s| unsafe { lost_game_rt(&s.rt) })
}

/// Dawn: plan tonight from the scheduled wave (dry runs per side).
unsafe fn plan_now(rt: &Runtime, n: u32, how: &'static str) -> Result<(), String> {
    let w = tonight_wave(rt)?;
    let mut sides = Vec::new();
    for k in 0..w.sides {
        sides.push(dry_build(rt, &w, k, n)?);
    }
    let fp = with_state(|st| st.force_power);
    let vk = to_kinds(&sides.iter().flatten().cloned().collect::<Vec<_>>());
    let inp = inputs(rt, w.md, &vk, fp);
    let s = settings();
    let blood = w.wtype == 2;
    info!("director: tonight's wave '{}' from {} events (day {}, x{}), td {} md {} island day {}", w.name, w.from, w.today, w.sides, w.td, w.md, w.days);
    TODAY_N.store(n, Ordering::Release);
    with_state(|st| freeze(st, &s, n, how, (&w.name, w.wave as usize, w.td, w.md, w.days, w.sides, w.wtype), sides, inp, blood));
    Ok(())
}

/// A scheduled wave built with no plan for today (dawn missed, e.g. after a day skip): plan from
/// this build as one side.
unsafe fn late_plan(rt: &Runtime, wave: Ptr, name: &str, td: i32, md: i32, days: i32, wtype: i32, vanilla: &[(String, u32)]) -> bool {
    let Some(d) = managers_field(rt, "director") else { return false };
    let n = call_i32(rt, d, "get_TotalDaysInReign").unwrap_or(0).max(1) as u32;
    // Tonight was already planned before a reload (the sidecar's last_n is today): planning it
    // again would advance the rhythm and bank twice. Tonight gets the product only.
    let done = with_state(|st| st.camp.as_ref().map(|c| c.last_n >= n).unwrap_or(true));
    if done {
        info!("director: night {n} was planned before (sidecar last_n); no second plan, product only");
        return false;
    }
    let fp = with_state(|st| st.force_power);
    let inp = inputs(rt, md, &to_kinds(vanilla), fp);
    let s = settings();
    TODAY_N.store(n, Ordering::Release);
    with_state(|st| freeze(st, &s, n, "late", (name, wave as usize, td, md, days, 1, wtype), vec![vanilla.to_vec()], inp, wtype == 2));
    true
}

// ---------------------------------------------------------------- tick

static NEXT_POLL: AtomicU64 = AtomicU64::new(0);
static LAST_WHY: Mutex<String> = Mutex::new(String::new());

fn set_inactive(why: &str) {
    if ACTIVE.swap(false, Ordering::AcqRel) {
        info!("director: inactive ({why})");
    }
    let mut w = lock(&LAST_WHY);
    if *w != why {
        *w = why.to_string();
    }
    with_state(|st| st.why = why.to_string());
}

unsafe fn poll(rt: &Runtime) {
    let now = tick_ms();
    if !LEVELLED_EMPTY() {
        restore_pooled(rt);
    }
    if now < NEXT_POLL.load(Ordering::Acquire) {
        return;
    }
    NEXT_POLL.store(now + 500, Ordering::Release);
    let s = settings();
    if !s.enabled && !crate::coinfall::tied_now() {
        undo_very_hard(Some(rt), "director disabled");
        return set_inactive("[director] enabled = false");
    }
    let in_game = kingdom(rt).is_some() && managers_field(rt, "director").is_some();
    let cs = campaign_obj(rt);
    if !in_game || cs.is_none() {
        undo_very_hard(Some(rt), "no campaign");
        with_state(|st| {
            st.camp = None;
            st.plan = None;
        });
        return set_inactive("not in a campaign");
    }
    if !has_authority(rt) {
        undo_very_hard(Some(rt), "co-op client");
        return set_inactive("co-op client: the host plans");
    }
    let cs = cs.unwrap_or(std::ptr::null_mut());
    // The campaign's own id (core R4b registry, one record per save slot): stable across save,
    // reload and relaunch, new for every campaign the game creates, so switching slots or
    // restarting one in the same launch changes the key.
    let Some(ident) = crate::sidecar::campaign_now(rt, cs) else {
        undo_very_hard(Some(rt), "no campaign identity");
        with_state(|st| {
            st.camp = None;
            st.plan = None;
        });
        return set_inactive("no campaign identity (no loaded save, or a client's dummy save)");
    };
    let key = ident.key;
    let d = managers_field(rt, "director").unwrap_or(std::ptr::null_mut());
    let reign = call_i32(rt, d, "get_TotalDaysInReign").unwrap_or(0).max(0) as u32;
    let land = call_i32(rt, cs, "get_CurrentLand");
    let reign_no = rt.get_field::<i32>(cs, "reign").unwrap_or(0);
    // Campaign change: load its sidecar, or opt a new one in.
    let changed = with_state(|st| st.camp.as_ref().map(|c| c.key != key).unwrap_or(true));
    if changed {
        if let Some(old) = with_state(|st| st.camp.as_ref().map(|c| c.key.clone())) {
            info!("director: campaign switch {old} -> {key} (slot {})", ident.slot);
        }
        undo_very_hard(Some(rt), "campaign changed");
        let loaded = crate::sidecar::load(ID, &key);
        with_state(|st| {
            load_unlocks(st);
            st.plan = None;
            st.camp = match &loaded {
                Ok(Some(j)) if stale_sidecar(j.num("reign").map(|x| x as i32).unwrap_or(0), j.num("last_n").map(|x| x.max(0.0) as u32).unwrap_or(0), reign_no, reign) => {
                    // Counters ahead of the game: the id belongs to an older campaign (one replaced
                    // in its slot while the mod was off, on the same day and biome, or a legacy
                    // `c<day>-b<biome>` file adopted by the wrong campaign; see STALE_SLACK). Keep the old
                    // file as `<key>-prev` (one generation) rather than destroy its tier lock, and
                    // start over here, not opted in unless opt_in_new applies.
                    let opt = s.opt_in_new && reign <= 1;
                    let prev = format!("{key}-prev");
                    let kept = crate::sidecar::save(ID, &prev, j).is_ok();
                    warn!("director: campaign {key}: sidecar is ahead of the game (it: reign {:?} day {:?}; the game: reign {reign_no} day {reign}); kept as {prev} ({kept}); starting over, opted in {opt}", j.num("reign"), j.num("last_n"));
                    let mut c = new_campaign(&key, &s, s.tier);
                    c.opted_in = opt;
                    c.reign = reign_no;
                    flush_now(&mut c, "stale sidecar replaced");
                    Some(c)
                }
                Ok(Some(j)) => {
                    let c = camp_from(j, &key, &s);
                    info!("director: campaign {key}: sidecar loaded (opted in {}, tier {}, n {}, bank {:.2})", c.opted_in, c.tier.name(), c.last_n, c.rhythm.bank);
                    Some(c)
                }
                Ok(None) if s.opt_in_new && reign <= 1 => {
                    let tier = pick_tier(st, &s, s.tier).unwrap_or(TierId::Dusk);
                    let mut c = new_campaign(&key, &s, tier);
                    c.reign = reign_no;
                    info!("director: campaign {key}: new campaign opted in at {} (opt_in_new)", tier.name());
                    flush_now(&mut c, "opt-in");
                    Some(c)
                }
                Ok(None) => {
                    info!("director: campaign {key}: not opted in (no sidecar; reign day {reign})");
                    Some(Campaign { opted_in: false, ..new_campaign(&key, &s, s.tier) })
                }
                Err(e) => {
                    // Coinfall may opt the campaign in again and write a new file: keep what is there.
                    let kept = crate::sidecar::path(ID, &key).ok().and_then(|p| std::fs::copy(&p, p.with_extension("json.bad")).ok()).is_some();
                    error!("director: campaign {key}: sidecar unreadable: {e}; staying off for this campaign unless Coinfall plays in it (a copy kept as .json.bad: {kept})");
                    Some(Campaign { opted_in: false, ..new_campaign(&key, &s, s.tier) })
                }
            };
            if let Some(c) = st.camp.as_mut() {
                c.land = land;
                if c.reign == REIGN_UNKNOWN {
                    c.reign = reign_no;
                }
            }
        });
    }
    // A new reign (the crown was lost and an heir took over): the reign's day count starts again.
    with_state(|st| {
        if let Some(c) = st.camp.as_mut().filter(|c| c.opted_in && reign_no > c.reign) {
            info!("director: new reign {reign_no} (was {}): night counter restarts", c.reign);
            c.reign = reign_no;
            c.last_n = 0;
            c.snap = None;
            // The lagged power measure still holds the lost reign's writs and army: the heir starts
            // with none of them, and must not be billed for them.
            c.ema = Ema::default();
            // A lost crown ends the run (DECISIONS 12-12 item 12, 12-13 item 15): the bank, Surge
            // clock, owed Surges and Toll go with it, as the writs do.
            c.rhythm = Rhythm::new(&cfg_for(&s, c.tier, c.seed), kmp_director::config::tier(c.tier));
            c.dirty = true;
            st.plan = None;
        }
    });
    let tie = crate::coinfall::tie(&key);
    if tie == crate::coinfall::Tie::On {
        with_state(|st| opt_in_with_coinfall(st, &s, reign_no));
    }
    let opted = with_state(|st| st.camp.as_ref().map(|c| c.opted_in).unwrap_or(false));
    if !s.enabled && tie != crate::coinfall::Tie::On {
        undo_very_hard(Some(rt), "director disabled");
        return set_inactive("[director] enabled = false");
    }
    if !opted {
        undo_very_hard(Some(rt), "campaign not opted in");
        return set_inactive("campaign not opted in");
    }
    if !ACTIVE.swap(true, Ordering::AcqRel) {
        info!("director: active for campaign {key}{}", if s.enabled { "" } else { " ([director] enabled = false is not used: Coinfall is on in this campaign)" });
    }
    with_state(|st| st.why.clear());
    if s.very_hard {
        if let Err(e) = apply_very_hard(rt) {
            warn!("director: VeryHard override not applied: {e}");
        }
    }
    // Unlocks: CurrentLand going up means the island before it was cleared on this tier.
    with_state(|st| {
        let Some(c) = st.camp.as_mut() else { return };
        if let (Some(old), Some(new)) = (c.land, land) {
            if new > old {
                let i = c.tier.index();
                if (new as u32) > st.unlock[i] {
                    st.unlock[i] = new as u32;
                    let _ = crate::sidecar::save(ID, PROFILE_KEY, &unlock_json(&st.unlock));
                    info!("director: island {new} cleared on {} (unlock record {:?})", c.tier.name(), st.unlock);
                }
                c.rhythm.land();
                c.dirty = true;
            }
        }
        if land.is_some() {
            c.land = land;
        }
    });
    // Dawn: a new reign day with the clock running.
    let due = with_state(|st| st.camp.as_ref().map(|c| reign > c.last_n && reign >= 1).unwrap_or(false) && st.plan.as_ref().map(|p| p.n != reign).unwrap_or(true));
    if due && tie != crate::coinfall::Tie::Unknown && call_bool(rt, d, "get_playing") == Some(true) {
        match plan_now(rt, reign, "dawn") {
            Ok(()) => {}
            Err(e) => {
                let mut w = lock(&LAST_WHY);
                let msg = format!("dawn plan for night {reign} waits: {e}");
                if *w != msg {
                    info!("director: {msg}");
                    *w = msg;
                }
            }
        }
    }
}

/// Decision 11: the campaign plays Coinfall, so it plays with the director. A campaign the director
/// ran before keeps its tier, rhythm and bank; one it never ran starts at `[director] tier`, or at
/// Dusk if that tier is locked.
fn tied_campaign(c: &Campaign, st: &State, s: &Settings, reign_no: i32) -> Campaign {
    if c.last_n > 0 {
        return Campaign { opted_in: true, ..c.clone() };
    }
    let tier = pick_tier(st, s, s.tier).unwrap_or(TierId::Dusk);
    Campaign { reign: reign_no, land: c.land, ..new_campaign(&c.key, s, tier) }
}

fn opt_in_with_coinfall(st: &mut State, s: &Settings, reign_no: i32) {
    let Some(mut c) = st.camp.as_ref().filter(|c| !c.opted_in).map(|c| tied_campaign(c, st, s, reign_no)) else { return };
    flush_now(&mut c, "opt-in with Coinfall");
    info!("director: campaign {} opted in at {} because it plays Coinfall", c.key, c.tier.name());
    st.camp = Some(c);
}

#[allow(non_snake_case)]
fn LEVELLED_EMPTY() -> bool {
    lock(&LEVELLED).is_empty()
}

/// The tier a campaign may opt in at: refused if not unlocked (unless forced).
fn pick_tier(st: &State, s: &Settings, want: TierId) -> Result<TierId, String> {
    if s.force_tier || kmp_director::config::is_unlocked(want, &st.unlock, s.cfg.unlock_island) {
        Ok(want)
    } else {
        Err(format!("{} is locked: clear island {} on {} first (unlocks {:?})", want.name(), s.cfg.unlock_island, TierId::from_index(want.index().saturating_sub(1)).map(|t| t.name()).unwrap_or("-"), st.unlock))
    }
}

// ---------------------------------------------------------------- install + mod

unsafe fn resolve_types(rt: &Runtime) -> usize {
    let Some(k) = rt.class(ACS, "", "EnemyType") else { return 0 };
    let mut v = Vec::new();
    for n in TYPE_NAMES {
        if let Some(x) = rt.get_static_field::<i32>(k, n) {
            v.push((x, n));
        }
    }
    let c = v.len();
    *lock(&TYPES) = v;
    c
}

unsafe fn install(rt: &Runtime) -> Result<usize, String> {
    if resolve_types(rt) < 12 {
        return Err("EnemyType values not resolved".into());
    }
    let mut n = 0;
    for (cname, m, argc, h, slot) in [
        ("EnemyManager", "AddEnemies", 6, h_add as *const () as usize, &T_ADD),
        ("EnemyManager", "GetEnemies", 5, h_geten as *const () as usize, &T_GETEN),
        ("EnemyBlueprint", "Instantiate", 2, h_inst as *const () as usize, &T_INST),
    ] {
        let p = rt.class(ACS, "", cname).and_then(|k| rt.method(k, m, argc)).and_then(|mi| rt.method_pointer(mi)).filter(|p| rt.in_module(*p)).ok_or(format!("{cname}.{m}/{argc} not found"))?;
        let hk = crate::detour::chain::register(p, crate::detour::chain::Link::wrap(ID, -10, h, slot)).map_err(|e| format!("cannot hook {cname}.{m}: {e}"))?;
        n += 1;
        info!("director: hooked {cname}.{m} at GameAssembly+0x{:X} (stole {})", p - rt.base, hk.stolen);
    }
    crate::sidecar::install(rt);
    crate::sidecar::register_flusher(ID, flush_after_save);
    INSTALLED.store(true, Ordering::Release);
    Ok(n)
}

pub struct DirectorMod;

impl crate::mods::Mod for DirectorMod {
    fn id(&self) -> &'static str {
        ID
    }
    unsafe fn on_load(&self, cx: &crate::mods::LoadCx) -> Result<crate::mods::Loaded, String> {
        use crate::mods::Loaded;
        if !cx.layout_ok {
            return Ok(Loaded::Off("MethodInfo layout check failed".into()));
        }
        *lock(&SETTINGS) = Some(cx.cfg.director.clone());
        install(cx.rt)?;
        info!("director: on (enabled {}, opt_in_new {}, tier {}); acts only in an opted-in campaign", cx.cfg.director.enabled, cx.cfg.director.opt_in_new, cx.cfg.director.tier.name());
        Ok(Loaded::On)
    }
    unsafe fn on_tick(&self, rt: &Runtime) {
        let _ = catch_unwind(AssertUnwindSafe(|| poll(rt)));
    }
    fn register_commands(&self) {
        ctl::register(Command { name: "director", main_thread: true, handler: cmd_director, help: "{set?:{key:value}, dump_plan?, probe?, force_power?, replan?}: threat director state (settings, campaign, tier, unlocks, power now, tonight's plan, counters); set changes the runtime config (opt_in: true opts this campaign in; tier is locked once opted in)" });
    }
}

// ---------------------------------------------------------------- ctl

fn fail(code: &str, e: impl Into<String>) -> Json {
    Json::obj().with("ok", false).with("code", code).with("error", e.into())
}

fn to_value(v: &Json) -> Option<crate::config::Value> {
    use crate::config::Value;
    Some(match v {
        Json::Bool(b) => Value::Bool(*b),
        Json::Num(n) if n.fract() == 0.0 => Value::Int(*n as i64),
        Json::Num(n) => Value::Float(*n),
        _ => return None,
    })
}

fn plan_json(p: &Frozen) -> Json {
    p.line
        .clone()
        .with("planned_ms_ago", tick_ms().saturating_sub(p.planned_at_ms))
        .with("builds", Json::Arr(p.builds.clone()))
        .with("appended_spawned", p.appended_spawned)
        .with("boss_levels_left", p.boss_levels_left.iter().map(|l| Json::from(*l as u32)).collect::<Vec<_>>())
        .with("boss_levelled", p.boss_levelled)
        .with("vanilla_kinds", Json::Obj(p.vanilla.iter().map(|(k, n)| (kind_name(*k), Json::from(*n))).collect()))
        .with("how", p.how)
        .with("md", p.md)
        .with("days", p.days)
        .with("blood", p.blood)
        .with("wave_name", p.wave_name.clone())
}

const TIED: &str = "this campaign plays Coinfall, and the director comes with it: opt out of Coinfall first (coinfall {set:{opt_in:false}})";

fn cmd_director(req: &Json) -> Json {
    let Some(sh) = crate::shared() else { return fail("failed", "runtime not up") };
    let rt = &sh.rt;
    let mut changed = Vec::new();
    if let Some(Json::Obj(kv)) = req.get("set") {
        let mut s = settings();
        for (k, v) in kv {
            match k.as_str() {
                "opt_in" => {
                    let want = matches!(v, Json::Bool(true));
                    if !want && crate::coinfall::tied_now() {
                        return fail("not_supported", TIED);
                    }
                    let r = with_state(|st| -> Result<(), String> {
                        if !unsafe { has_authority(rt) } {
                            return Err("not_host: only the host or a solo game opts a campaign in".into());
                        }
                        load_unlocks(st);
                        let tier = pick_tier(st, &s, s.tier)?;
                        let c = st.camp.as_mut().ok_or("no campaign seen yet (wait a second after the campaign starts)")?;
                        if want && !c.opted_in {
                            let key = c.key.clone();
                            let reign = c.reign;
                            *c = new_campaign(&key, &s, tier);
                            // Keep what the poll already read, so the opt-in write has them.
                            c.reign = reign;
                            flush_now(c, "opt-in (ctl)");
                            info!("director: campaign {key} opted in at {} (ctl)", tier.name());
                        } else if !want && c.opted_in {
                            c.opted_in = false;
                            flush_now(c, "opt-out (ctl)");
                            st.plan = None;
                        }
                        Ok(())
                    });
                    if let Err(e) = r {
                        return fail(if e.starts_with("not_host") { "not_host" } else { "not_supported" }, e);
                    }
                    changed.push("opt_in".to_string());
                }
                "tier" => {
                    let locked = with_state(|st| st.camp.as_ref().map(|c| c.opted_in).unwrap_or(false));
                    let force = req.get("set").and_then(|s| s.bool("force_tier")).unwrap_or(s.force_tier);
                    if locked && !force {
                        return fail("not_supported", "the tier is locked for this campaign (chosen at opt-in, DIFFICULTY §6); it applies to the next campaign only with force_tier");
                    }
                    let Some(val) = to_value(v) else { return fail("bad_args", "tier: a number 0..5") };
                    if !s.apply("tier", &val) {
                        return fail("bad_args", "tier: a number 0..5");
                    }
                    if locked && force {
                        let t = s.tier;
                        with_state(|st| {
                            if let Some(c) = st.camp.as_mut() {
                                c.tier = t;
                                c.dirty = true;
                            }
                        });
                    }
                    changed.push("tier".into());
                }
                key => {
                    if key == "enabled" && matches!(v, Json::Bool(false)) && crate::coinfall::tied_now() {
                        return fail("not_supported", TIED);
                    }
                    let Some(val) = to_value(v) else { return fail("bad_args", format!("bad value for {key}")) };
                    if !s.apply(key, &val) {
                        return fail("bad_args", format!("unknown or bad key {key}"));
                    }
                    changed.push(key.to_string());
                }
            }
        }
        info!("director: runtime config set {changed:?}");
        *lock(&SETTINGS) = Some(s);
    }
    if let Some(v) = req.get("force_power") {
        match v {
            Json::Num(x) if x.is_finite() && *x >= 0.0 => with_state(|st| st.force_power = Some(*x)),
            Json::Null => with_state(|st| st.force_power = None),
            _ => return fail("bad_args", "force_power: a number >= 0, or null to clear"),
        }
        changed.push("force_power".into());
    }
    if req.bool("replan") == Some(true) {
        let r = unsafe {
            let n = with_state(|st| {
                let p = st.plan.take()?;
                let c = st.camp.as_mut()?;
                if let Some((r, e)) = c.pre.take() {
                    c.rhythm = r;
                    c.ema = e;
                }
                c.last_n = p.n.saturating_sub(1);
                Some(p.n)
            });
            match n {
                Some(n) => plan_now(rt, n, "replan"),
                None => Err("no plan to redo".into()),
            }
        };
        if let Err(e) = r {
            return fail("not_supported", e);
        }
        changed.push("replan".into());
    }
    let s = settings();
    let mut j = Json::obj()
        .with("installed", INSTALLED.load(Ordering::Relaxed))
        .with("active", active())
        .with("changed", changed.into_iter().map(Json::from).collect::<Vec<_>>())
        .with("settings", s.json());
    with_state(|st| {
        j.set("why_inactive", if st.why.is_empty() { Json::Null } else { Json::from(st.why.clone()) });
        j.set("unlocks", unlock_json(&st.unlock));
        j.set("force_power", st.force_power.map(fin));
        if let Some(c) = st.camp.as_ref() {
            j.set("campaign", camp_json(c).with("dirty", c.dirty).with("sidecar", crate::sidecar::path(ID, &c.key).map(|p| p.display().to_string()).ok()));
        }
        j.set("identity", crate::sidecar::identity_json());
        if let Some(p) = st.plan.as_ref() {
            if req.bool("dump_plan") == Some(true) {
                j.set("plan", plan_json(p));
            } else {
                j.set(
                    "plan",
                    Json::obj()
                        .with("n", p.n)
                        .with("how", p.how)
                        .with("night_type", p.line.get("night_type").cloned())
                        .with("T", p.line.get("T").cloned())
                        .with("W_v", p.line.get("W_v").cloned())
                        .with("D", p.line.get("D").cloned())
                        .with("appends", p.line.get("appends").cloned())
                        .with("builds", p.builds.len())
                        .with("appended_spawned", p.appended_spawned),
                );
            }
        }
    });
    j.set("override", lock(&OVERRIDE_INFO).clone());
    j.set("sidecar_saves_seen", crate::sidecar::saves_seen());
    j.set("sidecar_last_save_file", crate::sidecar::last_save_file());
    j.set(
        "counters",
        Json::obj()
            .with("add_applied", C_ADD_APPLIED.load(Ordering::Relaxed))
            .with("remainder_rolls", C_REMAINDER_ROLLS.load(Ordering::Relaxed))
            .with("waves", C_WAVES.load(Ordering::Relaxed))
            .with("appended", C_APPENDED.load(Ordering::Relaxed))
            .with("instantiated", C_INST.load(Ordering::Relaxed))
            .with("boss_levels", C_BOSS_LEVELS.load(Ordering::Relaxed))
            .with("boss_restored", C_BOSS_RESTORED.load(Ordering::Relaxed))
            .with("rules_add_scaled", crate::rules::C_ADD_SCALED.load(Ordering::Relaxed)),
    );
    unsafe {
        if kingdom(rt).is_some() {
            let m = measure(rt);
            j.set("power_now", power_json(&m.power).with("army", army_json(&m.army)).with("defence", def_json(&m.def)).with("probes", m.probes));
        }
        if req.bool("probe") == Some(true) {
            let d = managers_field(rt, "director");
            let g = |m: &str| d.and_then(|d| call_i32(rt, d, m));
            j.set(
                "days",
                Json::obj()
                    .with("scheduler", g("get_CurrentSchedulerDay"))
                    .with("island", g("get_CurrentIslandDays"))
                    .with("reign", g("get_TotalDaysInReign"))
                    .with("spawning", g("get_CurrentDayForSpawning"))
                    .with("since_landing", g("get_CurrentDaysSinceFirstLandingThisReign")),
            );
            let evs = director_events(rt);
            j.set(
                "wave_events",
                Json::Arr(
                    evs.iter()
                        .filter(|e| e.0 == EV_SPAWN_WAVE || e.0 == EV_SCHEDULE_WAVE)
                        .take(24)
                        .map(|e| Json::obj().with("type", e.0).with("start_day", e.1).with("side", e.2).with("td", e.3).with("md", e.4).with("days", e.5).with("wave", wave_name(rt, e.6)))
                        .collect(),
                ),
            );
            j.set("events_total", evs.len());
            j.set("tonight", match tonight_wave(rt) {
                Ok(w) => Json::obj().with("wave", w.name).with("from", w.from).with("today", w.today).with("sides", w.sides).with("td", w.td).with("md", w.md).with("days", w.days).with("type", w.wtype),
                Err(e) => Json::from(e),
            });
        }
    }
    j
}

/// `wavecalc {director:{n?, tier?, power?}}` (D8, DIFFICULTY §9.3): prices tonight's scheduled
/// wave with the director's product and prints the plan it would make, without freezing it or
/// touching the campaign's rhythm.
pub fn wavecalc(args: &Json) -> Json {
    let Some(sh) = crate::shared() else { return fail("failed", "runtime not up") };
    let rt = &sh.rt;
    if !INSTALLED.load(Ordering::Acquire) {
        return fail("not_supported", "the director mod is off ([mods] director = true)");
    }
    unsafe {
        let w = match tonight_wave(rt) {
            Ok(w) => w,
            Err(e) => return fail("not_supported", e),
        };
        let n_dry = args.num("n").map(|x| x.max(1.0) as u32).unwrap_or_else(|| with_state(|st| st.plan.as_ref().map(|p| p.n).or(st.camp.as_ref().map(|c| c.last_n)).unwrap_or(1)).max(1));
        let was = ACTIVE.swap(true, Ordering::AcqRel);
        let want_tier = args.num("tier").and_then(|t| TierId::from_index(t as usize));
        DRY_TIER.store(want_tier.map(|t| t.index() as u32).unwrap_or(u32::MAX), Ordering::Release);
        let mut sides = Vec::new();
        for k in 0..w.sides {
            match dry_build(rt, &w, k, n_dry) {
                Ok(v) => sides.push(v),
                Err(e) => {
                    ACTIVE.store(was, Ordering::Release);
                    DRY_TIER.store(u32::MAX, Ordering::Release);
                    return fail("failed", e);
                }
            }
        }
        ACTIVE.store(was, Ordering::Release);
        DRY_TIER.store(u32::MAX, Ordering::Release);
        let s = settings();
        let (mut camp, n_now) = with_state(|st| (st.camp.clone(), st.camp.as_ref().map(|c| c.last_n).unwrap_or(1)));
        let tier = args.num("tier").and_then(|t| TierId::from_index(t as usize)).or(camp.as_ref().map(|c| c.tier)).unwrap_or(s.tier);
        let _ = n_now;
        let n = n_dry;
        let vk = to_kinds(&sides.iter().flatten().cloned().collect::<Vec<_>>());
        let inp = inputs(rt, w.md, &vk, args.num("power"));
        let key = camp.as_ref().map(|c| c.key.clone()).unwrap_or_else(|| "wavecalc".into());
        let mut c = camp.take().unwrap_or_else(|| new_campaign(&key, &s, tier));
        c.tier = tier;
        let cfg = cfg_for(&s, tier, c.seed);
        let mut rhythm = c.rhythm.clone();
        let mut ema = c.ema;
        let vanilla_bodies: u32 = vk.iter().map(|v| v.1).sum();
        let room = cfg.entity_cap.saturating_sub(inp.live + vanilla_bodies);
        let shares = axis_shares(inp.m.archers_pts, inp.m.towers_pts, inp.m.walls_pts, inp.m.power.army - inp.m.archers_pts, inp.p_used.total());
        let x = NightIn { n, players: inp.players, rampup: inp.rampup, power: inp.p_used, card_measured: inp.m.card_measured, blood: w.wtype == 2, vanilla: vk.clone(), seen: c.seen.clone(), entity_room: room, shares, weight_override: inp.weight_override.clone() };
        let (dawn, purch) = plan_night(&cfg, &mut rhythm, &mut ema, &x);
        let applied = apply_routes(&purch, |k| route_ok(k, &inp.weight_override));
        Json::obj()
            .with("wave", w.name)
            .with("sides", w.sides)
            .with("td", w.td)
            .with("md", w.md)
            .with("n", n)
            .with("tier", tier.name())
            .with("N", inp.players)
            .with("vanilla_per_side", Json::Arr(sides.iter().map(|v| counts_json(v)).collect()))
            .with("W_v", fin(dawn.night.w_v))
            .with("P", fin(inp.p_used.total()))
            .with("E", fin(dawn.target.e))
            .with("E_ref_curve", ERefCurve::for_card(inp.m.card_measured).as_str())
            .with("S_tier", fin(dawn.target.s_tier))
            .with("follow", fin(dawn.target.follow))
            .with("T0", fin(dawn.night.t0))
            .with("T", fin(dawn.night.t))
            .with("night_type", dawn.night.night.as_str())
            .with("D", fin(dawn.night.d))
            .with("purchases", purchases_json(&purch))
            .with("appends", applied.appends.iter().map(|k| Json::from(kind_name(*k))).collect::<Vec<_>>())
            .with("refund_degraded", fin(applied.refund))
            .with("note", "dry run: the campaign's plan and rhythm are unchanged")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Value;

    #[test]
    fn settings_keys_ranges_and_defaults() {
        let s = Settings::default();
        assert!(s.enabled && !s.opt_in_new && s.very_hard);
        assert_eq!(s.tier, TierId::Dusk);
        let mut s = Settings::default();
        assert!(s.apply("director.tier", &Value::Int(3)));
        assert_eq!(s.tier, TierId::Blackwater);
        assert!(!s.apply("director.tier", &Value::Int(6)));
        assert!(!s.apply("director.tier", &Value::Int(-1)));
        assert!(s.apply("opt_in_new", &Value::Bool(true)));
        assert!(s.opt_in_new);
        assert!(s.apply("director.cap_total", &Value::Float(2.5)));
        assert_eq!(s.cfg.cap_total, 2.5);
        assert!(!s.apply("director.cap_total", &Value::Float(0.0)));
        assert!(s.apply("director.entity_cap", &Value::Int(80)));
        assert!(!s.apply("director.nope", &Value::Int(1)));
        assert!(!s.apply("director.enabled", &Value::Int(1)), "a mistyped bool is refused");
    }

    #[test]
    fn config_text_turns_the_mod_off_by_default() {
        let c = crate::config::Config::from_text("[mods]\ncoinfall = false\n");
        assert!(!c.mod_enabled(ID), "no [mods] entry and no Coinfall: the director stays off");
        assert!(c.mod_enabled(crate::mods::COUNTER), "other mods stay on by default");
        assert!(crate::config::Config::from_text("").mod_enabled(ID), "Coinfall is on by default and brings the director");
        let c = crate::config::Config::from_text(DEFAULT_TEXT);
        assert!(c.warnings.is_empty(), "{:?}", c.warnings);
        assert!(c.mod_enabled(ID) && c.mod_enabled(crate::coinfall::ID), "the default file: Coinfall on, the director with it");
        assert!(!crate::config::Config::from_text(&DEFAULT_TEXT.replace("coinfall = true", "coinfall = false")).mod_enabled(ID));
        let c = crate::config::Config::from_text("[mods]\ndirector = true\n[director]\nopt_in_new = true\ntier = 2\n");
        assert!(c.mod_enabled(ID));
        assert!(c.director.opt_in_new);
        assert_eq!(c.director.tier, TierId::Gloam);
    }

    #[test]
    fn a_bad_director_value_in_kmp_toml_is_reported() {
        let c = crate::config::Config::from_text("[director]\ntier = 9\nkappa = \"x\"\nnope = 1\n");
        assert_eq!(c.warnings.len(), 3, "{:?}", c.warnings);
        assert!(c.warnings.iter().any(|w| w.contains("director.tier")), "{:?}", c.warnings);
        assert_eq!(c.director, Settings::default(), "bad values leave the defaults");
    }

    /// The dusk plan and `wavecalc {director}` carry out the same purchases.
    #[test]
    fn one_route_rule_for_the_plan_and_wavecalc() {
        let none: [(Kind, f64); 0] = [];
        for k in [Kind::TrollWeak, Kind::ToughTroll, Kind::Squid, Kind::Lurker, Kind::Crusher, Kind::Knight, Kind::Archer] {
            assert!(route_ok(k, &none), "{k:?}");
            assert!(!route_ok(k, &[(k, 0.0)]), "{k:?} zero-weighted tonight");
        }
        for k in [Kind::Boss, Kind::Stealer, Kind::Sapper, Kind::Broodmother] {
            assert!(!route_ok(k, &none), "{k:?} is never a plain append");
        }
    }

    #[test]
    fn the_whole_default_kmp_toml_parses_clean_with_the_director_tied_on() {
        let full = format!("{}{}{}{}", crate::config::DEFAULT_TEXT, crate::rules::DEFAULT_TEXT, crate::counter::DEFAULT_TEXT, DEFAULT_TEXT);
        let c = crate::config::Config::from_text(&full);
        assert!(c.warnings.is_empty(), "{:?}", c.warnings);
        assert!(c.mod_enabled(ID), "on through Coinfall (director = false, coinfall = true)");
        assert_eq!(c.mods.get(ID), Some(&false));
        assert_eq!(c.director, Settings::default());
        for m in [crate::mods::MULTIPLAYER, crate::mods::COOP_RULES, crate::mods::RIDERS, crate::mods::COUNTER] {
            assert!(c.mod_enabled(m), "{m} stays on");
        }
    }

    #[test]
    fn a_coinfall_campaign_opts_the_director_in() {
        let st = State::default();
        let off = Campaign { opted_in: false, land: Some(2), ..new_campaign("kx", &Settings::default(), TierId::Dusk) };
        // Never ran: `[director] tier`, or Dusk while that tier is locked.
        let s = Settings { tier: TierId::Blackwater, ..Settings::default() };
        let c = tied_campaign(&off, &st, &s, 3);
        assert_eq!((c.opted_in, c.tier, c.reign, c.land, c.last_n), (true, TierId::Dusk, 3, Some(2), 0));
        let c = tied_campaign(&off, &st, &Settings { force_tier: true, ..s.clone() }, 3);
        assert_eq!(c.tier, TierId::Blackwater);
        // Ran before and was opted out: it goes on where it stopped, tier included.
        let ran = Campaign { last_n: 12, tier: TierId::Gloam, seed: 77, ..off };
        let c = tied_campaign(&ran, &st, &s, 3);
        assert_eq!((c.opted_in, c.tier, c.last_n, c.seed), (true, TierId::Gloam, 12, 77));
    }

    #[test]
    fn product_recovers_the_dial_caps_and_holds_stealers() {
        // VeryHard regular dial 2.0 at rampup 0.5: the game passes 1.0.
        let m = product_mult(1.0, 0.5, Category::Regular, 1.0, 1.0, 3.0);
        assert!((m - 1.0).abs() < 1e-12, "solo, Nf 1: the vanilla multiplier unchanged ({m})");
        // N=6: Nf 2.0, dial 2.0 -> 4.0 capped at 3.0 (DIFFICULTY §7.2).
        let m = product_mult(2.0, 1.0, Category::Regular, 2.0, 1.0, 3.0);
        assert!((m - 3.0).abs() < 1e-12);
        // N=3 regular 1.25: 2.0 x 1.25 = 2.5 under the cap.
        assert!((product_mult(2.0, 1.0, Category::Regular, 1.25, 1.0, 3.0) - 2.5).abs() < 1e-12);
        // Stealers arrive on the regular dial (2.0) and are held at 1.0 (DECISIONS 16).
        assert!((product_mult(2.0, 1.0, Category::Stealer, 1.0, 1.0, 3.0) - 1.0).abs() < 1e-12);
        assert!((product_mult(1.4, 0.7, Category::Stealer, 1.0, 1.0, 3.0) - 0.7).abs() < 1e-12, "rampup still applies to stealers");
        assert_eq!(product_mult(2.0, 0.0, Category::Regular, 1.0, 1.0, 3.0), 0.0, "zero rampup");
        assert_eq!(product_mult(f64::NAN, 1.0, Category::Regular, 1.0, 1.0, 3.0), 0.0);
    }

    #[test]
    fn categories_follow_decisions_12_and_16() {
        assert_eq!(product_category("Knight"), Category::Boss);
        assert_eq!(product_category("Archer"), Category::Boss);
        assert_eq!(product_category("Crusher"), Category::Boss);
        assert_eq!(product_category("BossWithStealer"), Category::Stealer);
        assert_eq!(product_category("TrollWeak"), Category::Regular);
        assert!(remainder_kind("Boss") && remainder_kind("Crusher") && !remainder_kind("BossWithStealer") && !remainder_kind("Knight"));
        assert!(levelable("GauntletBoss") && !levelable("BossWithStealer") && !levelable("Crusher"));
        for k in ALL_KINDS {
            assert_eq!(kind_from_name(&kind_name(k)), Some(k));
            if let Some(e) = enemy_of_kind(k) {
                assert_eq!(kind_of_enemy(e), Some(k), "{e}");
            }
        }
    }

    /// Banker's rounding of `(k + 0.25)/curve x curve` lands on k; the roll decides the fraction.
    #[test]
    fn remainder_multiplier_rounds_to_the_chosen_count() {
        let bankers = |x: f64| {
            let r = x.round();
            if (x - x.trunc()).abs() == 0.5 && r as i64 % 2 != 0 {
                r - x.signum()
            } else {
                r
            }
        };
        for curve in [1.0, 2.0, 3.0, 5.0] {
            for mult in [0.5, 1.0, 1.1, 1.5, 2.2, 3.0] {
                for roll in [0.0, 0.3, 0.6, 0.99] {
                    let (k, m) = remainder_mult(curve, mult, roll);
                    let x = curve * mult;
                    assert!(k as f64 == x.floor() || k as f64 == x.floor() + 1.0);
                    if k > 0 {
                        assert_eq!(bankers((curve as f32 * m as f32) as f64) as u32, k, "curve {curve} mult {mult}");
                    } else {
                        assert_eq!(m, 0.0);
                    }
                }
            }
        }
        // One boss at 1.5: whole 1, fraction 0.5: roll 0.3 adds one, 0.6 does not.
        assert_eq!(remainder_mult(1.0, 1.5, 0.3).0, 2);
        assert_eq!(remainder_mult(1.0, 1.5, 0.6).0, 1);
        assert_eq!(remainder_mult(1.0, 1.0, 0.0).0, 1, "no fraction, no extra");
        assert_eq!(remainder_mult(0.0, 2.0, 0.0), (0, 0.0));
    }

    #[test]
    fn appends_split_round_robin_over_the_sides() {
        use Kind::*;
        let a = [TrollWeak, TrollWeak, Squid, ToughTroll, TrollWeak];
        assert_eq!(side_share(&a, 0, 2), vec![TrollWeak, Squid, TrollWeak]);
        assert_eq!(side_share(&a, 1, 2), vec![TrollWeak, ToughTroll]);
        assert_eq!(side_share(&a, 0, 1), a.to_vec());
        assert_eq!(side_share(&a, 0, 0), a.to_vec());
    }

    #[test]
    fn degraded_path_refunds_what_cannot_be_built_yet() {
        use kmp_director::purchase::{Modifier, Purchase};
        let p = PurchasePlan {
            purchases: vec![
                Purchase { kind: Kind::Sapper, action: Action::FirstContact, credits: 4.0, overflow: false },
                Purchase { kind: Kind::Broodmother, action: Action::FirstContact, credits: 25.0, overflow: false },
                Purchase { kind: Kind::Splitter, action: Action::Convert { from: Kind::ToughTroll }, credits: 3.0, overflow: false },
                Purchase { kind: Kind::TrollWeak, action: Action::Elite { mods: vec![Modifier::Plated] }, credits: 3.0, overflow: false },
                Purchase { kind: Kind::Boss, action: Action::BossLevels { levels: 2 }, credits: 30.0, overflow: false },
                Purchase { kind: Kind::Squid, action: Action::Append, credits: 10.0, overflow: false },
                Purchase { kind: Kind::Crusher, action: Action::Append, credits: 14.0, overflow: false },
            ],
            spent: 89.0,
            leftover: 0.0,
            added_bodies: 3,
            entity_cap_hit: false,
            first_contacts: vec![Kind::Sapper],
        };
        let a = apply_routes(&p, |k| matches!(k, Kind::TrollWeak | Kind::ToughTroll | Kind::Squid));
        assert_eq!(a.appends, vec![Kind::TrollWeak, Kind::Squid], "Sapper comes as its base TrollWeak; the Crusher does not spawn here");
        assert_eq!(a.boss_levels, vec![2]);
        // Sapper 4-1, Broodmother 25, Splitter 3, elite 3, Crusher 14.
        assert!((a.refund - (3.0 + 25.0 + 3.0 + 3.0 + 14.0)).abs() < 1e-9, "{}", a.refund);
        assert_eq!(a.degraded.len(), 5);
    }

    #[test]
    fn rhythm_round_trips_through_the_sidecar() {
        let cfg = DirectorConfig::default();
        let t = kmp_director::config::tier(TierId::Gloam);
        let mut r = Rhythm::new(&cfg, t);
        r.bank = 12.5;
        r.surge_timer = 3;
        r.quiet_next = true;
        r.high_streak = 1;
        r.last_relief = Some(9);
        r.forced = vec![14, 15];
        r.toll = true;
        let back = rhythm_from(&Json::parse(&rhythm_json(&r).dump()).unwrap(), Rhythm::new(&cfg, t));
        assert_eq!(back, r);
        let s = Settings::default();
        let mut c = new_campaign("c1-b0", &s, TierId::Gloam);
        c.rhythm = r.clone();
        c.ema = Ema { value: Some(41.25) };
        c.last_n = 12;
        c.seen = vec![Kind::Sapper];
        let back = camp_from(&Json::parse(&camp_json(&c).dump()).unwrap(), "c1-b0", &s);
        assert!(back.opted_in);
        assert_eq!((back.tier, back.seed, back.last_n), (TierId::Gloam, c.seed, 12));
        assert_eq!(back.rhythm, r);
        assert_eq!(back.ema.value, Some(41.25));
        assert_eq!(back.seen, vec![Kind::Sapper]);
    }

    #[test]
    fn the_first_reigns_file_keeps_its_number() {
        let s = Settings::default();
        let mut c = new_campaign("k1", &s, TierId::Dusk);
        assert_eq!(c.reign, REIGN_UNKNOWN);
        c.reign = 0;
        c.last_n = 160;
        let back = camp_from(&camp_json(&c), "k1", &s);
        assert_eq!((back.reign, back.last_n), (0, 160), "reign 1 sees that this is an older reign's");
        assert_eq!(camp_from(&Json::obj().with("opted_in", true), "k1", &s).reign, REIGN_UNKNOWN);
    }

    #[test]
    fn a_sidecar_ahead_of_the_game_is_stale() {
        assert!(!stale_sidecar(1, 0, 1, 1), "new campaign file at day 0");
        assert!(!stale_sidecar(1, 12, 1, 12), "same day (reload)");
        assert!(!stale_sidecar(1, 12, 1, 13));
        assert!(!stale_sidecar(1, 12, 1, 9), "a reloaded save up to three nights behind the dawn write");
        assert!(!stale_sidecar(1, 12, 2, 1), "a later reign of this campaign");
        assert!(stale_sidecar(1, 12, 1, 1), "slot restarted: day 1 again");
        assert!(stale_sidecar(3, 2, 1, 5), "older campaign had more reigns");
    }

    #[test]
    fn outcome_counts_lost_units_and_built_walls() {
        let b = Snap { units: vec![("archers", 5), ("knights", 1)], walls_built: 3 };
        let a = Snap { units: vec![("archers", 3), ("knights", 2)], walls_built: 2 };
        let o = outcome(&b, &a, 0);
        assert_eq!((o.units_lost, o.wall_segments_lost), (2, 1));
        assert!((o.stress() - 5.0).abs() < 1e-9);
    }

    /// The plan is a pure function of its inputs: the same inputs give the same plan, rhythm and
    /// purchases (what makes a logged plan line reproducible).
    #[test]
    fn plan_night_is_deterministic_and_tops_up_to_t() {
        let s = Settings::default();
        let cfg = cfg_for(&s, TierId::Dusk, 0x1234);
        let x = NightIn {
            n: 12,
            players: 1,
            rampup: 1.0,
            power: Power { card: 0.0, army: 6.0, def: 4.0, steed: 0.0 },
            card_measured: false,
            blood: false,
            vanilla: vec![(Kind::TrollWeak, 8)],
            seen: vec![],
            entity_room: 150,
            shares: axis_shares(4.0, 0.0, 4.0, 2.0, 10.0),
            weight_override: vec![(Kind::Crusher, 0.0), (Kind::Knight, 0.0), (Kind::Archer, 0.0), (Kind::Lurker, 0.0)],
        };
        let t = kmp_director::config::tier(TierId::Dusk);
        let (mut r1, mut e1) = (Rhythm::new(&cfg, t), Ema::default());
        let (mut r2, mut e2) = (Rhythm::new(&cfg, t), Ema::default());
        let (d1, p1) = plan_night(&cfg, &mut r1, &mut e1, &x);
        let (d2, p2) = plan_night(&cfg, &mut r2, &mut e2, &x);
        assert_eq!(d1, d2);
        assert_eq!(p1, p2);
        assert_eq!(r1, r2);
        assert!(d1.night.t > w_v(&x.vanilla), "night 12 asks for more than 8 greedlings");
        assert!(p1.purchases.iter().any(|p| p.action == Action::Append), "the top-up buys bodies");
        assert!(p1.purchases.iter().all(|p| !matches!(p.kind, Kind::Crusher | Kind::Knight | Kind::Archer | Kind::Lurker) || p.action != Action::Append), "zero-weight kinds are never appended");
    }

    /// Coinfall absent (no measured card power): the live plan reads the no-card `E_ref` curve,
    /// so a late night plans as night 80 did; with measured card power it reads the long table.
    #[test]
    fn plan_night_without_card_power_stays_on_the_flat_curve() {
        let s = Settings::default();
        let cfg = cfg_for(&s, TierId::Dusk, 0x1234);
        let t = kmp_director::config::tier(TierId::Dusk);
        let plan = |n: u32, card_measured: bool| {
            let x = NightIn {
                n,
                players: 1,
                rampup: 1.0,
                power: Power { card: 0.0, army: 6.0, def: 4.0, steed: 0.0 },
                card_measured,
                blood: false,
                vanilla: vec![(Kind::TrollWeak, 8)],
                seen: vec![],
                entity_room: 150,
                shares: axis_shares(4.0, 0.0, 4.0, 2.0, 10.0),
                weight_override: vec![],
            };
            let (mut r, mut e) = (Rhythm::new(&cfg, t), Ema::default());
            plan_night(&cfg, &mut r, &mut e, &x).0
        };
        let at80 = plan(80, false);
        assert_eq!(at80.target.e, kmp_director::config::E_REF_NO_CARD_NIGHTS[80] * kmp_director::config::e_n_default(1));
        for n in [81, 160, 300, 540] {
            assert_eq!(plan(n, false).target.t0, at80.target.t0, "night {n}");
        }
        assert!(plan(540, true).target.t0 > 4.0 * at80.target.t0, "the long table keeps climbing");
    }
}
