//! Coinfall in the game (docs/design/AUGMENTS.md build steps C3-C8, first playable slice, solo).
//!
//! Off by default: `[mods] coinfall = true` loads it, and then it acts only in a campaign that
//! opted in (`[coinfall] opt_in_new = true` opts in new campaigns at their first day, or the ctl
//! command `coinfall {set:{opt_in:true}}`), like the threat director.
//!
//! The rules are the pure `kmp-coinfall` crate: this module feeds it the calendar (AUGMENTS §2.1)
//! and the player's choices, shows its screens and applies what its writs add up to.
//!
//! - **When:** [`poll`] reads the Director's clock four times a second. A dawn is the first
//!   daylight poll of a new reign day, so a loaded save never repeats one. Landing, a blood moon
//!   survived, a fallen portal, the first dawn of winter and five dry dawns each owe a draft; one
//!   opens per dawn, the rest wait, and an unpicked screen stays for the next dawn.
//! - **Screen:** `ui.rs` on the game's own interface canvas, `input.rs` from the monarch's own
//!   keys. It opens in daylight once the monarch is inside the borders and closes at dusk.
//! - **Effects:** `fields.rs` writes the resolver's field plans onto live objects (never into
//!   saved data) and `game.rs` pays event rewards the way the game drops coins.
//! - **Pool:** only writs `kmp_coinfall::effects::playable` can honour here.
//! - **Save:** core sidecar `coinfall/<campaign>.json`, written at once after a choice and with
//!   every game save. A new reign (the crown was lost) starts a new draft; islands do not.
//! - **Threat:** [`card_power`] is `P_card` for the threat director.
//! - **Co-op:** not built (AUGMENTS §5.4). In a session the mod stands down: no drafts, every
//!   field back to the game's value, no card power; the campaign's state is kept for solo play.

mod fields;
mod game;
mod input;
mod save;
mod ui;

use crate::coop::lock;
use crate::ctl::{self, Command};
use crate::debug::push_event;
use crate::il2cpp::{Ptr, Runtime};
use crate::json::Json;
use crate::win::tick_ms;
use kmp_coinfall::card::{CapPer, Card, Currency, Event, FarmTarget, FieldTable, SetKind, Tier};
use kmp_coinfall::effects::{self, At, Now, Reward};
use kmp_coinfall::engine::{ActError, Choice, Cost, Owner, Reign, Screen, ScreenTier};
use kmp_coinfall::rules::{Branch, Rules, Step};
use kmp_coinfall::snapshot::Snapshot;
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

pub const ID: &str = "coinfall";

// ------------------------------------------------------------------ settings

/// `[coinfall]` in kmp.toml.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub enabled: bool,
    /// A new campaign (no sidecar yet, reign day 1) opts in by itself.
    pub opt_in_new: bool,
    /// Draft rules step (0 Dusk .. 5 Last Light) while the threat director does not run the
    /// campaign; when it does, its tier is the step.
    pub step: u8,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { enabled: true, opt_in_new: false, step: 0 }
    }
}

pub const DEFAULT_TEXT: &str = "\n[coinfall]\n\
# Coinfall, the draft-a-writ mode (docs/design/AUGMENTS.md). Loads only with coinfall = true under\n\
# [mods], and then acts only in a campaign that opted in. Solo play for now.\n\
enabled = true\n\
opt_in_new = false\n\
# 0 Dusk .. 5 Last Light: draft prices and odds when the threat director is not running.\n\
step = 0\n";

impl Settings {
    pub fn is_key(k: &str) -> bool {
        k.starts_with("coinfall.")
    }
    /// One `coinfall.key` (or a bare key from ctl); false = unknown key or bad value.
    pub fn apply(&mut self, k: &str, v: &crate::config::Value) -> bool {
        use crate::config::Value;
        match (k.strip_prefix("coinfall.").unwrap_or(k), v) {
            ("enabled", Value::Bool(b)) => self.enabled = *b,
            ("opt_in_new", Value::Bool(b)) => self.opt_in_new = *b,
            ("step", Value::Int(i)) if (0..=5).contains(i) => self.step = *i as u8,
            _ => return false,
        }
        true
    }
    fn json(&self) -> Json {
        Json::obj().with("enabled", self.enabled).with("opt_in_new", self.opt_in_new).with("step", self.step as u32)
    }
}

// ------------------------------------------------------------------ state

/// Dawns without a draft before one is owed anyway.
const DRY_DAWNS: u32 = 5;
const SEASON_AUTUMN: i32 = 2;
const SEASON_WINTER: i32 = 4;

/// One campaign's Coinfall state (all of it goes to the sidecar).
pub struct Camp {
    key: String,
    opted_in: bool,
    reign: Reign,
    reign_no: i32,
    /// Land of the last landing draft.
    land: i32,
    /// Reign day of the last dawn handled.
    last_dawn: u32,
    dry_dawns: u32,
    /// Season at the last dawn.
    season: i32,
    blood_moon: bool,
    portal_fell: bool,
    /// Drafts owed, by reason; one opens per dawn.
    owed: Vec<String>,
    /// Payout caps: key -> (period, paid in it).
    caps: BTreeMap<String, (String, u32)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
enum Mode {
    #[default]
    Choose,
    /// Choosing the card to swap or to banish.
    Reroll,
    Banish,
}

#[derive(Default)]
struct Live {
    camp: Option<Camp>,
    why: String,
    facts: Option<game::Facts>,
    /// The draft is on screen.
    open: bool,
    /// Opened by a test command: shown at any hour, anywhere.
    forced: bool,
    /// Put aside by the player until the monarch leaves and comes back, or the next dawn.
    closed: bool,
    away: bool,
    /// The game is in play and the monarch has the keys.
    playable: bool,
    mode: Mode,
    sel: usize,
    pad: input::Pad,
    screen: u32,
    last_error: Option<String>,
    picks: u32,
}

static LIVE: Mutex<Option<Live>> = Mutex::new(None);
static SETTINGS: Mutex<Option<Settings>> = Mutex::new(None);
static PORTALS: AtomicU32 = AtomicU32::new(0);
static NEXT_POLL: AtomicU64 = AtomicU64::new(0);
static NEXT_SWEEP: AtomicU64 = AtomicU64::new(0);
const POLL_MS: u64 = 250;
const SWEEP_MS: u64 = 2000;
/// `P_card` as f64 bits; `u64::MAX` (a NaN) = not measured.
static POWER: AtomicU64 = AtomicU64::new(u64::MAX);

fn settings() -> Settings {
    lock(&SETTINGS).clone().unwrap_or_default()
}

fn with_live<R>(f: impl FnOnce(&mut Live) -> R) -> R {
    let mut g = lock(&LIVE);
    f(g.get_or_insert_with(Live::default))
}

/// The held writs' power, `P_card` of the threat director's measure (DIFFICULTY §3.4), or None
/// while Coinfall does not act in the campaign being played.
pub fn card_power() -> Option<f64> {
    Some(f64::from_bits(POWER.load(Ordering::Acquire))).filter(|x| x.is_finite())
}

/// The writs drafted in game: the launch set, less what the loader cannot honour yet.
fn pool() -> &'static [Card] {
    static P: OnceLock<Vec<Card>> = OnceLock::new();
    P.get_or_init(|| {
        let pack = kmp_coinfall::pack::builtin(&FieldTable::builtin());
        for e in &pack.errors {
            error!("coinfall: writ {e}");
        }
        pack.cards.into_iter().filter(|c| c.set == SetKind::Launch && effects::playable(c).is_ok()).collect()
    })
}

fn rules() -> Rules {
    Rules { set: Some(SetKind::Launch), ..Rules::default() }
}

fn restore_reign(s: &Snapshot) -> Reign {
    Reign::restore(pool().to_vec(), rules(), s)
}

fn new_camp(key: &str, reign_no: i32) -> Camp {
    // The campaign id is random, so this seed is too; the reign number keeps heirs apart.
    let seed = crate::sidecar::fnv64(&format!("coinfall {key} {reign_no}"));
    Camp {
        key: key.to_string(),
        opted_in: false,
        reign: Reign::new(pool().to_vec(), 1, Step::Dusk, seed, rules()),
        reign_no,
        land: -1,
        last_dawn: 0,
        dry_dawns: 0,
        season: 0,
        blood_moon: false,
        portal_fell: false,
        owed: vec![],
        caps: BTreeMap::new(),
    }
}

/// Writes the campaign's sidecar now.
fn flush(c: &Camp, why: &str) {
    if crate::sidecar::key_deleted(&c.key) {
        return;
    }
    if crate::sidecar::save(ID, &c.key, &save::camp_json(c)).is_ok() {
        info!("coinfall: sidecar {} written ({why}): {} kingdom, {} personal writs, {} screens open", c.key, c.reign.kingdom().len(), c.reign.hand(0).len(), c.reign.screens().len());
    }
}

/// Core flusher, right after a game save: also writes state that only the calendar changed.
fn flush_after_save(why: &str) {
    if card_power().is_some() {
        with_live(|l| {
            if let Some(c) = l.camp.as_ref().filter(|c| c.opted_in) {
                flush(c, why);
            }
        });
    }
}

// ------------------------------------------------------------------ portal hook

static T_CRUMBLE: AtomicUsize = AtomicUsize::new(0);
static T_CRUMBLE_SERPENT: AtomicUsize = AtomicUsize::new(0);
type CrumbleFn = unsafe extern "C-unwind" fn(Ptr, i16, *const c_void);

unsafe extern "C-unwind" fn h_crumble(this: Ptr, next: i16, mi: *const c_void) {
    std::mem::transmute::<usize, CrumbleFn>(T_CRUMBLE.load(Ordering::Acquire))(this, next, mi);
    PORTALS.fetch_add(1, Ordering::AcqRel);
}
/// The serpent's portal overrides `Crumble` without calling the base (AUG-HOOKS §15.1).
unsafe extern "C-unwind" fn h_crumble_serpent(this: Ptr, next: i16, mi: *const c_void) {
    std::mem::transmute::<usize, CrumbleFn>(T_CRUMBLE_SERPENT.load(Ordering::Acquire))(this, next, mi);
    PORTALS.fetch_add(1, Ordering::AcqRel);
}

// ------------------------------------------------------------------ calendar

/// What a dawn owes: the draft reasons of AUGMENTS §2.1, landing first.
fn dawn_reasons(c: &mut Camp, f: &game::Facts) -> Vec<&'static str> {
    let mut v = Vec::new();
    if f.land != c.land {
        c.land = f.land;
        c.reign.start_island();
        v.push("landing");
    }
    if std::mem::take(&mut c.blood_moon) {
        v.push("blood moon survived");
    }
    if std::mem::take(&mut c.portal_fell) {
        v.push("portal destroyed");
    }
    if f.season == SEASON_WINTER && c.season != SEASON_WINTER && c.season != 0 {
        v.push("winter");
    }
    c.season = f.season;
    if v.is_empty() && c.owed.is_empty() && c.reign.screens().is_empty() {
        c.dry_dawns += 1;
        if c.dry_dawns >= DRY_DAWNS {
            v.push("five quiet dawns");
        }
    }
    v
}

/// A new day's first light. Opens at most one draft, and none over screens still unpicked.
fn dawn(c: &mut Camp, f: &game::Facts) -> Option<String> {
    c.last_dawn = f.day;
    c.reign.dawn(true);
    for r in dawn_reasons(c, f) {
        info!("coinfall: day {}: a draft is owed ({r})", f.day);
        c.owed.push(r.to_string());
    }
    if c.owed.is_empty() || !c.reign.screens().is_empty() {
        return None;
    }
    let why = c.owed.remove(0);
    c.dry_dawns = 0;
    c.reign.open_draft();
    Some(why)
}

fn period(per: CapPer, f: &game::Facts) -> String {
    match per {
        CapPer::Day | CapPer::Night => format!("d{}", f.day),
        CapPer::Island => format!("i{}", f.land),
    }
}

/// How much of `want` its cap still allows, and books it.
fn within_cap(caps: &mut BTreeMap<String, (String, u32)>, key: &str, cap: Option<(u32, CapPer)>, f: &game::Facts, want: u32) -> u32 {
    let Some((cap, per)) = cap else { return want };
    let p = period(per, f);
    let e = caps.entry(key.to_string()).or_default();
    if e.0 != p {
        *e = (p, 0);
    }
    let n = want.min(cap.saturating_sub(e.1));
    e.1 += n;
    n
}

/// Pays what `event` is worth to the writs held.
unsafe fn pay(rt: &Runtime, c: &mut Camp, f: &game::Facts, event: Event) {
    static RNG: Mutex<Option<kmp_coinfall::rng::Rng>> = Mutex::new(None);
    let roll = || lock(&RNG).get_or_insert_with(|| kmp_coinfall::rng::Rng::new(tick_ms())).f64();
    for p in effects::payouts(&c.reign, 0, event) {
        if p.chance < 1.0 && roll() >= p.chance {
            continue;
        }
        let mut amount = p.amount;
        if let Some((_, div)) = &p.per {
            amount *= (game::working_farmlands(rt) / div) as f64;
        }
        let n = amount.floor() as u32 + (roll() < amount.fract()) as u32;
        let n = within_cap(&mut c.caps, &p.key, p.cap, f, n);
        if n == 0 {
            continue;
        }
        let done = match p.reward {
            Reward::Currency { currency, at } => match game::spawn(rt, currency == Currency::Gem, n, at == At::Castle) {
                Ok(k) => format!("{k} {}", currency.name()),
                Err(e) => {
                    warn!("coinfall: {} could not pay {n} {}: {e}", p.key, currency.name());
                    continue;
                }
            },
            Reward::Empower(t) => format!("{} fields blessed", game::empower(rt, t == FarmTarget::Nearest)),
        };
        info!("coinfall: {} on {}: {done}", p.key, event.name());
        push_event("coinfall_payout", ID, Json::obj().with("from", p.key).with("event", event.name()).with("paid", done));
    }
}

// ------------------------------------------------------------------ the screen

fn tier_tint(t: ScreenTier) -> ui::Tint {
    match t {
        ScreenTier::Copper => ui::Tint::Copper,
        ScreenTier::Gem => ui::Tint::Gem,
        ScreenTier::Crown => ui::Tint::Gold,
    }
}

fn cost_text(c: Cost) -> String {
    match (c.coins, c.gems) {
        (0, 0) => "free".into(),
        (1, 0) => "1 coin".into(),
        (c, 0) => format!("{c} coins"),
        (_, 1) => "1 gem".into(),
        (_, g) => format!("{g} gems"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Pick {
    Card(usize),
    Reroll,
    Gamble,
    Banish,
    Skip,
    Back,
}

/// The screen's content, and what each choice along the row does. `None` = cannot be taken now.
fn view(r: &Reign, s: &Screen, mode: Mode, purse: (u32, u32), threat: bool) -> (ui::View, Vec<Option<Pick>>) {
    let cards = s
        .offers
        .iter()
        .map(|o| {
            let c = r.card(o.card);
            let seal = r.next_seal(s.owner, o.card);
            let mut foot = Vec::new();
            if threat {
                foot.push(format!("Tithe {}", kmp_coinfall::rules::tithe_pips(c.power_weight, r.step, Branch::Band)));
            }
            match c.seals.max() {
                Some(1) => {}
                Some(n) => foot.push(format!("Seal {seal} of {n}")),
                None => foot.push(format!("Seal {seal}")),
            }
            ui::CardView {
                name: c.name.clone(),
                text: c.text.clone(),
                foot: foot.join("   "),
                tint: match c.tier {
                    Tier::Copper => ui::Tint::Copper,
                    Tier::Gem => ui::Tint::Gem,
                    _ => ui::Tint::Gold,
                },
                banner: c.banners.first().copied(),
            }
        })
        .collect::<Vec<_>>();
    let mut choices: Vec<Option<Pick>> = (0..cards.len())
        .map(|k| match mode {
            // A standing writ cannot be banished.
            Mode::Banish if r.card(s.offers[k].card).seals.is_endless() => None,
            _ => Some(Pick::Card(k)),
        })
        .collect();
    let mut actions = Vec::new();
    let mut add = |text: String, p: Pick, ok: bool| {
        actions.push((text, ok));
        choices.push(ok.then_some(p));
    };
    let mut title = if s.owner == Owner::Crew { "A writ for the realm" } else { "A writ for the crown" };
    match mode {
        Mode::Choose => {
            let re = r.reroll_price(s.owner);
            let gems = |gems| cost_text(Cost { coins: 0, gems });
            add(format!("Reroll ({})", cost_text(re)), Pick::Reroll, purse.0 >= re.coins);
            add(format!("Gamble ({})", gems(r.rules.gamble_gems)), Pick::Gamble, purse.1 >= r.rules.gamble_gems && s.tier != ScreenTier::Crown);
            add(format!("Banish ({})", gems(r.rules.banish_gems)), Pick::Banish, purse.1 >= r.rules.banish_gems);
            let pays = r.step.skip_coins();
            add(if pays > 0 { format!("Skip (+{pays})") } else { "Skip".into() }, Pick::Skip, true);
        }
        Mode::Reroll | Mode::Banish => {
            title = if mode == Mode::Reroll { "Reroll which writ?" } else { "Banish which writ?" };
            add("Back".into(), Pick::Back, true);
        }
    }
    (ui::View { title: title.into(), title_tint: tier_tint(s.tier), cards, actions }, choices)
}

/// Runs a paid engine action, then takes its price; puts the reign back if the purse is short.
unsafe fn paid(rt: &Runtime, r: &mut Reign, act: impl FnOnce(&mut Reign) -> Result<Cost, ActError>) -> Result<Cost, String> {
    let before = r.clone();
    let cost = act(r).map_err(refusal)?;
    if !game::charge(rt, cost.coins, cost.gems) {
        *r = before;
        return Err(format!("the purse does not hold {}", cost_text(cost)));
    }
    Ok(cost)
}

fn refusal(e: ActError) -> String {
    match e {
        ActError::NoScreen => "no screen is open".to_string(),
        ActError::BadIndex => "no such card".into(),
        ActError::NoReplacement => "nothing left to draw for that slot".into(),
        ActError::NotAllowed(w) => w.into(),
    }
}

/// Does one choice on the front screen. Ok = what it did, for the log and the test commands.
unsafe fn choose(rt: &Runtime, l: &mut Live, p: Pick) -> Result<String, String> {
    let c = l.camp.as_mut().ok_or("no campaign")?;
    let s = c.reign.screens().first().cloned().ok_or("no screen is open")?;
    let mode = std::mem::take(&mut l.mode);
    let done = match (p, mode) {
        (Pick::Card(k), Mode::Choose) => {
            let res = c.reign.pick(s.id, Choice::Offer(k)).map_err(refusal)?;
            let card = c.reign.card(res.card);
            l.picks += 1;
            push_event("coinfall_pick", ID, Json::obj().with("writ", card.id.clone()).with("seals", res.seals).with("kingdom", res.to_kingdom));
            format!("took {} (seal {}, {})", card.id, res.seals, if res.to_kingdom { "kingdom" } else { "personal" })
        }
        (Pick::Card(k), Mode::Reroll) => format!("rerolled slot {k} ({})", cost_text(paid(rt, &mut c.reign, |r| r.reroll(s.id, k))?)),
        (Pick::Card(k), Mode::Banish) => format!("banished slot {k} ({})", cost_text(paid(rt, &mut c.reign, |r| r.banish(s.id, k))?)),
        (Pick::Gamble, _) => format!("gambled ({})", cost_text(paid(rt, &mut c.reign, |r| r.gamble(s.id))?)),
        (Pick::Skip, _) => {
            let n = c.reign.skip(s.id).map_err(refusal)?;
            if n > 0 {
                if let Err(e) = game::spawn(rt, false, n, false) {
                    warn!("coinfall: the skip's coins were not paid: {e}");
                }
            }
            format!("skipped (+{n} coins)")
        }
        (Pick::Reroll, _) => {
            l.mode = Mode::Reroll;
            return Ok("choosing the writ to reroll".into());
        }
        (Pick::Banish, _) => {
            l.mode = Mode::Banish;
            return Ok("choosing the writ to banish".into());
        }
        (Pick::Back, _) => return Ok("back".into()),
    };
    info!("coinfall: {} screen {}: {done}", if s.owner == Owner::Crew { "kingdom" } else { "personal" }, s.id);
    flush(c, "choice");
    POWER.store(c.reign.p_card().to_bits(), Ordering::Release);
    NEXT_SWEEP.store(0, Ordering::Release);
    Ok(done)
}

unsafe fn close(rt: &Runtime, l: &mut Live) {
    l.open = false;
    l.mode = Mode::Choose;
    input::take(None);
    ui::hide(rt);
}

/// Every frame while a screen is up: keys to choices, choices to the engine.
unsafe fn screen_tick(rt: &Runtime, l: &mut Live) {
    let now = tick_ms();
    let Some(c) = l.camp.as_ref() else { return close(rt, l) };
    let Some(s) = c.reign.screens().first().cloned() else {
        l.forced = false;
        info!("coinfall: draft done");
        return close(rt, l);
    };
    let (v, choices) = view(&c.reign, &s, l.mode, game::purse(rt), crate::director::active());
    if l.screen != s.id {
        l.screen = s.id;
        l.sel = 0;
        l.pad = input::Pad::default();
    }
    l.sel = l.sel.min(choices.len().saturating_sub(1));
    if !ui::show(rt, &v, l.sel, l.pad.filled(now, ui::HOLD_COINS)) {
        // Nothing on screen: never hold the monarch for it.
        return close(rt, l);
    }
    input::take(crate::debug::local_monarch(rt));
    let Some(k) = input::keys() else { return };
    match l.pad.step(k, now) {
        input::Act::None => {}
        input::Act::Step(d) => l.sel = (l.sel as i32 + d).clamp(0, choices.len() as i32 - 1) as usize,
        input::Act::Close => {
            info!("coinfall: the player put the draft aside");
            l.closed = true;
            l.away = false;
            l.forced = false;
            close(rt, l);
        }
        input::Act::Commit => {
            let Some(p) = choices.get(l.sel).copied().flatten() else { return };
            let mode = l.mode;
            l.last_error = choose(rt, l, p).err();
            if let Some(e) = &l.last_error {
                warn!("coinfall: {p:?} refused: {e}");
            }
            if l.mode != mode {
                l.sel = 0;
            }
        }
    }
}

// ------------------------------------------------------------------ tick

unsafe fn stand_down(rt: &Runtime, l: &mut Live, why: &str) {
    if l.why != why {
        info!("coinfall: standing down ({why})");
        l.why = why.to_string();
    }
    if POWER.swap(u64::MAX, Ordering::AcqRel) != u64::MAX {
        fields::restore_all(rt);
    }
    l.facts = None;
    if l.open {
        close(rt, l);
    }
}

/// Loads or starts the campaign's state when the campaign changed.
fn enter(l: &mut Live, key: &str, f: &game::Facts) {
    let mut c = new_camp(key, f.reign);
    match crate::sidecar::load(ID, key) {
        Ok(Some(j)) => {
            let had = save::camp_from(&j, &mut c);
            info!("coinfall: campaign {key}: sidecar loaded (opted in {}, draft state {had}, {} kingdom and {} personal writs, {} screens open, last dawn {})", c.opted_in, c.reign.kingdom().len(), c.reign.hand(0).len(), c.reign.screens().len(), c.last_dawn);
            if !c.reign.parked().is_empty() {
                warn!("coinfall: held writs not in this build, kept in the sidecar and not applied: {:?}", c.reign.parked().iter().map(|h| h.id.as_str()).collect::<Vec<_>>());
            }
        }
        Ok(None) if settings().opt_in_new && f.day <= 1 => {
            c.opted_in = true;
            info!("coinfall: campaign {key}: new campaign opted in (opt_in_new)");
            flush(&c, "opt-in");
        }
        Ok(None) => info!("coinfall: campaign {key}: not opted in (no sidecar; reign day {})", f.day),
        Err(e) => error!("coinfall: campaign {key}: sidecar unreadable: {e}; staying off for this campaign"),
    }
    l.camp = Some(c);
    l.facts = None;
    l.closed = false;
    l.forced = false;
    l.screen = 0;
}

unsafe fn poll(rt: &Runtime, l: &mut Live) {
    if !settings().enabled {
        return stand_down(rt, l, "[coinfall] enabled = false");
    }
    let Some(cs) = crate::debug::campaign(rt).filter(|_| crate::coop::kingdom(rt).is_some()) else {
        l.camp = None;
        return stand_down(rt, l, "not in a campaign");
    };
    if game::in_session(rt) {
        return stand_down(rt, l, "co-op session: Coinfall is solo only for now");
    }
    let Some(ident) = crate::sidecar::campaign_now(rt, cs) else {
        l.camp = None;
        return stand_down(rt, l, "no campaign identity");
    };
    let Some(f) = game::facts(rt, cs) else { return };
    if l.camp.as_ref().is_none_or(|c| c.key != ident.key) {
        stand_down(rt, l, "campaign changed");
        enter(l, &ident.key, &f);
    }
    let Some(c) = l.camp.as_mut() else { return };
    if !c.opted_in {
        return stand_down(rt, l, "campaign not opted in");
    }
    if f.reign > c.reign_no {
        info!("coinfall: reign {} (was {}): the crown passed on, the writs went with the old monarch", f.reign, c.reign_no);
        // Not flushed here: the game saves the new reign only after its game-over screen. Quitting
        // there brings the old reign back, and its hand must still be in the sidecar then. The
        // game's next save writes both.
        *c = Camp { opted_in: true, ..new_camp(&ident.key, f.reign) };
        l.screen = 0;
    }
    if card_power().is_none() {
        info!("coinfall: active for campaign {} (day {}, land {}, {} writs in the pool)", c.key, f.day, f.land, pool().len());
    }
    l.why.clear();
    c.reign.step = crate::director::active_tier().or(Some(settings().step)).and_then(Step::from_index).unwrap_or(Step::Dusk);
    let was = l.facts.replace(f);
    if was.is_none() {
        // Gates read the statues, and a restored screen can redraw before the next dawn looks.
        c.reign.world.statues = game::statues(rt);
    }

    // Edges. Nothing is raised by the first look at a campaign: a loaded save repeats no event.
    for _ in 0..PORTALS.swap(0, Ordering::AcqRel) {
        if was.is_some() {
            info!("coinfall: a portal fell");
            c.portal_fell = true;
            c.reign.world.portal_destroyed = true;
            pay(rt, c, &f, Event::PortalCrumble);
        }
    }
    if let Some(w) = was.filter(|w| w.land == f.land) {
        if f.night && !w.night {
            pay(rt, c, &f, Event::Dusk);
        }
        if f.red_moon && !w.red_moon {
            c.blood_moon = true;
            pay(rt, c, &f, Event::RedMoonStart);
        }
        if f.season != w.season {
            match f.season {
                SEASON_AUTUMN => pay(rt, c, &f, Event::SeasonAutumn),
                SEASON_WINTER => pay(rt, c, &f, Event::SeasonWinter),
                _ => {}
            }
        }
    }
    if !f.night && f.playing && f.day > c.last_dawn {
        c.reign.world.statues = game::statues(rt);
        if let Some(why) = dawn(c, &f) {
            info!("coinfall: day {} on land {} (island {}): draft opened ({why}): {}", f.day, f.land, c.reign.island(), screens_text(&c.reign));
        }
        pay(rt, c, &f, Event::DayStart);
        l.closed = false;
        flush(c, "dawn");
    }
    POWER.store(c.reign.p_card().to_bits(), Ordering::Release);
    if effects::tireless_at_home(&c.reign, 0) && game::at_home(rt) {
        game::rest_steed(rt);
    }

    // Show or put away the draft.
    let waiting = !c.reign.screens().is_empty();
    let playable = crate::overlay::not_playable_reason(rt).is_none() && input::fed(crate::debug::local_monarch(rt));
    l.playable = playable;
    if l.closed {
        let home = game::at_home(rt);
        l.away |= !home;
        l.closed = !(l.away && home);
    }
    let right_time = l.forced || (!f.night && !f.red_moon && f.playing);
    if l.open && !(waiting && playable && right_time) {
        info!("coinfall: draft put away ({})", if !waiting { "done" } else if !playable { "the monarch does not have the keys" } else { "dusk: it waits for the next dawn" });
        close(rt, l);
    } else if !l.open && waiting && playable && right_time && !l.closed && (l.forced || (game::at_home(rt) && !ui::day_banner_up(rt))) {
        l.open = true;
        l.mode = Mode::Choose;
        l.sel = 0;
        l.pad = input::Pad::default();
        info!("coinfall: draft shown");
    }
}

fn screens_text(r: &Reign) -> String {
    r.screens()
        .iter()
        .map(|s| format!("{} {:?}: {}", if s.owner == Owner::Crew { "kingdom" } else { "personal" }, s.tier, s.offers.iter().map(|o| r.card(o.card).id.as_str()).collect::<Vec<_>>().join(", ")))
        .collect::<Vec<_>>()
        .join(" | ")
}

unsafe fn tick(rt: &Runtime) {
    let now = tick_ms();
    let mut g = lock(&LIVE);
    let l = g.get_or_insert_with(Live::default);
    if now >= NEXT_POLL.load(Ordering::Acquire) {
        NEXT_POLL.store(now + POLL_MS, Ordering::Release);
        poll(rt, l);
    }
    if l.open {
        screen_tick(rt, l);
    }
    if card_power().is_some() && !fields::step(rt) && now >= NEXT_SWEEP.load(Ordering::Acquire) {
        NEXT_SWEEP.store(now + SWEEP_MS, Ordering::Release);
        if let (Some(c), Some(f)) = (&l.camp, l.facts) {
            fields::begin(effects::field_plans(&c.reign, 0, Now { red_moon: f.red_moon, night: f.night }));
        }
    }
}

// ------------------------------------------------------------------ mod

pub struct CoinfallMod;

impl crate::mods::Mod for CoinfallMod {
    fn id(&self) -> &'static str {
        ID
    }
    /// Reads the director's tier and feeds its power measure, so it loads after it.
    fn deps(&self) -> &'static [crate::mods::Dep] {
        const D: &[crate::mods::Dep] = &[crate::mods::Dep::optional(crate::mods::DIRECTOR)];
        D
    }
    unsafe fn on_load(&self, cx: &crate::mods::LoadCx) -> Result<crate::mods::Loaded, String> {
        use crate::mods::Loaded;
        if !cx.layout_ok {
            return Ok(Loaded::Off("MethodInfo layout check failed".into()));
        }
        *lock(&SETTINGS) = Some(cx.cfg.coinfall.clone());
        let rt = cx.rt;
        input::install(rt)?;
        fields::install(rt)?;
        game::hook(rt, "Portal", "Crumble", 1, h_crumble as *const () as usize, &T_CRUMBLE)?;
        game::hook(rt, "WorldEatingSerpentPortal", "Crumble", 1, h_crumble_serpent as *const () as usize, &T_CRUMBLE_SERPENT)?;
        crate::sidecar::register_flusher(ID, flush_after_save);
        info!("coinfall: on ({} writs in the pool, opt_in_new {}); acts only in an opted-in campaign", pool().len(), cx.cfg.coinfall.opt_in_new);
        Ok(Loaded::On)
    }
    unsafe fn on_tick(&self, rt: &Runtime) {
        if catch_unwind(AssertUnwindSafe(|| tick(rt))).is_err() {
            // Never leave the monarch held by a screen nobody drives.
            input::take(None);
            error!("coinfall: tick panicked");
        }
    }
    fn register_commands(&self) {
        for c in [
            Command { name: "coinfall", main_thread: true, handler: cmd_state, help: "{set?:{opt_in?, enabled?, opt_in_new?, step?}, fields?}: Coinfall state: campaign, hand with seals, Banner counts, card power, open screens and what is shown, drafts owed, input, payouts; fields: true adds every game field changed (vanilla and set values)" },
            Command { name: "draft", main_thread: true, handler: cmd_draft, help: "{writs?: [ids]}: opens a draft now and shows it at any hour; writs = put these on the front screen instead of the drawn ones" },
            Command { name: "act", main_thread: true, handler: cmd_act, help: "{do: pick|reroll|banish|gamble|skip, k?}: a choice on the front screen without the keys (costs are charged)" },
            Command { name: "grant", main_thread: true, handler: cmd_grant, help: "{writ, seals?}: adds seals of a writ to the local monarch or the kingdom" },
            Command { name: "press", main_thread: false, handler: cmd_press, help: "{dir?: -1|0|1, pay?, sprint?, ms?}: test only: keys held where Player.Update hands the monarch its input, while a draft is open" },
        ] {
            ctl::register(c);
        }
    }
}

// ------------------------------------------------------------------ commands

fn fail(code: &str, e: impl Into<String>) -> Json {
    Json::obj().with("ok", false).with("code", code).with("error", e.into())
}

fn screen_json(r: &Reign, s: &Screen) -> Json {
    Json::obj()
        .with("id", s.id)
        .with("for", if s.owner == Owner::Crew { "kingdom" } else { "personal" })
        .with("tier", kmp_coinfall::snapshot::tier_name(s.tier))
        .with("offers", s.offers.iter().map(|o| Json::obj().with("writ", r.card(o.card).id.clone()).with("seal", r.next_seal(s.owner, o.card))).collect::<Vec<_>>())
}

fn set_settings(kv: &[(String, Json)]) -> Result<(), Json> {
    use crate::config::Value;
    let mut s = settings();
    for (k, v) in kv {
        if k == "opt_in" {
            let Json::Bool(want) = v else { return Err(fail("bad_args", "opt_in: true or false")) };
            with_live(|l| {
                let c = l.camp.as_mut().ok_or("no campaign seen yet (solo only; wait a second after the campaign starts)")?;
                if c.opted_in != *want {
                    c.opted_in = *want;
                    flush(c, if *want { "opt-in (ctl)" } else { "opt-out (ctl)" });
                }
                Ok::<(), &str>(())
            })
            .map_err(|e| fail("not_in_game", e))?;
            continue;
        }
        let v = match v {
            Json::Bool(b) => Value::Bool(*b),
            Json::Num(n) if n.fract() == 0.0 => Value::Int(*n as i64),
            _ => return Err(fail("bad_args", format!("bad value for {k}"))),
        };
        if !s.apply(k, &v) {
            return Err(fail("bad_args", format!("unknown or bad key {k}")));
        }
    }
    *lock(&SETTINGS) = Some(s);
    NEXT_POLL.store(0, Ordering::Release);
    Ok(())
}

fn cmd_state(req: &Json) -> Json {
    let Some(sh) = crate::shared() else { return fail("failed", "runtime not up") };
    if let Some(Json::Obj(kv)) = req.get("set") {
        if let Err(e) = set_settings(kv) {
            return e;
        }
    }
    let mut j = Json::obj().with("active", card_power().is_some()).with("card_power", card_power()).with("settings", settings().json()).with("pool", pool().len());
    with_live(|l| {
        j.set("why_inactive", Some(l.why.clone()).filter(|w| !w.is_empty()));
        if let Some(c) = &l.camp {
            let r = &c.reign;
            let hold = |o: Owner, v: &[usize]| Json::Obj(v.iter().map(|x| (r.card(*x).id.clone(), Json::from(r.seals(o, *x)))).collect());
            let mut b = Json::obj();
            for x in kmp_coinfall::card::Banner::ALL {
                b.set(x.name(), Json::obj().with("writs", r.player_count(0, *x)).with("ranks", effects::ranks(r, 0, *x)));
            }
            j.set(
                "campaign",
                Json::obj()
                    .with("key", c.key.clone())
                    .with("opted_in", c.opted_in)
                    .with("reign", c.reign_no)
                    .with("land", c.land)
                    .with("island", r.island())
                    .with("last_dawn", c.last_dawn)
                    .with("dry_dawns", c.dry_dawns)
                    .with("owed", c.owed.iter().map(|s| Json::from(s.as_str())).collect::<Vec<_>>())
                    .with("step", r.step.name())
                    .with("sidecar", crate::sidecar::path(ID, &c.key).map(|p| p.display().to_string()).ok()),
            );
            j.set("personal", hold(Owner::Player(0), r.hand(0)));
            j.set("kingdom", hold(Owner::Crew, r.kingdom()));
            j.set("parked", r.parked().iter().map(|h| Json::from(h.id.as_str())).collect::<Vec<_>>());
            j.set("banners", b);
            j.set("edge_ranks", effects::edge_ranks(r, 0));
            j.set("screens", r.screens().iter().map(|s| screen_json(r, s)).collect::<Vec<_>>());
        }
        j.set("not_playable", unsafe { crate::overlay::not_playable_reason(&sh.rt) });
        j.set("draft", ui::state_json().with("open", l.open).with("put_aside", l.closed).with("playable", l.playable).with("mode", format!("{:?}", l.mode)).with("sel", l.sel).with("picks", l.picks).with("last_error", l.last_error.clone()));
    });
    j.set("input", input::json());
    j.set("paid", Json::obj().with("coins", game::C_COINS.load(Ordering::Relaxed)).with("gems", game::C_GEMS.load(Ordering::Relaxed)));
    if req.bool("fields") == Some(true) {
        j.set("fields", fields::json(&sh.rt));
    }
    j
}

/// Runs `f` on the live state of an opted-in solo campaign.
fn on_active(f: impl FnOnce(&Runtime, &mut Live) -> Result<Json, String>) -> Json {
    let Some(sh) = crate::shared() else { return fail("failed", "runtime not up") };
    if card_power().is_none() {
        return fail("not_supported", with_live(|l| format!("Coinfall is not active: {}", l.why)));
    }
    match with_live(|l| f(&sh.rt, l)) {
        Ok(j) => j,
        Err(e) => fail("not_supported", e),
    }
}

fn cmd_draft(req: &Json) -> Json {
    let want: Vec<String> = match req.get("writs") {
        Some(Json::Arr(a)) => a.iter().filter_map(|x| if let Json::Str(s) = x { Some(s.clone()) } else { None }).collect(),
        _ => vec![],
    };
    on_active(|_, l| {
        let c = l.camp.as_mut().ok_or("no campaign")?;
        if c.reign.island() == 0 {
            return Err("no island yet: the first dawn opens it".into());
        }
        if c.reign.screens().is_empty() {
            c.reign.open_draft();
        }
        if !want.is_empty() {
            if let Some(w) = want.iter().find(|w| c.reign.index_of(w).is_none()) {
                return Err(format!("{w} is not in the pool here"));
            }
            let mut s = c.reign.snapshot();
            s.screens[0].offers = want.into_iter().map(|w| (w, kmp_coinfall::engine::SlotKind::Pulled)).collect();
            let world = c.reign.world.clone();
            c.reign = restore_reign(&s);
            c.reign.world = world;
        }
        l.forced = true;
        l.closed = false;
        NEXT_POLL.store(0, Ordering::Release);
        Ok(Json::obj().with("screens", c.reign.screens().iter().map(|s| screen_json(&c.reign, s)).collect::<Vec<_>>()))
    })
}

fn cmd_act(req: &Json) -> Json {
    let k = req.num("k").unwrap_or(0.0).max(0.0) as usize;
    let (p, mode) = match req.str("do") {
        Some("pick") => (Pick::Card(k), Mode::Choose),
        Some("reroll") => (Pick::Card(k), Mode::Reroll),
        Some("banish") => (Pick::Card(k), Mode::Banish),
        Some("gamble") => (Pick::Gamble, Mode::Choose),
        Some("skip") => (Pick::Skip, Mode::Choose),
        _ => return fail("bad_args", "do: pick | reroll | banish | gamble | skip"),
    };
    on_active(|rt, l| {
        l.mode = mode;
        unsafe { choose(rt, l, p) }.map(|d| Json::obj().with("done", d))
    })
}

fn cmd_grant(req: &Json) -> Json {
    let Some(id) = req.str("writ").map(|s| s.to_string()) else { return fail("bad_args", "need writ (its id)") };
    let n = req.num("seals").unwrap_or(1.0).clamp(1.0, 1000.0) as u32;
    on_active(|_, l| {
        let c = l.camp.as_mut().ok_or("no campaign")?;
        let ix = c.reign.index_of(&id).ok_or(format!("{id} is not in the pool here"))?;
        let mut have = None;
        for _ in 0..n {
            match c.reign.grant(Owner::Player(0), ix) {
                Some(x) => have = Some(x),
                None => break,
            }
        }
        let (o, s) = have.ok_or(format!("{id} already has its last seal"))?;
        flush(c, "grant");
        NEXT_SWEEP.store(0, Ordering::Release);
        Ok(Json::obj().with("holder", kmp_coinfall::snapshot::owner_name(o)).with("seals", s))
    })
}

fn cmd_press(req: &Json) -> Json {
    let d = req.num("dir").unwrap_or(0.0);
    let dir = if d > 0.0 { 1 } else if d < 0.0 { -1 } else { 0 };
    let ms = req.num("ms").unwrap_or(120.0).clamp(1.0, 10_000.0) as u64;
    input::press(input::Keys { dir, pay: req.bool("pay").unwrap_or(false), sprint: req.bool("sprint").unwrap_or(false) }, ms);
    Json::obj().with("ms", ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(day: u32) -> game::Facts {
        game::Facts { day, night: false, playing: true, season: 1, red_moon: false, land: 0, reign: 1 }
    }
    fn skip_all(c: &mut Camp) {
        while let Some(s) = c.reign.screens().first().map(|s| s.id) {
            c.reign.skip(s).unwrap();
        }
    }

    #[test]
    fn the_calendar_owes_drafts() {
        let mut c = new_camp("k1", 1);
        assert_eq!(dawn(&mut c, &facts(1)).as_deref(), Some("landing"));
        assert_eq!(c.reign.screens().len(), 2, "solo: a personal and a kingdom screen");
        assert!(c.reign.screens().iter().all(|s| s.opening));
        // Unpicked screens stay and nothing opens over them.
        c.blood_moon = true;
        assert_eq!(dawn(&mut c, &facts(2)), None);
        assert_eq!(c.owed, vec!["blood moon survived"]);
        skip_all(&mut c);
        assert_eq!(dawn(&mut c, &facts(3)).as_deref(), Some("blood moon survived"));
        skip_all(&mut c);
        // Two triggers in one night: one draft now, the other next dawn.
        (c.blood_moon, c.portal_fell) = (true, true);
        assert!(dawn(&mut c, &facts(4)).is_some());
        skip_all(&mut c);
        assert_eq!(dawn(&mut c, &facts(5)).as_deref(), Some("portal destroyed"));
        skip_all(&mut c);
        // Drought: the fifth quiet dawn drafts.
        for d in 6..10 {
            assert_eq!(dawn(&mut c, &facts(d)), None);
        }
        assert_eq!(dawn(&mut c, &facts(10)).as_deref(), Some("five quiet dawns"));
        skip_all(&mut c);
        // Winter, once; then a new land.
        let w = |d| game::Facts { season: SEASON_WINTER, ..facts(d) };
        assert_eq!(dawn(&mut c, &w(11)).as_deref(), Some("winter"));
        skip_all(&mut c);
        assert_eq!(dawn(&mut c, &w(12)), None);
        assert_eq!(dawn(&mut c, &game::Facts { land: 1, ..facts(13) }).as_deref(), Some("landing"));
        assert_eq!(c.reign.island(), 2);
    }

    #[test]
    fn payout_caps_reset_with_their_period() {
        let mut caps = BTreeMap::new();
        let f = facts(3);
        let day = Some((2, CapPer::Day));
        assert_eq!(within_cap(&mut caps, "a", day, &f, 5), 2);
        assert_eq!(within_cap(&mut caps, "a", day, &f, 1), 0);
        assert_eq!(within_cap(&mut caps, "a", day, &facts(4), 1), 1);
        let isle = Some((3, CapPer::Island));
        assert_eq!(within_cap(&mut caps, "b", isle, &f, 2), 2);
        assert_eq!(within_cap(&mut caps, "b", isle, &facts(9), 2), 1);
        assert_eq!(within_cap(&mut caps, "b", isle, &game::Facts { land: 2, ..f }, 2), 2);
        assert_eq!(within_cap(&mut caps, "c", None, &f, 7), 7);
    }

    /// The sidecar brings back the same campaign: hand, open screens, RNG, calendar and caps.
    #[test]
    fn sidecar_roundtrip() {
        let mut c = new_camp("kabc", 2);
        c.opted_in = true;
        dawn(&mut c, &facts(1));
        let s = c.reign.screens()[0].id;
        c.reign.pick(s, Choice::Offer(0)).unwrap();
        c.portal_fell = true;
        c.owed.push("winter".into());
        c.caps.insert("dawn_alms#0".into(), ("d1".into(), 1));
        let text = save::camp_json(&c).dump();
        let mut d = new_camp("kabc", 1);
        assert!(save::camp_from(&Json::parse(&text).unwrap(), &mut d));
        assert_eq!(save::camp_json(&d).dump(), text);
        assert_eq!(d.reign.snapshot(), c.reign.snapshot());
        assert_eq!((d.opted_in, d.reign_no, d.last_dawn, d.portal_fell), (true, 2, 1, true));
        // A file without draft state leaves the fresh campaign alone.
        assert!(!save::camp_from(&Json::parse("{\"opted_in\":true}").unwrap(), &mut new_camp("k", 1)));
    }

    #[test]
    fn the_row_offers_what_the_purse_can_pay() {
        let mut c = new_camp("kview", 1);
        dawn(&mut c, &facts(1));
        let s = c.reign.screens()[0].clone();
        let (v, ch) = view(&c.reign, &s, Mode::Choose, (0, 0), false);
        assert_eq!(v.cards.len(), 3);
        assert_eq!(&ch[..4], &[Some(Pick::Card(0)), Some(Pick::Card(1)), Some(Pick::Card(2)), Some(Pick::Reroll)]);
        assert_eq!(&ch[4..], &[None, None, Some(Pick::Skip)], "no gem: no gamble, no banish");
        assert!(v.cards.iter().all(|c| !c.foot.contains("Tithe")), "no tithe without the director");
        c.reign.reroll(s.id, 0).unwrap();
        let s = c.reign.screens()[0].clone();
        let (v, ch) = view(&c.reign, &s, Mode::Choose, (1, 1), true);
        assert_eq!(v.actions[0], ("Reroll (2 coins)".to_string(), false));
        assert_eq!(cost_text(Cost { coins: 1, gems: 0 }), "1 coin");
        assert_eq!(ch[4], Some(Pick::Gamble));
        assert!(v.cards.iter().all(|c| c.foot.contains("Tithe")));
        let (v, ch) = view(&c.reign, &s, Mode::Reroll, (9, 9), true);
        assert_eq!((v.actions.len(), ch.last().copied().flatten()), (1, Some(Pick::Back)));
    }

    #[test]
    fn config_keys() {
        use crate::config::Value;
        let mut s = Settings::default();
        assert!(s.apply("coinfall.opt_in_new", &Value::Bool(true)) && s.apply("step", &Value::Int(3)));
        assert_eq!((s.opt_in_new, s.step), (true, 3));
        assert!(!s.apply("step", &Value::Int(6)) && !s.apply("coinfall.nope", &Value::Bool(true)));
        let (map, errs) = crate::config::parse(DEFAULT_TEXT);
        assert!(errs.is_empty());
        for (k, v) in &map {
            assert!(Settings::is_key(k) && s.apply(k, v), "{k}");
        }
        assert_eq!(s, Settings::default());
    }

    /// Every field a writ in the pool or a Banner bonus can change is in the runtime contract.
    #[test]
    fn changed_fields_are_in_the_contract() {
        let lines: Vec<Vec<&str>> = include_str!("../../data/contract.txt").lines().map(|l| l.split_whitespace().collect()).collect();
        let known = |c: &str, f: &str| lines.iter().any(|w| w.len() == 6 && w[0] == "field" && w[4] == c && w[5] == f);
        let mut r = new_camp("kall", 1).reign;
        for i in 0..r.cards().len() {
            r.grant(Owner::Player(0), i);
        }
        for now in [Now { red_moon: true, night: true }, Now::default()] {
            let plans = effects::field_plans(&r, 0, now);
            assert!(plans.len() > 40);
            for p in plans {
                assert!(known(&p.class, &p.field), "{}.{}", p.class, p.field);
            }
        }
    }

    #[test]
    fn card_power_is_absent_until_active() {
        assert_eq!(card_power(), None);
    }
}
