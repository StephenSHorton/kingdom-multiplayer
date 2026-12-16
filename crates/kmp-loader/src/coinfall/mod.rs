//! Coinfall in the game (docs/design/AUGMENTS.md build steps C3-C9).
//!
//! On by default (Stephen, 2026-12-13; `[mods] coinfall = false` or the mod manager turns it off),
//! and it acts only in a campaign that opted in (`[coinfall] opt_in_new`, true by default, opts in
//! new campaigns at their first day; campaigns that already exist stay as they are; or the ctl
//! command `coinfall {set:{opt_in:true}}`). It brings the threat director with it, in the same
//! campaigns ([`tie`]); the director's tier is the draft rules' step.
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
//! - **Co-op** (`net.rs`, AUGMENTS §5.4): the host runs the one engine for every player. A seat
//!   in the reign is the session's slot; a player who leaves takes their hand off the table onto
//!   the host's bench, by name, and gets it back when they return ([`Camp::sync_seats`]). Each
//!   client draws its own screens from the host's OFFER with the same code as solo, pays from its
//!   own purse and sends an ACT; the host does it or refuses it, and a refusal pays back. The host
//!   applies the realm's fields, every game the fields of its own monarch. Kingdom screens go to
//!   the crew's vote (kmp-coinfall `vote`). A client never rolls, never writes a sidecar and never
//!   touches its own campaign's state.
//! - In the game's own Steam co-op (no kmp session) the mod stands down.

mod crew;
mod economy;
mod fields;
mod fishing;
mod game;
mod gold;
mod input;
mod net;
mod ragged;
mod reopen;
mod save;
mod stash;
pub(crate) mod ui;
mod vagrants;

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
use kmp_coinfall::snapshot::{PlayerSave, Snapshot};
use kmp_coinfall::vote::{self, Ballot, Vote};
use net::{Act, ActMsg, Msg, OfferMsg, StateMsg, VoteView};
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

pub const ID: &str = "coinfall";

// ------------------------------------------------------------------ settings

/// `[coinfall]` in kmp.toml.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub enabled: bool,
    /// A new campaign (no sidecar yet, reign day 1) opts in by itself.
    pub opt_in_new: bool,
    /// The key that brings a minimized draft back (virtual-key code; None = no key).
    pub reopen_key: Option<i32>,
    /// The controller button that does the same.
    pub reopen_pad: crate::counter::PadButton,
    /// The crew signal (COINFALL-COOP-CARDS §2.8): its own key and controller button.
    pub signal_key: Option<i32>,
    pub signal_pad: crate::counter::PadButton,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { enabled: true, opt_in_new: true, reopen_key: reopen::DEFAULT_KEY, reopen_pad: reopen::DEFAULT_PAD, signal_key: crew::DEFAULT_KEY, signal_pad: crew::DEFAULT_PAD }
    }
}

pub const DEFAULT_TEXT: &str = "\n[coinfall]\n\
# Coinfall, the draft-a-writ mode (docs/design/AUGMENTS.md). On unless coinfall = false under\n\
# [mods], and then acts only in a campaign that opted in. In co-op the host's campaign decides.\n\
# It brings the threat director: the difficulty step of the drafts is [director] tier.\n\
enabled = true\n\
# true: every campaign you START from now on plays Coinfall; campaigns you have stay as they are.\n\
opt_in_new = true\n\
# Sprint puts a draft away and the game goes on; this key or controller button brings it back\n\
# (\"none\" = no key or button: walking back inside the walls brings it back instead).\n\
reopen_key = \"e\"\n\
# \"r3\" (right stick click), \"l3\", \"view\" or \"none\".\n\
reopen_pad = \"r3\"\n\
# The crew signal (co-op writs): the steed rears and the writ that fits where you stand acts.\n\
# Its own key and controller button (\"l3\" = left stick click; \"none\" = no button).\n\
signal_key = \"q\"\n\
signal_pad = \"l3\"\n";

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
            ("reopen_key", Value::Str(s)) => match reopen::parse_key(s) {
                Some(k) => self.reopen_key = k,
                None => return false,
            },
            ("reopen_pad", Value::Str(s)) => match crate::counter::PadButton::parse(s) {
                Some(b) => self.reopen_pad = b,
                None => return false,
            },
            ("signal_key", Value::Str(s)) => match reopen::parse_key(s) {
                Some(k) => self.signal_key = k,
                None => return false,
            },
            ("signal_pad", Value::Str(s)) => match crate::counter::PadButton::parse(s) {
                Some(b) => self.signal_pad = b,
                None => return false,
            },
            // Older files have it. Not used: the director runs with Coinfall and its tier is the step.
            ("step", Value::Int(_)) if k.starts_with("coinfall.") => {}
            _ => return false,
        }
        true
    }
    fn json(&self) -> Json {
        Json::obj().with("enabled", self.enabled).with("opt_in_new", self.opt_in_new).with("reopen_key", reopen::key_name(self.reopen_key)).with("reopen_pad", self.reopen_pad.name())
            .with("signal_key", reopen::key_name(self.signal_key))
            .with("signal_pad", self.signal_pad.name())
    }
}

// ------------------------------------------------------------------ state

/// Dawns without a draft before one is owed anyway.
const DRY_DAWNS: u32 = 5;
/// Gems writs make, a player an island (COINFALL-PASS-2 C8; Greedmark rewards apart).
const GEMS_PER_ISLAND: u32 = 4;
const SEASON_SUMMER: i32 = 1;
const SEASON_AUTUMN: i32 = 2;
const SEASON_WINTER: i32 = 4;
const SEASON_SPRING: i32 = 8;

/// The game's `Season` (flags: 1, 2, 4, 8) as the engine's, for `season:` gates.
fn season_of(s: i32) -> Option<kmp_coinfall::card::Season> {
    use kmp_coinfall::card::Season::*;
    match s {
        SEASON_SUMMER => Some(Summer),
        SEASON_AUTUMN => Some(Autumn),
        SEASON_WINTER => Some(Winter),
        SEASON_SPRING => Some(Spring),
        _ => None,
    }
}

/// The host's (or the solo player's) seat, and the owner a benched hand is saved under.
const ME: usize = 0;
const OWN: Owner = Owner::Player(ME);

/// A joined player at the table; the seat number is the session's slot.
struct Seat {
    peer: u16,
    name: String,
    /// Their last ACTs answered.
    answers: Answers,
}

/// What a player who left will find again, known by name (the session has no other identity; the
/// content mod's steeds use the same).
#[derive(Clone)]
struct Bench {
    name: String,
    save: PlayerSave,
    answers: Answers,
}

/// A player's last ACTs answered, (number, done), oldest first. More than one, because a player can
/// have an ACT under way on each open screen: when the link drops, each of them has to be settled
/// for itself.
type Answers = Vec<(u32, bool)>;
/// More than the screens one player can have open.
const ANSWERS_KEPT: usize = 16;

/// A name that says nothing about who it is: an unnamed peer's hand is not kept.
fn nameless(name: &str) -> bool {
    matches!(name, "" | "kmp")
}

/// One campaign's Coinfall state (all of it goes to the sidecar, see `save.rs`).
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
    /// Joined players, by seat (never [`ME`]).
    seats: BTreeMap<usize, Seat>,
    /// Players who left, longest away first.
    bench: Vec<Bench>,
    /// Whose turn to break a tied vote comes next: the first player at this seat or after it.
    turn: usize,
    vote: Option<Vote>,
    /// Things of ours in the world, as the game's last save met them. The live ones are `gold`'s
    /// own: the sidecar is also written between saves.
    marks: Vec<gold::Mark>,
}

/// What one ACT did.
#[derive(Debug, PartialEq)]
struct Done {
    text: String,
    /// Coins a skip pays at that player's feet.
    coins: u32,
}

impl Camp {
    /// A vote is on: more than one player, and a crew screen open.
    fn voting(&self) -> Option<&Vote> {
        self.vote.as_ref().filter(|_| self.reign.players() > 1)
    }

    /// The table follows the session: players who left go to the bench with their hand and open
    /// screens, players who came sit down with what they left, or with nothing. `roster` is (peer,
    /// slot, name) of everyone caught up. Returns what changed, for the log.
    fn sync_seats(&mut self, roster: &[(u16, usize, String)]) -> Vec<String> {
        let mut log = Vec::new();
        let gone: Vec<usize> = self.seats.iter().filter(|(s, x)| !roster.iter().any(|r| (r.0, r.1) == (x.peer, **s))).map(|(s, _)| *s).collect();
        for s in gone {
            let Some(seat) = self.seats.remove(&s) else { continue };
            let save = self.reign.unseat(s);
            if let Some(v) = self.vote.as_mut() {
                v.leave(s);
            }
            log.push(format!("{} (slot {s}) left with {} writs and {} open screens", seat.name, save.held.len(), save.screens.len()));
            if !nameless(&seat.name) && (!save.is_empty() || !seat.answers.is_empty()) {
                self.bench.push(Bench { name: seat.name, save, answers: seat.answers });
            }
        }
        for (peer, s, name) in roster {
            if *s == ME || self.seats.contains_key(s) {
                continue;
            }
            // One hand, one player: while a namesake sits here, a second one starts empty.
            let twin = self.seats.values().any(|x| x.name == *name);
            // Two namesakes may both have left something: the fuller hand first, then the older one.
            let mut theirs = self.bench.iter().enumerate().filter(|(_, b)| b.name == *name && !twin && !nameless(name)).map(|(i, b)| (std::cmp::Reverse(b.save.held.len()), i));
            let at = theirs.next().map(|first| theirs.fold(first, |a, b| a.min(b)).1);
            let back = at.map(|i| self.bench.remove(i));
            self.reign.seat(*s, back.as_ref().map(|b| &b.save));
            log.push(format!("{name} (slot {s}) sits down with {} writs{}", self.reign.hand(*s).len(), if back.is_some() { " (back)" } else { "" }));
            self.seats.insert(*s, Seat { peer: *peer, name: name.clone(), answers: back.map(|b| b.answers).unwrap_or_default() });
        }
        log
    }

    /// The campaign as the host alone goes on with it: everyone else on the bench.
    fn alone(&self) -> (Reign, Vec<Bench>) {
        let mut r = self.reign.clone();
        let mut bench = self.bench.clone();
        for (s, seat) in &self.seats {
            let save = r.unseat(*s);
            if !nameless(&seat.name) {
                bench.push(Bench { name: seat.name.clone(), save, answers: seat.answers.clone() });
            }
        }
        r.trim_seats();
        (r, bench)
    }

    /// After a load: what the players on the bench hold is taken.
    fn reserve_benched(&mut self) {
        let ids: Vec<String> = self.bench.iter().flat_map(|b| b.save.held.iter().map(|h| h.0.clone())).collect();
        self.reign.reserve(ids.iter().map(|s| s.as_str()));
    }

    fn vote_view(&self, p: usize) -> Option<VoteView> {
        let v = self.voting()?;
        let s = self.reign.screen(v.screen)?;
        let mut votes: BTreeMap<String, u32> = s.offers.iter().map(|o| (self.reign.card(o.card).id.clone(), v.votes_for(Ballot::Card(o.card)) as u32)).collect();
        votes.insert(net::SKIP.into(), v.votes_for(Ballot::Skip) as u32);
        votes.retain(|_, n| *n > 0);
        Some(VoteView {
            screen: v.screen,
            holder: vote::crown_holder(self.turn, &self.reign.present()),
            voted: v.voted(p),
            paid: v.cost(p, 1) == 0,
            votes,
            cast: v.count() as u32,
            of: self.reign.players() as u32,
        })
    }

    /// One player's choice, already paid for. Checked as if it came from anywhere: the screen must
    /// be theirs, the writ still on it, the price the one the rules ask. An Err changed nothing.
    fn perform(&mut self, p: usize, a: &ActMsg, now: u64) -> Result<Done, String> {
        let s = self.reign.screen(a.screen).cloned().ok_or("that screen is gone")?;
        if s.owner != Owner::Crew && s.owner != Owner::Player(p) {
            return Err("that is another player's screen".into());
        }
        let slot = || a.writ.as_ref().and_then(|w| s.offers.iter().position(|o| self.reign.card(o.card).id == *w)).ok_or("that writ is not on the screen any more");
        let name = a.writ.clone().unwrap_or_default();
        let view = self.vote_view(p).filter(|_| s.owner == Owner::Crew);
        let want = price(&self.reign, &s, a.act, p, view.as_ref(), 1)?;
        let free = want.coins == vote::VOTE_COINS && a.paid == Cost::default();
        if view.is_some() && a.act.closes() {
            if a.paid != want && !free {
                return Err("the price changed".into());
            }
            let b = if a.act == Act::Skip { Ballot::Skip } else { Ballot::Card(s.offers[slot()?].card) };
            self.vote.as_mut().ok_or("no vote")?.cast(&s, p, b, a.paid.coins, now)?;
            return Ok(Done { text: format!("voted for {}", if a.act == Act::Skip { net::SKIP } else { &name }), coins: 0 });
        }
        if a.paid != want {
            return Err("the price changed".into());
        }
        let r = &mut self.reign;
        let done = match a.act {
            Act::Pick => {
                let k = s.offers.iter().position(|o| r.card(o.card).id == name).ok_or("that writ is not on the screen any more")?;
                let res = r.pick(s.id, Choice::Offer(k)).map_err(refusal)?;
                Done { text: format!("took {} (seal {}, {})", name, res.seals, if res.to_kingdom { "kingdom" } else { "personal" }), coins: 0 }
            }
            Act::Skip => {
                let coins = r.skip(s.id).map_err(refusal)?;
                Done { text: format!("skipped (+{coins} coins)"), coins }
            }
            Act::Reroll | Act::Banish | Act::Gamble => {
                let k = if a.act == Act::Gamble { 0 } else { s.offers.iter().position(|o| r.card(o.card).id == name).ok_or("that writ is not on the screen any more")? };
                let cost = match a.act {
                    Act::Reroll => r.reroll(s.id, k),
                    Act::Banish => r.banish(s.id, k),
                    _ => r.gamble(s.id),
                }
                .map_err(refusal)?;
                Done { text: format!("{} {name} ({})", a.act.name(), cost_text(cost)), coins: 0 }
            }
        };
        self.follow_vote();
        Ok(done)
    }

    /// Answers a joined player's ACT: (its number, done, text for the player, the seat and the
    /// coins to drop when something was done now). Said twice, it is answered alike and done once.
    #[allow(clippy::type_complexity)]
    fn answer(&mut self, peer: u16, a: &ActMsg, now: u64) -> (u32, bool, String, Option<(usize, u32)>) {
        let Some((k, seat)) = self.seats.iter().find(|(_, s)| s.peer == peer).map(|(k, s)| (*k, s)) else {
            return (a.n, false, "you are not at the host's table yet".into(), None);
        };
        if let Some(ok) = answered(&seat.answers, a.n) {
            return (a.n, ok, "answered before".into(), None);
        }
        let r = self.perform(k, a, now);
        if let Some(s) = self.seats.get_mut(&k) {
            s.answers.push((a.n, r.is_ok()));
            let over = s.answers.len().saturating_sub(ANSWERS_KEPT);
            s.answers.drain(..over);
        }
        match r {
            Ok(d) => (a.n, true, d.text, Some((k, d.coins))),
            Err(e) => (a.n, false, e, None),
        }
    }

    /// The vote belongs to the first crew screen, and only while there is a crew to vote.
    fn follow_vote(&mut self) {
        let crew = self.reign.screens().iter().find(|s| s.owner == Owner::Crew).cloned();
        self.vote = match (self.vote.take(), crew) {
            (Some(mut v), Some(s)) if v.screen == s.id => {
                v.sync(&s);
                Some(v).filter(|v| self.reign.players() > 1 || v.count() > 0)
            }
            (_, Some(s)) if self.reign.players() > 1 => Some(Vote::new(s.id)),
            _ => None,
        };
    }

    /// Ends the crew's vote when it is over: takes the winner and passes the turn. Returns the log
    /// line and the coins a skip pays.
    fn settle_vote(&mut self, now: u64, dusk: bool) -> Option<Done> {
        self.follow_vote();
        let present = self.reign.present();
        let v = self.vote.as_ref().filter(|v| v.over(&present, now, dusk))?;
        let s = self.reign.screen(v.screen).cloned()?;
        let holder = vote::crown_holder(self.turn, &present);
        let count = v.count();
        let win = v.winner(&s, holder);
        let taken = match win {
            Some(Ballot::Card(c)) => s.offers.iter().position(|o| o.card == c).and_then(|k| self.reign.pick(s.id, Choice::Offer(k)).ok()).map(|res| format!("{} (seal {})", self.reign.card(c).id, res.seals)),
            _ => None,
        };
        let coins = if taken.is_none() { self.reign.skip(s.id).unwrap_or(0) } else { 0 };
        self.turn = holder.map_or(0, |h| h + 1);
        self.vote = None;
        self.follow_vote();
        let how = if count == 0 { "nobody voted by dusk".into() } else { format!("{count} of {} voted", present.len()) };
        Some(Done { text: format!("the crew's vote on screen {} is over ({how}; ties: slot {holder:?}): {}", s.id, taken.unwrap_or("skipped".into())), coins })
    }
}

/// What the host answered to ACT `n`, None if it never got it. Numbers only count up, so one older
/// than all that are kept was answered too; that one counts as done.
fn answered(kept: &[(u32, bool)], n: u32) -> Option<bool> {
    let newest = kept.last()?.0;
    if n > newest {
        return None;
    }
    match kept.iter().find(|a| a.0 == n) {
        Some(a) => Some(a.1),
        None if n < kept[0].0 => Some(true),
        // Between two that were answered: it was lost with the link.
        None => None,
    }
}

/// What a choice costs player `me`, whose purse holds `coins`. The host and the client reckon with
/// the same function, the client on its copy of the reign.
fn price(r: &Reign, s: &Screen, act: Act, me: usize, vote: Option<&VoteView>, coins: u32) -> Result<Cost, String> {
    if let Some(v) = vote.filter(|_| s.owner == Owner::Crew) {
        if v.screen != s.id {
            return Err("the crew votes on another screen first".into());
        }
        if act.closes() {
            return if v.voted { Err("you have voted".into()) } else { Ok(Cost { coins: if v.paid { 0 } else { vote::VOTE_COINS.min(coins) }, gems: 0 }) };
        }
        if v.holder != Some(me) {
            return Err("only the player who breaks ties may change the screen".into());
        }
        if v.cast > 0 {
            return Err("the vote has begun".into());
        }
    }
    Ok(match act {
        Act::Pick | Act::Skip => Cost::default(),
        Act::Reroll => r.reroll_price(s.owner),
        Act::Gamble => Cost { coins: 0, gems: r.rules.gamble_gems },
        Act::Banish => Cost { coins: 0, gems: r.rules.banish_gems },
    })
}

/// A client's copy of the host's table.
#[derive(Default)]
struct Mirror {
    state: Option<StateMsg>,
    offer: Option<OfferMsg>,
    reign: Option<Reign>,
}

/// An ACT on its way: paid for, not answered.
#[derive(Clone, Debug)]
struct Sent {
    /// The host's campaign it was for.
    camp: String,
    msg: ActMsg,
    at: u64,
    /// The session ended before the answer came.
    cut: bool,
}

impl Sent {
    /// The session this was sent in ended. Back in the same campaign the host says which ACT of
    /// ours it answered, and how. False = this one was not done and its coins go back.
    fn settled(&self, camp: &str, answers: &[(u32, bool)]) -> bool {
        // Another campaign or reign: those coins are not in this purse.
        self.camp != camp || answered(answers, self.msg.n) == Some(true)
    }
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
    /// Minimized (sprint, the reopen control or danger): it comes back with the reopen control,
    /// or the next dawn. With no reopen control set, also when the monarch leaves the borders and
    /// comes back.
    closed: bool,
    away: bool,
    /// The draft could be on screen now (it waits, daylight, the monarch has the keys), and how
    /// many screens wait for this player. Read each poll; the badge and the reopen control use it.
    can_open: bool,
    waiting: usize,
    /// Watches the open draft for danger; the next greed look (ms).
    guard: reopen::Guard,
    next_look: u64,
    /// Minimizes by cause, and the last one.
    minimized: BTreeMap<&'static str, u32>,
    last_minimize: Option<String>,
    /// The game is in play and the monarch has the keys.
    playable: bool,
    mode: Mode,
    sel: usize,
    pad: input::Pad,
    screen: u32,
    last_error: Option<String>,
    /// Since when Coinfall acts in this campaign.
    since: u64,
    picks: u32,
    /// Client: the host's table, and our own seat at it.
    mirror: Mirror,
    /// Client: ACTs without an answer yet.
    sent: Vec<Sent>,
    next_n: u32,
    /// Client: (done, refused, paid back).
    answers: (u32, u32, u32),
    /// The day the put-aside screen was last looked at.
    day: u32,
    /// Host: the last STATE and OFFER sent to each peer.
    told: BTreeMap<u16, (Vec<u8>, Vec<u8>)>,
    /// Host: messages that made no sense.
    ignored: u32,
}

static LIVE: Mutex<Option<Live>> = Mutex::new(None);
static SETTINGS: Mutex<Option<Settings>> = Mutex::new(None);
static PORTALS: AtomicU32 = AtomicU32::new(0);
static NEXT_POLL: AtomicU64 = AtomicU64::new(0);
static NEXT_SWEEP: AtomicU64 = AtomicU64::new(0);
const POLL_MS: u64 = 250;
const SWEEP_MS: u64 = 2000;
/// How long the first draft in a campaign waits for the director's tier.
const TIER_WAIT_MS: u64 = 5000;
/// `P_card` as f64 bits; `u64::MAX` (a NaN) = not measured.
static POWER: AtomicU64 = AtomicU64::new(u64::MAX);
/// Coinfall acts here: a solo or hosted campaign that opted in, or a client of one.
static ACTING: AtomicBool = AtomicBool::new(false);

// ------------------------------------------------------------------ the tie with the director

/// Whether the threat director comes with Coinfall in a campaign (Stephen, 2026-12-12 item 11).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tie {
    /// Coinfall has not looked at this campaign yet: the director plans nothing until it has.
    Unknown,
    Off,
    On,
}

/// What Coinfall said last: (campaign key, opted in). No key = no campaign of ours, whatever it is.
static TIE: Mutex<Option<(Option<String>, bool)>> = Mutex::new(None);

fn say_tie(key: Option<&str>, on: bool) {
    *lock(&TIE) = Some((key.map(|k| k.to_string()), on));
}

fn tie_of(said: &Option<(Option<String>, bool)>, key: &str) -> Tie {
    match said {
        Some((None, _)) => Tie::Off,
        Some((Some(k), on)) if k == key => if *on { Tie::On } else { Tie::Off },
        _ => Tie::Unknown,
    }
}

/// The tie for campaign `key` (the director asks each poll).
pub fn tie(key: &str) -> Tie {
    if crate::mods::is_on(ID) { tie_of(&lock(&TIE), key) } else { Tie::Off }
}

/// A draft screen is up and holds the local monarch's input (the villager counter ignores its
/// keys then).
pub fn draft_up() -> bool {
    input::held_by_draft()
}

/// The campaign being played is tied.
pub fn tied_now() -> bool {
    matches!(&*lock(&TIE), Some((_, true)))
}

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
        seats: BTreeMap::new(),
        bench: vec![],
        turn: 0,
        vote: None,
        marks: vec![],
    }
}

/// Writes the campaign's sidecar now.
fn flush(c: &Camp, why: &str) {
    if crate::sidecar::key_deleted(&c.key) {
        return;
    }
    if crate::sidecar::save(ID, &c.key, &save::camp_json(c)).is_ok() {
        info!("coinfall: sidecar {} written ({why}): {} kingdom, {} personal writs, {} screens open, {} other players' hands", c.key, c.reign.kingdom().len(), c.reign.hand(ME).len(), c.reign.screens().len(), c.seats.len() + c.bench.len());
    }
}

/// Core flusher, right after a game save: also writes state that only the calendar changed.
fn flush_after_save(why: &str) {
    let on = card_power().is_some();
    with_live(|l| {
        if let Some(c) = l.camp.as_mut() {
            // Riders set down when Coinfall was switched off are in this save: not in the sidecar too.
            let moved = ragged::persist(&c.key, &mut c.caps) | gold::persist(&c.key, c.reign_no, &mut c.marks);
            if moved || (on && c.opted_in) {
                flush(c, why);
            }
        }
    });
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
    if v.is_empty() && c.owed.is_empty() && !c.reign.draft_waits() {
        c.dry_dawns += 1;
        if c.dry_dawns >= DRY_DAWNS {
            v.push("five quiet dawns");
        }
    }
    v
}

/// A new day's first light. Opens at most one draft, and none over screens still unpicked (in
/// co-op one idle player does not count, see `Reign::draft_waits`).
fn dawn(c: &mut Camp, f: &game::Facts) -> Option<String> {
    fishing::dawn(c, f.day.saturating_sub(c.last_dawn));
    c.last_dawn = f.day;
    c.reign.dawn(true);
    for r in dawn_reasons(c, f) {
        info!("coinfall: day {}: a draft is owed ({r})", f.day);
        c.owed.push(r.to_string());
    }
    if c.owed.is_empty() || c.reign.draft_waits() {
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
        CapPer::Reign => "reign".to_string(),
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

/// Where the monarch at a seat stands.
unsafe fn place_of(rt: &Runtime, seat: usize) -> Option<[f32; 3]> {
    let m = if seat == ME { crate::debug::local_monarch(rt) } else { crate::players::players().seen(rt).into_iter().find(|m| m.slot as usize == seat).map(|m| m.monarch as Ptr) };
    crate::debug::position(rt, m?)
}

/// Drops a reward for the monarch at `seat`, or at the castle. What is too much to drop goes into
/// that player's purse: ours here, another player's through their own game.
unsafe fn reward(rt: &Runtime, c: &Camp, seat: usize, gem: bool, n: u32, castle: bool) -> Result<u32, String> {
    let mut at = place_of(rt, seat).ok_or("no monarch there")?;
    if let Some(x) = castle.then(|| game::castle_x(rt)).flatten() {
        at[0] = x;
    }
    let (dropped, rest) = game::spawn(rt, gem, n, at)?;
    if rest > 0 && castle {
        // A pile at the castle has no bag to spill: the rest falls in later bursts (pass 2 V1).
        economy::queue(gem, rest, at, 500);
    } else if rest > 0 {
        let cost = if gem { Cost { coins: 0, gems: rest } } else { Cost { coins: rest, gems: 0 } };
        pay_purse(rt, c, seat, cost);
    }
    Ok(dropped + rest)
}

/// Coins or gems straight into a seat's purse: ours here, another player's through their game.
unsafe fn pay_purse(rt: &Runtime, c: &Camp, seat: usize, cost: Cost) {
    match c.seats.get(&seat) {
        Some(s) => {
            net::send(Some(s.peer), &Msg::Pay(cost));
        }
        None => {
            game::put(rt, cost.coins, cost.gems);
        }
    }
}

/// The kingdom's granary (pass 2 V6, Tithe Barn), in the caps so it rides the sidecar.
const GRANARY: &str = "granary";

/// Harvests (pass 2 V6): each lays coins by in the granary, up to its size.
fn harvests(c: &mut Camp) {
    let h = economy::take_harvests();
    if h.is_empty() {
        return;
    }
    let Some(seat) = c.reign.present().first().copied() else { return };
    for x in effects::payouts(&c.reign, seat, Event::Harvest) {
        let Reward::Store { blessed, cap } = x.reward else { continue };
        let have = c.caps.get(GRANARY).map_or(0, |e| e.1);
        let add: u32 = h.iter().map(|b| if *b { blessed } else { x.amount as u32 }).sum();
        let now = (have + add).min(cap);
        c.caps.insert(GRANARY.into(), ("reign".into(), now));
        info!("coinfall: {} harvests: granary {have} -> {now} (holds {cap})", h.len());
    }
}

/// Felled trees (pass 2 V5): the held tree writs, summed for the hook, and the extra bursts.
unsafe fn trees(c: &mut Camp, f: &game::Facts) {
    let mut p = economy::TreePlan::default();
    for seat in c.reign.present() {
        for x in effects::payouts(&c.reign, seat, Event::TreeFelled) {
            if let Reward::Trees { bursts, min_each, gem_chance, gem_cap } = x.reward {
                p.bursts += bursts;
                p.min_each = p.min_each.max(min_each);
                p.gem_chance = 1.0 - (1.0 - p.gem_chance) * (1.0 - gem_chance);
                p.gem_cap += gem_cap;
            }
        }
    }
    if economy::plan() != p {
        info!("coinfall: tree writs now: {p:?}");
        economy::set_plan(p);
    }
    for t in economy::take_felled() {
        let gem_ok = p.gem_cap > 0
            && c.caps.get("tree gems").is_none_or(|e| e.0 != period(CapPer::Day, f) || e.1 < p.gem_cap)
            && c.caps.get(&format!("gems@{ME}")).is_none_or(|e| e.0 != period(CapPer::Island, f) || e.1 < GEMS_PER_ISLAND);
        let gem = economy::burst_tree(&t, &p, gem_ok);
        if gem {
            within_cap(&mut c.caps, "tree gems", Some((p.gem_cap, CapPer::Day)), f, 1);
            within_cap(&mut c.caps, &format!("gems@{ME}"), Some((GEMS_PER_ISLAND, CapPer::Island)), f, 1);
        }
        info!("coinfall: a tree fell at x {:.1} (yield {}..{}{}): {} extra bursts{}", t.at[0], t.yield_range.0, t.yield_range.1, if t.padded { format!(", floor {}", p.min_each) } else { String::new() }, p.bursts, if gem { ", a gem" } else { "" });
        push_event("coinfall_payout", ID, Json::obj().with("from", "trees").with("event", Event::TreeFelled.name()).with("paid", format!("{} bursts{}", p.bursts, if gem { " and a gem" } else { "" })));
    }
}

/// Pays what `event` is worth to the writs held, at every monarch's feet.
unsafe fn pay(rt: &Runtime, c: &mut Camp, f: &game::Facts, event: Event) {
    for seat in c.reign.present() {
        pay_seat(rt, c, f, event, seat);
    }
}

unsafe fn pay_seat(rt: &Runtime, c: &mut Camp, f: &game::Facts, event: Event, seat: usize) {
    static RNG: Mutex<Option<kmp_coinfall::rng::Rng>> = Mutex::new(None);
    let roll = || lock(&RNG).get_or_insert_with(|| kmp_coinfall::rng::Rng::new(tick_ms())).f64();
    for mut p in effects::payouts(&c.reign, seat, event) {
        if seat != ME {
            p.key = format!("{}@{seat}", p.key);
        }
        if p.chance < 1.0 && roll() >= p.chance {
            continue;
        }
        if p.winter_only && f.season != SEASON_WINTER {
            continue;
        }
        if let Reward::TopUp { to, at_most } = p.reward {
            let players = c.reign.present().len() as u32;
            let (gap, seen) = match economy::top_up_gap(rt, seat, ME, to, at_most, players) {
                Ok(x) => x,
                Err(e) => {
                    warn!("coinfall: {} could not read the purse at seat {seat}: {e}", p.key);
                    continue;
                }
            };
            if gap == 0 || within_cap(&mut c.caps, &p.key, p.cap, f, 1) == 0 {
                push_event("coinfall_payout", ID, Json::obj().with("from", p.key.clone()).with("event", event.name()).with("paid", "nothing").with("seen", seen));
                continue;
            }
            pay_purse(rt, c, seat, Cost { coins: gap, gems: 0 });
            if seat == ME {
                game::sparkle(rt);
            }
            info!("coinfall: {} on {}: purse topped up by {gap} to {to}", p.key, event.name());
            push_event("coinfall_payout", ID, Json::obj().with("from", p.key).with("event", event.name()).with("paid", format!("{gap} coin top-up")).with("seen", seen));
            continue;
        }
        if matches!(p.reward, Reward::Trees { .. } | Reward::Store { .. }) {
            continue;
        }
        if let Reward::Release { share } = p.reward {
            let have = c.caps.get(GRANARY).map_or(0, |e| e.1);
            let k = ((have as f64 * share).ceil() as u32).min(have);
            if k == 0 {
                continue;
            }
            let done = match reward(rt, c, seat, false, k, true) {
                Ok(n) => {
                    c.caps.insert(GRANARY.into(), ("reign".into(), have - k));
                    format!("{n} coins from the granary at the castle ({} left)", have - k)
                }
                Err(e) => format!("nothing ({e})"),
            };
            info!("coinfall: {} on {}: {done}", p.key, event.name());
            push_event("coinfall_payout", ID, Json::obj().with("from", p.key).with("event", event.name()).with("paid", done));
            continue;
        }
        if let Reward::Repay { share } = p.reward {
            let owed = stash::take_ledger(seat);
            let n = ((owed as f64 * share).floor() as u32).min(p.amount as u32);
            if n > 0 {
                pay_purse(rt, c, seat, Cost { coins: n, gems: 0 });
                if seat == ME {
                    game::sparkle(rt);
                }
            }
            info!("coinfall: {} on {}: {owed} coins knocked out since the last dawn, {n} paid back", p.key, event.name());
            push_event("coinfall_payout", ID, Json::obj().with("from", p.key).with("event", event.name()).with("paid", format!("{n} coins back of {owed}")));
            continue;
        }
        if let Reward::Stash { grow, else_castle } = p.reward {
            if within_cap(&mut c.caps, &p.key, p.cap, f, 1) == 0 {
                continue;
            }
            let n = p.amount as u32;
            let done = if seat != ME {
                // No STASH message yet: a crewmate's share is the castle pile (co-op stand-in).
                match reward(rt, c, seat, false, n.max(else_castle), true) {
                    Ok(k) => format!("{k} coins at the castle (crewmate)"),
                    Err(e) => format!("nothing ({e})"),
                }
            } else {
                stash::grow(grow);
                if stash::capacity() == 0 && else_castle > 0 {
                    match reward(rt, c, seat, false, else_castle, true) {
                        Ok(k) => format!("{k} coins at the castle (no stash)"),
                        Err(e) => format!("nothing ({e})"),
                    }
                } else {
                    let k = stash::fill(n);
                    game::sparkle(rt);
                    format!("stash +{grow} room, +{k} coins ({}/{})", stash::coins(), stash::capacity())
                }
            };
            info!("coinfall: {} on {}: {done}", p.key, event.name());
            push_event("coinfall_payout", ID, Json::obj().with("from", p.key).with("event", event.name()).with("paid", done));
            continue;
        }
        let mut amount = p.amount;
        if let Some((_, div)) = &p.per {
            amount *= (game::working_farmlands(rt) / div) as f64;
        }
        let n = amount.floor() as u32 + (roll() < amount.fract()) as u32;
        let n = if p.cap_events { if within_cap(&mut c.caps, &p.key, p.cap, f, 1) == 1 { n } else { 0 } } else { within_cap(&mut c.caps, &p.key, p.cap, f, n) };
        // Writ-made gems share one cap a player an island (pass 2 critique C8).
        let n = if matches!(p.reward, Reward::Currency { currency: Currency::Gem, .. }) { within_cap(&mut c.caps, &format!("gems@{seat}"), Some((GEMS_PER_ISLAND, CapPer::Island)), f, n) } else { n };
        if n == 0 {
            continue;
        }
        let done = match p.reward {
            Reward::Currency { currency, at } => match reward(rt, c, seat, currency == Currency::Gem, n, at == At::Castle) {
                Ok(k) => format!("{k} {}", currency.name()),
                Err(e) => {
                    warn!("coinfall: {} could not pay {n} {}: {e}", p.key, currency.name());
                    continue;
                }
            },
            Reward::Empower(FarmTarget::Nearest) => match place_of(rt, seat) {
                Some(p) => format!("{} fields blessed", game::empower(rt, Some(p[0]))),
                None => continue,
            },
            Reward::Empower(_) => format!("{} fields blessed", game::empower(rt, None)),
            Reward::TopUp { .. } | Reward::Trees { .. } | Reward::Stash { .. } | Reward::Repay { .. } | Reward::Store { .. } | Reward::Release { .. } => continue,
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

/// What one player looks at: the reign (a client's copy of it), their seat, and the moment.
struct Table<'a> {
    r: &'a Reign,
    me: usize,
    vote: Option<VoteView>,
    /// The director runs: cards show their Tithe.
    threat: bool,
    /// ACTs on their way to the host.
    sent: &'a [Sent],
}

impl Table<'_> {
    fn busy(&self, screen: u32) -> Option<&ActMsg> {
        self.sent.iter().filter(|x| !x.cut).map(|x| &x.msg).find(|m| m.screen == screen)
    }
    fn answered(&self, s: &Screen) -> bool {
        self.busy(s.id).is_some_and(|m| m.act.closes())
    }
    /// The screens waiting for this player, in the order they are shown: our own first, then the
    /// crew's while we have not voted on it. One we already answered is gone at once, not when the
    /// host's answer arrives.
    fn open_screens(&self) -> impl Iterator<Item = &Screen> + '_ {
        let own = self.r.screens().iter().filter(|s| s.owner == Owner::Player(self.me) && !self.answered(s));
        let crew = self.r.screens().iter().find(|s| s.owner == Owner::Crew).filter(|s| !self.answered(s) && !self.vote.as_ref().is_some_and(|v| v.screen == s.id && v.voted));
        own.chain(crew)
    }
    /// The screen to show.
    fn front(&self) -> Option<&Screen> {
        self.open_screens().next()
    }
    /// How many screens wait (the badge's number).
    fn waiting(&self) -> usize {
        self.open_screens().count()
    }
    fn price(&self, s: &Screen, act: Act, purse: (u32, u32)) -> Result<Cost, String> {
        price(self.r, s, act, self.me, self.vote.as_ref(), purse.0)
    }
}

/// The table in front of this game's player, if Coinfall acts here.
fn table(l: &Live) -> Option<Table<'_>> {
    if let Some(c) = &l.camp {
        return Some(Table { r: &c.reign, me: ME, vote: c.vote_view(ME), threat: crate::director::active(), sent: &[] });
    }
    let (st, r) = (l.mirror.state.as_ref()?, l.mirror.reign.as_ref()?);
    let me = crate::nplayer::client_slot()? as usize;
    Some(Table { r, me, vote: l.mirror.offer.as_ref().and_then(|o| o.vote.clone()), threat: st.threat, sent: &l.sent })
}

/// The screen's content, and what each choice along the row does. `None` = cannot be taken now.
fn view(t: &Table, s: &Screen, mode: Mode, purse: (u32, u32)) -> (ui::View, Vec<Option<Pick>>) {
    let (r, threat) = (t.r, t.threat);
    let vote = t.vote.as_ref().filter(|_| s.owner == Owner::Crew);
    let votes = |what: &str| vote.and_then(|v| v.votes.get(what)).copied().unwrap_or(0);
    // A card the host is drawing again stays blank until its answer.
    let busy = t.busy(s.id);
    let blank = |id: &str| busy.is_some_and(|m| m.act == Act::Gamble || m.writ.as_deref() == Some(id));
    let cards = s
        .offers
        .iter()
        .map(|o| {
            let c = r.card(o.card);
            if blank(&c.id) {
                return ui::CardView { name: "...".into(), text: String::new(), foot: String::new(), votes: String::new(), tint: ui::Tint::Dim, banner: None };
            }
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
                votes: match votes(&c.id) {
                    0 => String::new(),
                    1 => "1 vote".into(),
                    n => format!("{n} votes"),
                },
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
            _ if busy.is_some() => None,
            // A standing writ cannot be banished.
            Mode::Banish if r.card(s.offers[k].card).seals.is_endless() => None,
            _ => Some(Pick::Card(k)),
        })
        .collect();
    let mut actions = Vec::new();
    let mut add = |text: String, p: Pick, ok: bool| {
        actions.push((text, ok));
        choices.push((ok && busy.is_none()).then_some(p));
    };
    let mut title = match (s.owner, vote) {
        (Owner::Crew, None) => "A writ for the realm".to_string(),
        (Owner::Crew, Some(v)) => {
            let cost = if t.price(s, Act::Pick, purse) == Ok(Cost { coins: 1, gems: 0 }) { ": 1 coin" } else { "" };
            format!("The realm votes{cost}{}", if v.holder == Some(t.me) { ", you break ties" } else { "" })
        }
        _ => "A writ for the crown".to_string(),
    };
    match mode {
        Mode::Choose => {
            // While the crew votes, the player who breaks ties may change the screen until the
            // first vote is in; the others see only what they can do.
            let mut change = |name: &str, act: Act, p: Pick, more: bool| {
                if let Ok(c) = t.price(s, act, purse) {
                    add(format!("{name} ({})", cost_text(c)), p, more && purse.0 >= c.coins && purse.1 >= c.gems);
                }
            };
            change("Reroll", Act::Reroll, Pick::Reroll, true);
            change("Gamble", Act::Gamble, Pick::Gamble, s.tier != ScreenTier::Crown);
            change("Banish", Act::Banish, Pick::Banish, true);
            let pays = r.step.skip_coins();
            let skip = match votes(net::SKIP) {
                0 if pays > 0 => format!("Skip (+{pays})"),
                0 => "Skip".into(),
                1 => "Skip (1 vote)".into(),
                n => format!("Skip ({n} votes)"),
            };
            add(skip, Pick::Skip, true);
        }
        Mode::Reroll | Mode::Banish => {
            title = if mode == Mode::Reroll { "Reroll which writ?" } else { "Banish which writ?" }.into();
            add("Back".into(), Pick::Back, true);
        }
    }
    (ui::View { title, title_tint: tier_tint(s.tier), cards, actions }, choices)
}

fn refusal(e: ActError) -> String {
    match e {
        ActError::NoScreen => "no screen is open".to_string(),
        ActError::BadIndex => "no such card".into(),
        ActError::NoReplacement => "nothing left to draw for that slot".into(),
        ActError::NotAllowed(w) => w.into(),
    }
}

/// Does one choice on the front screen. Ok = what it did, for the log and the test commands. The
/// price leaves this player's purse first. Alone or as the host it is done here and now; a client
/// sends it to the host and gets its coins back if the host refuses.
unsafe fn choose(rt: &Runtime, l: &mut Live, p: Pick) -> Result<String, String> {
    let mode = std::mem::take(&mut l.mode);
    let t = table(l).ok_or("no campaign")?;
    let s = t.front().cloned().ok_or("no screen is open")?;
    let writ = |k: usize| s.offers.get(k).map(|o| t.r.card(o.card).id.clone()).ok_or("no such card");
    let (act, writ) = match (p, mode) {
        (Pick::Card(k), Mode::Choose) => (Act::Pick, Some(writ(k)?)),
        (Pick::Card(k), Mode::Reroll) => (Act::Reroll, Some(writ(k)?)),
        (Pick::Card(k), Mode::Banish) => (Act::Banish, Some(writ(k)?)),
        (Pick::Gamble, _) => (Act::Gamble, None),
        (Pick::Skip, _) => (Act::Skip, None),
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
    if t.busy(s.id).is_some() {
        return Err("the host has not answered the last choice on this screen yet".into());
    }
    let cost = t.price(&s, act, game::purse(rt))?;
    if !game::charge(rt, cost.coins, cost.gems) {
        return Err(format!("the purse does not hold {}", cost_text(cost)));
    }
    // The draft's own price is not a loss (keys or ctl `act` alike).
    l.guard.rebase(game::purse(rt));
    let mut msg = ActMsg { n: 0, screen: s.id, act, writ, paid: cost };
    if l.camp.is_none() {
        let camp = l.mirror.state.as_ref().map(|s| s.camp.clone()).unwrap_or_default();
        // Higher than in any earlier run of this game: the host remembers the last one.
        let start = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_secs() as u32);
        l.next_n = l.next_n.max(start).wrapping_add(1);
        msg.n = l.next_n;
        if !net::send(None, &Msg::Act(msg.clone())) {
            game::put(rt, cost.coins, cost.gems);
            return Err("the host cannot be reached".into());
        }
        let text = format!("{} {} sent to the host ({})", act.name(), msg.writ.clone().unwrap_or_default(), cost_text(cost));
        info!("coinfall: screen {}: {text}", s.id);
        l.sent.push(Sent { camp, msg, at: tick_ms(), cut: false });
        return Ok(text);
    }
    let c = l.camp.as_mut().ok_or("no campaign")?;
    let done = match c.perform(ME, &msg, tick_ms()) {
        Ok(d) => d,
        Err(e) => {
            game::put(rt, cost.coins, cost.gems);
            return Err(e);
        }
    };
    l.picks += (act == Act::Pick) as u32;
    note_pick(&msg, ME, &done.text);
    info!("coinfall: {} screen {}: {}", if s.owner == Owner::Crew { "kingdom" } else { "personal" }, s.id, done.text);
    after_choice(rt, l, ME, done.coins);
    Ok(done.text)
}

fn note_pick(a: &ActMsg, seat: usize, did: &str) {
    if a.act == Act::Pick {
        push_event("coinfall_pick", ID, Json::obj().with("writ", a.writ.clone()).with("slot", seat).with("did", did));
    }
}

/// Host or alone: the reign changed by a choice of the player at `seat`.
unsafe fn after_choice(rt: &Runtime, l: &mut Live, seat: usize, coins: u32) {
    let Some(c) = l.camp.as_mut() else { return };
    if coins > 0 {
        if let Err(e) = reward(rt, c, seat, false, coins, false) {
            warn!("coinfall: the skip's coins were not paid: {e}");
        }
    }
    end_vote(rt, c, false);
    flush(c, "choice");
    POWER.store(c.reign.p_card().to_bits(), Ordering::Release);
    NEXT_SWEEP.store(0, Ordering::Release);
}

/// Closes the crew's vote if it is over. True = it was.
unsafe fn end_vote(rt: &Runtime, c: &mut Camp, dusk: bool) -> bool {
    let mut any = false;
    while let Some(d) = c.settle_vote(tick_ms(), dusk) {
        any = true;
        info!("coinfall: {}", d.text);
        push_event("coinfall_vote", ID, Json::obj().with("did", d.text));
        if d.coins > 0 {
            if let Err(e) = reward(rt, c, ME, false, d.coins, true) {
                warn!("coinfall: the skip's coins were not paid: {e}");
            }
        }
    }
    any
}

// ------------------------------------------------------------------ the session

fn nonsense(l: &mut Live, from: &str, body: &[u8]) {
    l.ignored += 1;
    if l.ignored <= 5 {
        warn!("coinfall: a message from {from} makes no sense and was ignored ({} bytes)", body.len());
    }
}

/// Host: a client's message. Its seat is the sender's, whatever the body says.
unsafe fn on_act(rt: &Runtime, l: &mut Live, peer: u16, body: &[u8]) {
    let Some(Msg::Act(a)) = net::decode(body) else { return nonsense(l, &format!("peer {peer}"), body) };
    let camp = l.camp.as_mut().filter(|_| card_power().is_some());
    let (n, ok, text, did) = match camp.map(|c| c.answer(peer, &a, tick_ms())) {
        Some(x) => x,
        None => (a.n, false, "Coinfall does not run in the host's campaign now".to_string(), None),
    };
    net::send(Some(peer), &Msg::Confirm { n, ok, text: text.clone() });
    match did {
        Some((seat, coins)) => {
            info!("coinfall: slot {seat}, screen {}: {text}", a.screen);
            note_pick(&a, seat, &text);
            after_choice(rt, l, seat, coins);
            tell(l);
        }
        None => info!("coinfall: peer {peer}, screen {}: {} not done now: {text}", a.screen, a.act.name()),
    }
}

/// Host: every client gets what changed since it was last told. Nothing when nothing changed.
fn tell(l: &mut Live) {
    let roster = net::roster();
    l.told.retain(|p, _| roster.iter().any(|r| r.0 == *p));
    if roster.is_empty() {
        return;
    }
    let (camp, facts) = match (&l.camp, l.facts) {
        (Some(c), Some(f)) if card_power().is_some() => (c, f),
        _ => {
            let off = Msg::State(StateMsg { camp: String::new(), on: false, day: 0, now: Now::default(), show: false, threat: false, snap: Snapshot { players: 1, ..Snapshot::default() } });
            let body = net::encode(&off);
            for (peer, ..) in roster {
                if l.told.get(&peer).is_none_or(|t| t.0 != body) && net::send(Some(peer), &off) {
                    l.told.insert(peer, (body.clone(), vec![]));
                }
            }
            return;
        }
    };
    let state = Msg::State(StateMsg {
        camp: token(&camp.key, camp.reign_no),
        on: true,
        day: camp.last_dawn,
        now: Now { red_moon: facts.red_moon, night: facts.night, winter: facts.season == SEASON_WINTER, ..Now::default() },
        show: right_time(&facts),
        threat: crate::director::active(),
        snap: net::public(&camp.reign),
    });
    let sb = net::encode(&state);
    for (peer, slot, _) in roster {
        let Some(seat) = camp.seats.get(&slot).filter(|s| s.peer == peer) else { continue };
        let offer = Msg::Offer(OfferMsg { snap: net::screens_of(&camp.reign, slot), vote: camp.vote_view(slot), forced: l.forced, answers: seat.answers.clone() });
        let ob = net::encode(&offer);
        let t = l.told.entry(peer).or_default();
        if t.0 != sb && net::send(Some(peer), &state) {
            t.0 = sb.clone();
        }
        if t.1 != ob && net::send(Some(peer), &offer) {
            t.1 = ob;
        }
    }
}

/// Names a campaign's reign to the clients without telling its id.
fn token(key: &str, reign_no: i32) -> String {
    format!("{:016x}", crate::sidecar::fnv64(&format!("table {key} {reign_no}")))
}

/// Client: what the host says.
unsafe fn on_host(rt: &Runtime, l: &mut Live, body: &[u8]) {
    match net::decode(body) {
        Some(Msg::State(s)) => {
            l.mirror.state = Some(s);
            lay_table(l);
        }
        Some(Msg::Offer(o)) => {
            // ACTs from before a lost connection: the host knows which of them it did.
            let camp = l.mirror.state.as_ref().map(|s| s.camp.clone()).unwrap_or_default();
            for x in std::mem::take(&mut l.sent) {
                match x.cut.then(|| x.settled(&camp, &o.answers)) {
                    None => l.sent.push(x),
                    Some(true) => info!("coinfall: the choice sent before the connection was lost is settled"),
                    Some(false) => pay_back(rt, l, &x, "the connection was lost before the host got it"),
                }
            }
            l.mirror.offer = Some(o);
            lay_table(l);
        }
        Some(Msg::Confirm { n, ok, text }) => {
            let Some(i) = l.sent.iter().position(|x| x.msg.n == n) else { return };
            let x = l.sent.remove(i);
            if ok {
                l.answers.0 += 1;
                l.picks += (x.msg.act == Act::Pick) as u32;
                l.last_error = None;
                info!("coinfall: the host did it after {} ms: {text}", tick_ms().saturating_sub(x.at));
            } else {
                l.answers.1 += 1;
                pay_back(rt, l, &x, &text);
            }
        }
        Some(Msg::Pay(c)) => {
            game::put(rt, c.coins, c.gems);
        }
        Some(Msg::Ragged(v)) => ragged::from_host(v),
        Some(Msg::Mark(v)) => gold::from_host(v),
        Some(m @ (Msg::PayShown(_) | Msg::Pool(_) | Msg::Crew(_) | Msg::Hit { .. } | Msg::Levy { .. })) => crew::from_host(rt, m),
        _ => nonsense(l, "the host", body),
    }
}

/// Client: a choice the host did not do costs nothing.
unsafe fn pay_back(rt: &Runtime, l: &mut Live, x: &Sent, why: &str) {
    let c = x.msg.paid;
    warn!("coinfall: {} on screen {} not done: {why} (back: {})", x.msg.act.name(), x.msg.screen, cost_text(c));
    l.last_error = Some(why.to_string());
    if c != Cost::default() && game::put(rt, c.coins, c.gems) {
        l.answers.2 += 1;
    }
}

/// Client: the host's reign with our own screens on it.
fn lay_table(l: &mut Live) {
    l.mirror.reign = l.mirror.state.as_ref().filter(|s| s.on).map(|s| restore_reign(&net::joined(s, l.mirror.offer.as_ref())));
    NEXT_SWEEP.store(0, Ordering::Release);
}

/// The session's messages, every frame (an answer should not wait for the next poll).
unsafe fn hear(rt: &Runtime, l: &mut Live) {
    use crate::modnet::Role;
    let role = crate::modnet::role();
    if role != Role::Client && (l.mirror.state.is_some() || l.sent.iter().any(|x| !x.cut)) {
        l.mirror = Mirror::default();
        // The purse they were paid from stayed in the session. Back in it, the host tells.
        l.sent.iter_mut().for_each(|x| x.cut = true);
    }
    if role == Role::None {
        l.told.clear();
        return;
    }
    for (peer, body) in crate::modnet::take_reliable(ID) {
        match role {
            Role::Host => match net::decode(&body) {
                Some(Msg::Act(_)) | None => on_act(rt, l, peer, &body),
                Some(m) => match l.camp.as_ref().and_then(|c| c.seats.iter().find(|s| s.1.peer == peer).map(|s| *s.0)) {
                    Some(seat) => crew::from_client(rt, l, seat, m),
                    None => nonsense(l, &format!("peer {peer}"), &body),
                },
            },
            _ if peer == kmp_net::HOST_PEER => on_host(rt, l, &body),
            _ => {}
        }
    }
}

/// Takes the screen off and gives the monarch its keys back. The choice under way (selection and
/// mode) stays for the next time the same screen is shown.
unsafe fn close(rt: &Runtime, l: &mut Live) {
    l.open = false;
    input::take(None);
    ui::hide(rt);
}

/// Shows the waiting draft. The keys start deaf until they are all up, and the danger watch starts
/// from the world as it is now.
unsafe fn open(rt: &Runtime, l: &mut Live, why: &str) {
    l.open = true;
    l.closed = false;
    l.pad = input::Pad::default();
    l.guard = reopen::Guard::arm(reopen::greed_near(rt), game::purse(rt), crate::debug::local_monarch(rt).and_then(|m| crate::debug::call_bool(rt, m, "get_hasCrown")));
    l.next_look = tick_ms() + POLL_MS;
    info!("coinfall: draft shown ({why})");
}

/// Puts the draft away until the reopen control or the next dawn: the game goes on at once.
unsafe fn minimize(rt: &Runtime, l: &mut Live, why: &'static str) {
    info!("coinfall: draft minimized ({why})");
    *l.minimized.entry(why).or_default() += 1;
    l.last_minimize = Some(why.to_string());
    l.closed = true;
    l.away = false;
    close(rt, l);
}

/// Every frame while a screen is up: keys to choices, choices to the engine.
unsafe fn screen_tick(rt: &Runtime, l: &mut Live) {
    let now = tick_ms();
    let front = match table(l) {
        Some(t) => t.front().cloned(),
        None => return close(rt, l),
    };
    let Some(s) = front else {
        info!("coinfall: draft done");
        l.can_open = false;
        l.waiting = 0;
        return close(rt, l);
    };
    if l.screen != s.id {
        l.screen = s.id;
        l.sel = 0;
        l.mode = Mode::Choose;
        l.pad = input::Pad::default();
    }
    let purse = game::purse(rt);
    let crown = crate::debug::local_monarch(rt).and_then(|m| crate::debug::call_bool(rt, m, "get_hasCrown"));
    let Some(t) = table(l) else { return close(rt, l) };
    let busy = t.busy(s.id).is_some();
    let (v, choices) = view(&t, &s, l.mode, purse);
    // Danger: coins out of the purse and the crown off the head every frame, greed four times a second.
    let near = (now >= l.next_look).then(|| {
        l.next_look = now + POLL_MS;
        reopen::greed_near(rt)
    });
    if let Some(d) = l.guard.step(near, purse, crown) {
        return minimize(rt, l, d.name());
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
        input::Act::Close => minimize(rt, l, "sprint"),
        input::Act::Commit => {
            let Some(p) = choices.get(l.sel).copied().flatten().filter(|_| !busy) else { return };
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
    POWER.store(u64::MAX, Ordering::Release);
    if ACTING.swap(false, Ordering::AcqRel) {
        fields::restore_all(rt);
        stash::forget();
        crew::reset(rt);
    }
    l.facts = None;
    l.can_open = false;
    l.waiting = 0;
    if l.open {
        close(rt, l);
    }
}

/// Screens are for daylight.
fn right_time(f: &game::Facts) -> bool {
    !f.night && !f.red_moon && f.playing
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
    ragged::enter(key, &c.caps);
    gold::enter(key, c.reign_no, &c.marks);
    l.camp = Some(c);
    l.facts = None;
    l.closed = false;
    l.forced = false;
    l.can_open = false;
    l.screen = 0;
}

/// Client: our own campaign is not in play, the host's is. Our screens, our monarch's fields.
unsafe fn poll_client(rt: &Runtime, l: &mut Live) {
    if l.camp.take().is_some() {
        ragged::forget();
        gold::forget();
        stand_down(rt, l, "joining another player's game");
    }
    // The director plans on the host only.
    say_tie(None, false);
    if !settings().enabled {
        return stand_down(rt, l, "[coinfall] enabled = false");
    }
    let Some(st) = l.mirror.state.as_ref() else { return stand_down(rt, l, "co-op client: nothing heard from the host yet") };
    if !st.on {
        return stand_down(rt, l, "co-op client: the host's campaign does not play Coinfall");
    }
    let (day, show) = (st.day, st.show);
    let forced = l.mirror.offer.as_ref().is_some_and(|o| o.forced);
    let here = crate::coop::is_client(rt) && crate::coop::kingdom(rt).is_some() && crate::debug::local_monarch(rt).is_some();
    let seen = table(l).filter(|t| here && t.r.is_present(t.me)).map(|t| (t.waiting(), effects::tireless_at_home(t.r, t.me), t.me));
    let Some((waiting, tireless, me)) = seen else { return stand_down(rt, l, "co-op client: not at the host's table yet") };
    if !ACTING.swap(true, Ordering::AcqRel) {
        info!("coinfall: at the host's table as slot {me} (day {day})");
        NEXT_SWEEP.store(0, Ordering::Release);
    }
    l.why.clear();
    if l.day != day {
        l.day = day;
        l.closed = false;
    }
    if tireless && game::at_home(rt) {
        game::rest_steed(rt);
    }
    stage(rt, l, waiting, show || forced, forced);
}

/// Shows or puts away the draft, four times a second. `waiting` = screens waiting for this player.
unsafe fn stage(rt: &Runtime, l: &mut Live, waiting: usize, right_time: bool, forced: bool) {
    let playable = crate::overlay::not_playable_reason(rt).is_none() && input::fed(crate::debug::local_monarch(rt));
    l.playable = playable;
    l.waiting = waiting;
    l.can_open = waiting > 0 && playable && right_time;
    let s = settings();
    if l.closed && s.reopen_key.is_none() && reopen_pad(&s) == crate::counter::PadButton::None {
        // No reopen control: the old rule, the monarch leaves the borders and comes back.
        let home = game::at_home(rt);
        l.away |= !home;
        l.closed = !(l.away && home);
    }
    if l.open && !l.can_open {
        info!("coinfall: draft put away ({})", if waiting == 0 { "done" } else if !playable { "the monarch does not have the keys" } else { "dusk: it waits for the next dawn" });
        close(rt, l);
    } else if !l.open && l.can_open && !l.closed && (forced || (game::at_home(rt) && !ui::day_banner_up(rt))) {
        // Never thrown in front of a player with greed at hand: it waits for them to go.
        if !reopen::greed_near(rt) {
            open(rt, l, if forced { "test command" } else { "daylight, inside the borders" });
        }
    }
}

/// The reopen control, every frame while a draft could be shown: it brings the waiting draft back
/// anywhere in daylight (also one that never opened because the monarch was outside the borders),
/// or minimizes the open one.
unsafe fn reopen_tick(rt: &Runtime, l: &mut Live) {
    if !ACTING.load(Ordering::Acquire) || !(l.open || l.can_open) {
        return reopen::disarm();
    }
    let s = settings();
    let Some(src) = reopen::pressed(rt, s.reopen_key, s.reopen_pad) else { return };
    if l.open {
        minimize(rt, l, src);
    } else {
        open(rt, l, src);
    }
}

/// The reopen button that counts: none when it is the villager counter's.
fn reopen_pad(s: &Settings) -> crate::counter::PadButton {
    if s.reopen_pad == crate::counter::pad_button() {
        crate::counter::PadButton::None
    } else {
        s.reopen_pad
    }
}

/// The badge: screens waiting while the draft is minimized and could be brought back now.
unsafe fn badge_tick(rt: &Runtime, l: &Live) {
    let s = settings();
    let want = (ACTING.load(Ordering::Acquire) && !l.open && l.can_open && l.waiting > 0).then(|| ui::Badge { count: l.waiting, controls: reopen::controls_label(s.reopen_key, reopen_pad(&s)) });
    ui::badge(rt, want.as_ref());
}

unsafe fn poll(rt: &Runtime, l: &mut Live) {
    if crate::modnet::role() == crate::modnet::Role::Client {
        return poll_client(rt, l);
    }
    if !settings().enabled {
        say_tie(None, false);
        ragged::disband(rt);
        return stand_down(rt, l, "[coinfall] enabled = false");
    }
    let Some(cs) = crate::debug::campaign(rt).filter(|_| crate::coop::kingdom(rt).is_some()) else {
        *lock(&TIE) = None;
        l.camp = None;
        ragged::forget();
        gold::forget();
        return stand_down(rt, l, "not in a campaign");
    };
    if game::foreign_session(rt) {
        say_tie(None, false);
        return stand_down(rt, l, "the game's own online co-op: no Coinfall host there");
    }
    let Some(ident) = crate::sidecar::campaign_now(rt, cs) else {
        *lock(&TIE) = None;
        l.camp = None;
        ragged::forget();
        gold::forget();
        return stand_down(rt, l, "no campaign identity");
    };
    let Some(f) = game::facts(rt, cs) else { return };
    if l.camp.as_ref().is_none_or(|c| c.key != ident.key) {
        stand_down(rt, l, "campaign changed");
        enter(l, &ident.key, &f);
    }
    let Some(c) = l.camp.as_mut() else { return };
    say_tie(Some(&c.key), c.opted_in);
    if !c.opted_in {
        ragged::disband(rt);
        return stand_down(rt, l, "campaign not opted in");
    }
    if f.reign > c.reign_no {
        info!("coinfall: reign {} (was {}): the crown passed on, the writs went with the old monarch", f.reign, c.reign_no);
        // Written with the game's next save or the first dawn. Until then the file still holds
        // the old reign, and a load into the new one comes through here again.
        let old = std::mem::take(&mut c.caps);
        *c = Camp { opted_in: true, ..new_camp(&ident.key, f.reign) };
        ragged::new_reign(&old, &mut c.caps);
        gold::enter(&c.key, c.reign_no, &c.marks);
        l.screen = 0;
    }
    let roster = net::roster();
    let moved = c.sync_seats(&roster);
    ragged::table(c, &roster, f.land);
    for m in &moved {
        info!("coinfall: {m}");
    }
    if !ACTING.swap(true, Ordering::AcqRel) {
        l.since = tick_ms();
        info!("coinfall: active for campaign {} (day {}, land {}, {} writs in the pool)", c.key, f.day, f.land, pool().len());
    }
    l.why.clear();
    // The director opts in and answers at its own next poll. Its tier is the step of the drafts, so
    // the first one waits for it, but not for ever: a director that cannot run leaves the step as is.
    let tier = crate::director::active_tier().and_then(Step::from_index);
    c.reign.step = tier.unwrap_or(c.reign.step);
    let tier_known = tier.is_some() || !crate::mods::is_on(crate::mods::DIRECTOR) || tick_ms().saturating_sub(l.since) >= TIER_WAIT_MS;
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
            if crew::portal_fell(c, &f) {
                flush(c, "two-crown siege");
            }
        }
    }
    if let Some(w) = was.filter(|w| w.land == f.land) {
        if f.night && !w.night {
            economy::note_dusk(rt, &c.reign.present(), ME);
            pay(rt, c, &f, Event::Dusk);
            // The crew's vote ends with the day: the votes cast decide.
            if end_vote(rt, c, true) {
                flush(c, "dusk");
            }
        }
        if f.red_moon && !w.red_moon {
            c.blood_moon = true;
            pay(rt, c, &f, Event::RedMoonStart);
        }
        if f.season != w.season {
            match f.season {
                SEASON_AUTUMN => pay(rt, c, &f, Event::SeasonAutumn),
                SEASON_WINTER => {
                    pay(rt, c, &f, Event::SeasonWinter);
                    crew::event(rt, c, Event::SeasonWinter);
                }
                SEASON_SPRING => pay(rt, c, &f, Event::SeasonSpring),
                _ => {}
            }
        }
    }
    c.reign.world.season = season_of(f.season);
    trees(c, &f);
    harvests(c);
    stash::set_night(f.night, was.is_some_and(|w| w.land != f.land));
    stash::sync(&format!("{} {}", c.key, c.reign_no), &mut c.caps);
    stash::set_plan(effects::stash_plan(&c.reign, ME));
    if !f.night && f.playing && f.day > c.last_dawn && tier_known {
        c.reign.world.statues = game::statues(rt);
        // Pass 2 V1: a landing (not the first island's) and the morning after a blood moon.
        let (landing, moon) = (f.land != c.land && c.land >= 0, c.blood_moon);
        if let Some(why) = dawn(c, &f) {
            info!("coinfall: day {} on land {} (island {}): draft opened ({why}): {}", f.day, f.land, c.reign.island(), screens_text(&c.reign));
        }
        if landing {
            pay(rt, c, &f, Event::Land);
            crew::event(rt, c, Event::Land);
        }
        if moon {
            pay(rt, c, &f, Event::RedMoonClear);
        }
        pay(rt, c, &f, Event::DayStart);
        ragged::dawn(rt, c);
        l.closed = false;
        flush(c, "dawn");
    }
    // The clock of a vote, and a vote only a player who left was still holding up.
    if end_vote(rt, c, false) || !moved.is_empty() {
        flush(c, "the table changed");
        NEXT_SWEEP.store(0, Ordering::Release);
    }
    POWER.store(c.reign.p_card().to_bits(), Ordering::Release);
    if effects::tireless_at_home(&c.reign, ME) && game::at_home(rt) {
        game::rest_steed(rt);
    }
    l.forced &= !c.reign.screens().is_empty();
    let waiting = table(l).map_or(0, |t| t.waiting());
    stage(rt, l, waiting, l.forced || right_time(&f), l.forced);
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
    hear(rt, l);
    if now >= NEXT_POLL.load(Ordering::Acquire) {
        NEXT_POLL.store(now + POLL_MS, Ordering::Release);
        poll(rt, l);
        if crate::modnet::role() == crate::modnet::Role::Host {
            tell(l);
        }
    }
    if l.open {
        screen_tick(rt, l);
    }
    economy::tick(rt);
    stash::tick(rt);
    reopen_tick(rt, l);
    badge_tick(rt, l);
    if ACTING.load(Ordering::Acquire) || l.mirror.reign.is_some() {
        crew::tick(rt, l);
    }
    ragged::tick(rt, l.camp.as_mut(), l.facts, ACTING.load(Ordering::Acquire));
    if ACTING.load(Ordering::Acquire) && !fields::step(rt) && now >= NEXT_SWEEP.load(Ordering::Acquire) {
        NEXT_SWEEP.store(now + SWEEP_MS, Ordering::Release);
        if let (Some(c), Some(f)) = (&l.camp, l.facts) {
            fields::begin(effects::field_plans(&c.reign, ME, crew::flags(Now { red_moon: f.red_moon, night: f.night, winter: f.season == SEASON_WINTER, ..Now::default() })));
        } else if let (Some(t), Some(st)) = (table(l), &l.mirror.state) {
            stash::set_plan(effects::stash_plan(t.r, t.me));
            stash::set_night(st.now.night, false);
            fields::begin(effects::owner_plans(t.r, t.me, crew::flags(st.now)));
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
        if let Err(e) = economy::install(rt) {
            warn!("coinfall: tree writs pay nothing in this build: {e}");
        }
        if let Err(e) = stash::install(rt) {
            warn!("coinfall: the stash and the hit ledger are off in this build: {e}");
        }
        if let Err(e) = crew::install(rt) {
            warn!("coinfall: Rook Post's load is off in this build: {e}");
        }
        if let Err(e) = ragged::install(rt) {
            warn!("coinfall: Ragged Riders, Poorhouse and Hand-Me-Downs are incomplete in this build: {e}");
        }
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
            Command { name: "coinfall", main_thread: true, handler: cmd_state, help: "{set?:{opt_in?, enabled?, opt_in_new?}, fields?}: Coinfall state (on a co-op client: the host's table): campaign, hand with seals, Banner counts, card power, open screens and what is shown, drafts owed, input, payouts; fields: true adds every game field changed (vanilla and set values)" },
            Command { name: "draft", main_thread: true, handler: cmd_draft, help: "{writs?: [ids], slot?, crew?}: opens a draft now and shows it at any hour, on every player's screen; writs = put these on the front screen instead of the drawn ones (or on the screen of the player in slot, or on the crew's)" },
            Command { name: "act", main_thread: true, handler: cmd_act, help: "{do: pick|reroll|banish|gamble|skip, k?}: a choice on this player's front screen without the keys (costs are charged; on a crew screen in co-op pick and skip are votes; a client's goes to the host, see table.answers)" },
            Command { name: "grant", main_thread: true, handler: cmd_grant, help: "{writ, seals?, slot?}: adds seals of a writ to the monarch in slot (default: this one) or the kingdom" },
            Command { name: "press", main_thread: false, handler: cmd_press, help: "{dir?: -1|0|1, pay?, sprint?, ms?, reopen?, signal?, any_focus?}: test only: keys held where Player.Update hands the monarch its input, while a draft is open or the steed is led (Lead Rein: a held direction takes the reins back); reopen = the reopen key/button reads as held for 150 ms through the same edge and focus/play/Mods screen checks as a real press; signal = the crew signal key reads as pressed once through the same checks (cooldown, draft, Mods screen, play), the steed rears and the host resolves it (any_focus: all but the focus check)" },
            Command { name: "fish", main_thread: true, handler: cmd_fish, help: "{slot?, row?, missing?, u?}: the water (Royal Angler): lines out, and per player the fish left, pulls made, pulls in a row and the next pull's number; test only, on the host: sets a player's row, missing fish, or the number of its next pull (u, 0 to 1: under 0.05 is the lost purse)" },
            Command { name: "mark", main_thread: true, handler: cmd_mark, help: "{kind?: map|tree|none, x?, slot?, stage?}: the things Coinfall cards put in the world (Torn Map's flag, marks and pits, penny trees): the host's list, and what this player may know; test only, on the host: map lays today's map with its flag at x (default 10 u right of this monarch), tree plants the tree of the player in slot there (stage 0 to 4 = dawns seen, 6 = a stump), none takes everything away" },
            Command { name: "vagrants", main_thread: true, handler: vagrants::cmd, help: "{op?: put|take|landfall, x? | dx?, n?, settler?, home?}: every vagrant with its camp and settler flags; test only, on the host: put spawns n at x (settler = waits at the castle, home = runs to the nearest camp), take despawns the n nearest to x, landfall brings every rider aboard ashore as after a crossing" },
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
        .with("owner", kmp_coinfall::snapshot::owner_name(s.owner))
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
                let c = l.camp.as_mut().ok_or("no campaign of this game seen yet (a co-op client has none; wait a second after the campaign starts)")?;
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
    let mut j = Json::obj().with("active", ACTING.load(Ordering::Acquire)).with("role", format!("{:?}", crate::modnet::role()).to_lowercase()).with("card_power", card_power()).with("settings", settings().json()).with("pool", pool().len());
    with_live(|l| {
        j.set("why_inactive", Some(l.why.clone()).filter(|w| !w.is_empty()));
        if let Some(c) = &l.camp {
            j.set(
                "campaign",
                Json::obj()
                    .with("key", c.key.clone())
                    .with("opted_in", c.opted_in)
                    .with("reign", c.reign_no)
                    .with("land", c.land)
                    .with("island", c.reign.island())
                    .with("last_dawn", c.last_dawn)
                    .with("dry_dawns", c.dry_dawns)
                    .with("owed", c.owed.iter().map(|s| Json::from(s.as_str())).collect::<Vec<_>>())
                    .with("step", c.reign.step.name())
                    .with("turn", c.turn)
                    .with("seats", c.seats.iter().map(|(k, s)| Json::obj().with("slot", *k).with("name", s.name.clone()).with("peer", s.peer)).collect::<Vec<_>>())
                    .with("away", c.bench.iter().map(|b| Json::obj().with("name", b.name.clone()).with("writs", b.save.held.len()).with("screens", b.save.screens.len())).collect::<Vec<_>>())
                    .with("sidecar", crate::sidecar::path(ID, &c.key).map(|p| p.display().to_string()).ok()),
            );
        }
        if let Some(t) = table(l) {
            let r = t.r;
            let hold = |o: Owner, v: &[usize]| Json::Obj(v.iter().map(|x| (r.card(*x).id.clone(), Json::from(r.seals(o, *x)))).collect());
            let mut b = Json::obj();
            for x in kmp_coinfall::card::Banner::ALL {
                b.set(x.name(), Json::obj().with("writs", r.player_count(t.me, *x)).with("ranks", effects::ranks(r, t.me, *x)));
            }
            j.set("slot", t.me);
            j.set("personal", hold(Owner::Player(t.me), r.hand(t.me)));
            j.set("hands", Json::Obj(r.present().into_iter().map(|p| (p.to_string(), hold(Owner::Player(p), r.hand(p)))).collect()));
            j.set("kingdom", hold(Owner::Crew, r.kingdom()));
            j.set("parked", r.parked().iter().map(|h| Json::from(h.id.as_str())).collect::<Vec<_>>());
            j.set("banners", b);
            j.set("edge_ranks", effects::edge_ranks(r, t.me));
            j.set("screens", r.screens().iter().map(|s| screen_json(r, s)).collect::<Vec<_>>());
            j.set("front", t.front().map(|s| s.id));
            j.set(
                "vote",
                t.vote.as_ref().map(|v| {
                    let per = Json::Obj(v.votes.iter().map(|(k, n)| (k.clone(), Json::from(*n))).collect());
                    Json::obj().with("screen", v.screen).with("ties", v.holder).with("voted", v.voted).with("cast", v.cast).with("of", v.of).with("votes", per)
                }),
            );
        }
        j.set("table", Json::obj().with("sent", l.sent.len()).with("answers", Json::obj().with("done", l.answers.0).with("refused", l.answers.1).with("paid_back", l.answers.2)).with("ignored", l.ignored).with("told", l.told.len()));
        j.set("not_playable", unsafe { crate::overlay::not_playable_reason(&sh.rt) });
        let minimized = Json::Obj(l.minimized.iter().map(|(k, n)| (k.to_string(), Json::from(*n))).collect());
        j.set("draft", ui::state_json().with("open", l.open).with("put_aside", l.closed).with("can_open", l.can_open).with("waiting", l.waiting).with("minimized", minimized).with("last_minimize", l.last_minimize.clone()).with("badge", ui::badge_json()).with("playable", l.playable).with("mode", format!("{:?}", l.mode)).with("sel", l.sel).with("picks", l.picks).with("last_error", l.last_error.clone()));
    });
    j.set("input", input::json());
    let s = settings();
    j.set("reopen", reopen::json(s.reopen_key, reopen_pad(&s)));
    j.set("paid", Json::obj().with("coins", game::C_COINS.load(Ordering::Relaxed)).with("gems", game::C_GEMS.load(Ordering::Relaxed)));
    j.set("economy", economy::state());
    j.set("stash", stash::state());
    j.set("crew", crew::state());
    j.set("ragged", ragged::state());
    j.set("gold", gold::state());
    j.set("signal", Json::obj().with("key", reopen::key_name(crew::key_of(&s))).with("pad", crew::pad_of(&s).name()));
    j.set("granary", with_live(|l| l.camp.as_ref().and_then(|c| c.caps.get(GRANARY).map(|e| e.1))));
    if req.bool("fields") == Some(true) {
        j.set("fields", fields::json(&sh.rt));
    }
    j
}

/// Runs `f` on the live state where Coinfall acts.
fn on_active(f: impl FnOnce(&Runtime, &mut Live) -> Result<Json, String>) -> Json {
    let Some(sh) = crate::shared() else { return fail("failed", "runtime not up") };
    if !ACTING.load(Ordering::Acquire) {
        return fail("not_supported", with_live(|l| format!("Coinfall is not active: {}", l.why)));
    }
    match with_live(|l| f(&sh.rt, l)) {
        Ok(j) => j,
        Err(e) => fail("not_supported", e),
    }
}

const HOST_ONLY: &str = "only the host (or a solo game) changes the table";

/// The seat a test command names (default: this player's), if someone sits there.
fn seat_arg(req: &Json, r: &Reign) -> Result<usize, String> {
    let p = req.num("slot").unwrap_or(ME as f64).max(0.0) as usize;
    if r.is_present(p) {
        Ok(p)
    } else {
        Err(format!("nobody at slot {p} (here: {:?})", r.present()))
    }
}

fn cmd_draft(req: &Json) -> Json {
    let want: Vec<String> = match req.get("writs") {
        Some(Json::Arr(a)) => a.iter().filter_map(|x| if let Json::Str(s) = x { Some(s.clone()) } else { None }).collect(),
        _ => vec![],
    };
    on_active(|_, l| {
        let c = l.camp.as_mut().ok_or(HOST_ONLY)?;
        if c.reign.island() == 0 {
            return Err("no island yet: the first dawn opens it".into());
        }
        let crew = req.bool("crew") == Some(true);
        let seat = seat_arg(req, &c.reign)?;
        let named = crew || req.num("slot").is_some();
        let target = |r: &Reign| r.screens().iter().position(|s| if crew { s.owner == Owner::Crew } else { !named || s.owner == Owner::Player(seat) });
        if target(&c.reign).is_none() {
            c.reign.open_draft();
        }
        if !want.is_empty() {
            if let Some(w) = want.iter().find(|w| c.reign.index_of(w).is_none()) {
                return Err(format!("{w} is not in the pool here"));
            }
            let i = target(&c.reign).ok_or("no such screen")?;
            let mut s = c.reign.snapshot();
            s.screens[i].offers = want.into_iter().map(|w| (w, kmp_coinfall::engine::SlotKind::Pulled)).collect();
            let world = c.reign.world.clone();
            c.reign = restore_reign(&s);
            c.reign.world = world;
            c.reserve_benched();
        }
        c.follow_vote();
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
        let c = l.camp.as_mut().ok_or(HOST_ONLY)?;
        let seat = seat_arg(req, &c.reign)?;
        let ix = c.reign.index_of(&id).ok_or(format!("{id} is not in the pool here"))?;
        let mut have = None;
        for _ in 0..n {
            match c.reign.grant(Owner::Player(seat), ix) {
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

fn cmd_fish(req: &Json) -> Json {
    on_active(|_, l| {
        let c = l.camp.as_mut().ok_or(HOST_ONLY)?;
        let seat = seat_arg(req, &c.reign)?;
        Ok(crew::fish(c, req, seat))
    })
}

fn cmd_mark(req: &Json) -> Json {
    on_active(|rt, l| {
        let c = l.camp.as_ref().ok_or(HOST_ONLY)?;
        let seat = seat_arg(req, &c.reign)?;
        let f = l.facts.ok_or("no clock yet")?;
        unsafe { gold::cmd(rt, c, &f, seat, req) }
    })
}

fn cmd_press(req: &Json) -> Json {
    if req.bool("signal") == Some(true) {
        crew::fake(150, req.bool("any_focus") == Some(true));
        return Json::obj().with("ms", 150).with("signal", true);
    }
    if req.bool("reopen") == Some(true) {
        reopen::fake(150, req.bool("any_focus") == Some(true));
        return Json::obj().with("ms", 150).with("reopen", true);
    }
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
        fn table(r: &Reign, threat: bool) -> Table<'_> {
            Table { r, me: ME, vote: None, threat, sent: &[] }
        }
        let (v, ch) = view(&table(&c.reign, false), &s, Mode::Choose, (0, 0));
        assert_eq!(v.cards.len(), 3);
        assert_eq!(&ch[..4], &[Some(Pick::Card(0)), Some(Pick::Card(1)), Some(Pick::Card(2)), Some(Pick::Reroll)]);
        assert_eq!(&ch[4..], &[None, None, Some(Pick::Skip)], "no gem: no gamble, no banish");
        assert!(v.cards.iter().all(|c| !c.foot.contains("Tithe")), "no tithe without the director");
        c.reign.reroll(s.id, 0).unwrap();
        let s = c.reign.screens()[0].clone();
        let (v, ch) = view(&table(&c.reign, true), &s, Mode::Choose, (1, 1));
        assert_eq!(v.actions[0], ("Reroll (2 coins)".to_string(), false));
        assert_eq!(cost_text(Cost { coins: 1, gems: 0 }), "1 coin");
        assert_eq!(ch[4], Some(Pick::Gamble));
        assert!(v.cards.iter().all(|c| c.foot.contains("Tithe")));
        let (v, ch) = view(&table(&c.reign, true), &s, Mode::Reroll, (9, 9));
        assert_eq!((v.actions.len(), ch.last().copied().flatten()), (1, Some(Pick::Back)));
    }

    #[test]
    fn config_keys() {
        use crate::config::Value;
        let mut s = Settings::default();
        assert!(s.apply("coinfall.opt_in_new", &Value::Bool(true)) && s.opt_in_new);
        // `step` is in older kmp.toml files: read without a warning, and it sets nothing.
        assert!(s.apply("coinfall.step", &Value::Int(3)) && !s.apply("step", &Value::Int(3)) && !s.apply("coinfall.nope", &Value::Bool(true)));
        let (map, errs) = crate::config::parse(DEFAULT_TEXT);
        assert!(errs.is_empty());
        for (k, v) in &map {
            assert!(Settings::is_key(k) && s.apply(k, v), "{k}");
        }
        assert_eq!(s, Settings::default());
    }

    #[test]
    fn the_reopen_controls_are_e_and_r3_unless_kmp_toml_says_otherwise() {
        use crate::config::Value;
        use crate::counter::PadButton;
        let mut s = Settings::default();
        assert_eq!((s.reopen_key, s.reopen_pad), (Some(0x45), PadButton::R3));
        assert!(s.apply("coinfall.reopen_key", &Value::Str("q".into())) && s.reopen_key == Some(0x51));
        assert!(s.apply("coinfall.reopen_key", &Value::Str("none".into())) && s.reopen_key.is_none());
        assert!(!s.apply("coinfall.reopen_key", &Value::Str("s".into())), "the game's pay key");
        assert!(!s.apply("coinfall.reopen_key", &Value::Bool(true)));
        assert!(s.apply("coinfall.reopen_pad", &Value::Str("L3".into())) && s.reopen_pad == PadButton::L3);
        assert!(s.apply("coinfall.reopen_pad", &Value::Str("none".into())) && s.reopen_pad == PadButton::None);
        assert!(!s.apply("coinfall.reopen_pad", &Value::Str("a".into())));
        assert_eq!(s.reopen_key, None, "a refused value changes nothing");
    }

    /// The badge counts what the screen would show, one after the other: our own screens, then the
    /// crew's until we voted on it.
    #[test]
    fn the_badge_counts_the_screens_waiting_for_this_player() {
        let mut c = crew_of_three();
        let t = |c: &Camp, me: usize| Table { r: &c.reign, me, vote: c.vote_view(me), threat: false, sent: &[] }.waiting();
        assert_eq!((t(&c, 0), t(&c, 1), t(&c, 2)), (2, 2, 2), "own screen and the crew's");
        assert!(c.answer(2, &act(&c, 1, Owner::Crew, Act::Pick, 0, 1), 5).1);
        assert_eq!((t(&c, 0), t(&c, 1)), (2, 1), "Ann voted");
        assert!(c.answer(2, &act(&c, 2, ANN, Act::Pick, 0, 0), 5).1);
        assert_eq!(t(&c, 1), 0);
        let me = Table { r: &c.reign, me: 1, vote: c.vote_view(1), threat: false, sent: &[] };
        assert_eq!(me.front().map(|s| s.id), None);
        // A client's own choice on its way to the host takes the screen off at once.
        let own = screen_for(&c, BO);
        let sent = [Sent { camp: String::new(), msg: ActMsg { n: 1, screen: own.id, act: Act::Pick, writ: None, paid: Cost::default() }, at: 0, cut: false }];
        let bo = Table { r: &c.reign, me: 2, vote: c.vote_view(2), threat: false, sent: &sent };
        assert_eq!(bo.waiting(), 1);
        assert_eq!(bo.front().map(|s| s.owner), Some(Owner::Crew));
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
        for now in [Now { red_moon: true, night: true, winter: false, ..Now::default() }, Now::default()] {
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

    /// The director waits for Coinfall's word on this very campaign.
    #[test]
    fn the_tie_is_per_campaign() {
        assert_eq!(tie_of(&None, "k1"), Tie::Unknown);
        assert_eq!(tie_of(&Some((Some("k1".into()), true)), "k1"), Tie::On);
        assert_eq!(tie_of(&Some((Some("k1".into()), false)), "k1"), Tie::Off);
        assert_eq!(tie_of(&Some((Some("k1".into()), true)), "k2"), Tie::Unknown, "a campaign it has not read");
        assert_eq!(tie_of(&Some((None, false)), "k2"), Tie::Off, "turned off, or not our session");
    }

    // ------------------------------------------------------------ co-op

    /// Peers 2, 3, 4 at slots 1, 2, 3.
    fn who(v: &[(u16, usize, &str)]) -> Vec<(u16, usize, String)> {
        v.iter().map(|(p, s, n)| (*p, *s, n.to_string())).collect()
    }
    fn crew_of_three() -> Camp {
        let mut c = new_camp("kcoop", 1);
        c.opted_in = true;
        c.sync_seats(&who(&[(2, 1, "ann"), (3, 2, "bo")]));
        assert!(dawn(&mut c, &facts(1)).is_some());
        c.follow_vote();
        c
    }
    fn screen_for(c: &Camp, o: Owner) -> Screen {
        c.reign.screens().iter().find(|s| s.owner == o).cloned().expect("screen")
    }
    fn act(c: &Camp, n: u32, o: Owner, act: Act, k: usize, coins: u32) -> ActMsg {
        let s = screen_for(c, o);
        let writ = (!matches!(act, Act::Skip | Act::Gamble)).then(|| c.reign.card(s.offers[k].card).id.clone());
        ActMsg { n, screen: s.id, act, writ, paid: Cost { coins, gems: 0 } }
    }
    const ANN: Owner = Owner::Player(1);
    const BO: Owner = Owner::Player(2);

    #[test]
    fn a_client_picks_on_its_own_screen_only_and_pays_the_right_price() {
        let mut c = crew_of_three();
        assert_eq!(c.reign.screens().len(), 4, "three personal screens and the crew's");
        // Somebody else's screen, a made-up screen, a stranger.
        let a = act(&c, 10, BO, Act::Pick, 0, 0);
        let before = c.reign.snapshot();
        assert!(!c.answer(2, &a, 0).1);
        assert!(!c.answer(2, &ActMsg { n: 11, screen: 999, ..a.clone() }, 0).1);
        assert_eq!(c.answer(9, &a, 0).2, "you are not at the host's table yet");
        // A pick is free, so a paid one is a mistake: refused, and the client takes its coins back.
        assert!(!c.answer(2, &act(&c, 12, ANN, Act::Pick, 0, 3), 0).1);
        // The free reroll, then one for which a client says it paid less than the price.
        let before2 = c.reign.snapshot();
        assert_eq!(before, before2, "refusals change nothing");
        assert!(c.answer(2, &act(&c, 13, ANN, Act::Reroll, 0, 0), 0).1);
        let after = c.reign.snapshot();
        for bad in [0, 1, 3] {
            assert!(!c.answer(2, &act(&c, 14 + bad, ANN, Act::Reroll, 1, bad), 0).1, "{bad} coins");
        }
        assert_eq!(c.reign.snapshot(), after);
        assert!(c.answer(2, &act(&c, 20, ANN, Act::Reroll, 1, 2), 0).1);
        // The pick, and the same message once more: one writ, the same answer.
        let a = act(&c, 21, ANN, Act::Pick, 2, 0);
        let (_, ok, _, did) = c.answer(2, &a, 0);
        assert_eq!((ok, did), (true, Some((1, 0))));
        assert_eq!((c.reign.hand(1).len(), c.reign.hand(0).len(), c.reign.hand(2).len()), (1, 0, 0));
        let (n, ok, _, did) = c.answer(2, &a, 0);
        assert_eq!((n, ok, did, c.reign.hand(1).len()), (21, true, None, 1));
        // A writ that left the screen is not swapped for what stands there now.
        let gone = ActMsg { n: 5, writ: Some("no_such_writ".into()), ..act(&c, 5, BO, Act::Pick, 0, 0) };
        assert!(!c.answer(3, &gone, 0).1);
        // A skip pays coins, to be dropped at that player's feet.
        assert_eq!(c.answer(3, &act(&c, 6, BO, Act::Skip, 0, 0), 0).3, Some((2, c.reign.step.skip_coins())));
    }

    #[test]
    fn the_crew_votes_and_the_turn_moves_on() {
        let mut c = crew_of_three();
        let crew = screen_for(&c, Owner::Crew);
        let id = |k: usize| c.reign.card(crew.offers[k].card).id.clone();
        let (w0, w2) = (id(0), id(2));
        // Slot 0 breaks this tie: only they may change the screen, and only before a vote is in.
        assert_eq!(c.vote_view(1).map(|v| (v.holder, v.voted, v.cast, v.of)), Some((Some(0), false, 0, 3)));
        assert!(!c.answer(2, &act(&c, 1, Owner::Crew, Act::Reroll, 1, 0), 0).1);
        assert!(c.perform(0, &act(&c, 0, Owner::Crew, Act::Reroll, 1, 0), 0).is_ok());
        // Ann votes with a coin; she may not vote twice, and slot 0 may not reroll now.
        assert!(c.answer(2, &act(&c, 2, Owner::Crew, Act::Pick, 2, 1), 5).1);
        assert!(!c.answer(2, &act(&c, 3, Owner::Crew, Act::Skip, 0, 1), 5).1);
        assert!(c.perform(0, &act(&c, 0, Owner::Crew, Act::Reroll, 1, 0), 0).is_err());
        assert!(c.settle_vote(6, false).is_none() && c.reign.kingdom().is_empty(), "two have not voted");
        let v = c.vote_view(1).unwrap();
        assert_eq!((v.voted, v.cast, v.votes.get(&w2)), (true, 1, Some(&1)));
        // Slot 0 votes otherwise and Bo, with an empty purse, skips: a tie of three goes to slot 0.
        assert!(c.perform(0, &act(&c, 0, Owner::Crew, Act::Pick, 0, 1), 7).is_ok());
        assert!(c.settle_vote(7, false).is_none());
        assert!(c.answer(3, &act(&c, 4, Owner::Crew, Act::Skip, 0, 0), 8).1);
        let d = c.settle_vote(8, false).expect("over");
        assert!(d.text.contains(&w0), "{d:?}");
        assert_eq!((c.reign.kingdom().len(), c.turn), (1, 1), "the kingdom got it once; slot 1 is next");
        assert!(c.vote.is_none() && c.settle_vote(9, true).is_none());
    }

    #[test]
    fn a_silent_player_holds_up_neither_the_vote_nor_the_next_draft() {
        let mut c = crew_of_three();
        assert!(c.answer(2, &act(&c, 1, Owner::Crew, Act::Pick, 1, 1), 1000).1);
        assert!(c.settle_vote(1000 + vote::WAIT_MS - 1, false).is_none());
        assert!(c.settle_vote(1000 + vote::WAIT_MS, false).is_some());
        // Slots 0 and 2 never touch their personal screens; Ann does: the next dawn drafts.
        assert!(c.answer(2, &act(&c, 2, ANN, Act::Pick, 0, 0), 0).1);
        c.blood_moon = true;
        assert!(dawn(&mut c, &facts(2)).is_some());
        let n = |c: &Camp, o| c.reign.screens().iter().filter(|s| s.owner == o).count();
        assert_eq!((n(&c, OWN), n(&c, ANN), n(&c, BO)), (2, 1, 2), "no pick is lost");
        // Nobody votes: dusk takes the first card.
        assert!(c.settle_vote(u64::MAX, false).is_none());
        assert!(c.settle_vote(0, true).unwrap().text.contains("nobody voted"));
        // The last one to vote leaves: the vote ends with those who did.
        c.blood_moon = true;
        for p in [2, 3] {
            let o = Owner::Player(p as usize - 1);
            while n(&c, o) > 0 {
                let m = c.seats[&(p as usize - 1)].answers.last().map_or(1, |l| l.0 + 1);
                assert!(c.answer(p, &act(&c, m, o, Act::Pick, 0, 0), 0).1);
            }
        }
        assert!(dawn(&mut c, &facts(3)).is_some());
        c.follow_vote();
        assert!(c.answer(2, &act(&c, 90, Owner::Crew, Act::Pick, 0, 1), 0).1);
        assert!(c.perform(0, &act(&c, 0, Owner::Crew, Act::Pick, 0, 1), 0).is_ok());
        assert!(c.settle_vote(0, false).is_none());
        c.sync_seats(&who(&[(2, 1, "ann")]));
        assert!(c.settle_vote(0, false).is_some());
        // The only one who voted leaves: no vote is left, so no clock runs on it and nothing is taken.
        c.sync_seats(&who(&[(2, 1, "ann"), (5, 3, "cy")]));
        c.reign.open_draft();
        c.follow_vote();
        let writs = c.reign.kingdom().to_vec();
        assert!(c.answer(5, &act(&c, 1, Owner::Crew, Act::Pick, 0, 1), 0).1);
        c.sync_seats(&who(&[(2, 1, "ann")]));
        assert!(c.settle_vote(vote::WAIT_MS * 3, false).is_none());
        assert_eq!(c.vote_view(ME).map(|v| (v.cast, v.of)), Some((0, 2)));
        assert_eq!(c.reign.kingdom(), writs);
        // Alone again: the crew screen is the host's own pick, free and without a vote.
        c.sync_seats(&[]);
        c.blood_moon = true;
        skip_all(&mut c);
        assert!(dawn(&mut c, &facts(4)).is_some());
        c.follow_vote();
        assert!(c.vote_view(ME).is_none());
        assert!(c.perform(ME, &act(&c, 0, Owner::Crew, Act::Pick, 0, 0), 0).unwrap().text.starts_with("took"));
    }

    /// Hands follow the player, not the slot.
    #[test]
    fn whose_hand_it_is() {
        let mut c = crew_of_three();
        assert!(c.answer(2, &act(&c, 7, ANN, Act::Pick, 0, 0), 0).1);
        assert!(c.answer(3, &act(&c, 7, BO, Act::Pick, 1, 0), 0).1);
        let (ann, bo) = (c.reign.hand(1).to_vec(), c.reign.hand(2).to_vec());
        c.sync_seats(&[]);
        assert_eq!((c.bench.len(), c.reign.players()), (2, 1));
        // Bo is back first and takes slot 1, a stranger slot 2: nobody gets Ann's hand.
        c.sync_seats(&who(&[(4, 1, "bo"), (5, 2, "cy")]));
        assert_eq!((c.reign.hand(1), c.reign.hand(2).len()), (&bo[..], 0));
        assert_eq!(c.seats[&1].answers, [(7, true)], "and the host still knows his last choice");
        // Slot 2 changes hands between two polls.
        c.sync_seats(&who(&[(4, 1, "bo"), (6, 2, "ann")]));
        assert_eq!((c.reign.hand(2), c.seats[&2].peer), (&ann[..], 6));
        // A second "ann" while the first is here: nothing, also after the first one left and came
        // back, and an unnamed peer is nobody.
        c.sync_seats(&who(&[(4, 1, "bo"), (6, 2, "ann"), (7, 3, "ann"), (8, 4, "kmp")]));
        assert!(c.reign.hand(3).is_empty() && c.reign.hand(4).is_empty());
        let x = c.reign.index_of("long_stride").unwrap();
        c.reign.grant(Owner::Player(4), x);
        c.sync_seats(&who(&[(4, 1, "bo")]));
        c.sync_seats(&who(&[(4, 1, "bo"), (9, 2, "kmp"), (10, 3, "ann")]));
        assert_eq!((c.reign.hand(2).len(), c.reign.hand(3)), (0, &ann[..]));
        // Both namesakes left something: whoever is back first gets the full hand, every time.
        c.seats.get_mut(&3).unwrap().answers.push((9, true));
        c.bench.insert(0, Bench { name: "ann".into(), save: PlayerSave::default(), answers: vec![(1, true)] });
        for peer in 20..23 {
            c.sync_seats(&[]);
            c.sync_seats(&who(&[(peer, 1, "ann")]));
            assert_eq!(c.reign.hand(1), &ann[..], "visit {peer}");
        }
    }

    /// Solo, then a session, then solo again on one sidecar; the file never needs a goodbye.
    #[test]
    fn one_sidecar_for_solo_and_session() {
        let reload = |c: &Camp| {
            let mut d = new_camp("kcoop", 1);
            assert!(save::camp_from(&Json::parse(&save::camp_json(c).dump()).unwrap(), &mut d));
            d
        };
        let mut c = new_camp("kcoop", 1);
        c.opted_in = true;
        dawn(&mut c, &facts(1));
        c.perform(ME, &act(&c, 0, OWN, Act::Pick, 0, 0), 0).unwrap();
        let solo = (c.reign.hand(0).to_vec(), save::camp_json(&c).dump());
        // The session.
        c.sync_seats(&who(&[(2, 1, "ann"), (3, 2, "bo")]));
        let x = c.reign.index_of("long_stride").unwrap();
        c.reign.grant(ANN, x).unwrap();
        c.turn = 2;
        // The host stops dead in the middle of it: the file has everyone's writs.
        let mut d = reload(&c);
        assert_eq!((d.reign.players(), d.reign.seats(), d.reign.hand(0), d.turn), (1, 1, &solo.0[..], 2));
        assert_eq!(d.bench.iter().map(|b| (b.name.as_str(), b.save.held.len())).collect::<Vec<_>>(), [("ann", 1)], "bo has nothing to keep");
        assert!(d.reign.held(x), "ann's writ is still taken");
        // She joins the reloaded campaign at another slot.
        d.sync_seats(&who(&[(2, 3, "ann")]));
        assert_eq!((d.reign.hand(3), d.reign.seals(Owner::Player(3), x)), (&[x][..], 1));
        // Back to solo: the host's own state is what it was.
        c.sync_seats(&[]);
        assert_eq!(c.reign.hand(0), &solo.0[..]);
        c.bench.clear();
        c.turn = 0;
        c.reign.trim_seats();
        assert_eq!(save::camp_json(&c).dump(), solo.1);
        // A file from before co-op has nobody away.
        let mut j = Json::parse(&solo.1).unwrap();
        if let Json::Obj(kv) = &mut j {
            kv.retain(|(k, _)| k != "away" && k != "turn");
        }
        let mut old = new_camp("kcoop", 1);
        assert!(save::camp_from(&j, &mut old) && old.bench.is_empty());
        assert_eq!(old.reign.hand(0), &solo.0[..]);
    }

    /// A lost crown: the next reign has nothing in any seat, nor waiting for anyone away.
    #[test]
    fn a_new_reign_starts_empty_for_everyone() {
        let mut c = crew_of_three();
        assert!(c.answer(2, &act(&c, 1, ANN, Act::Pick, 0, 0), 0).1);
        assert!(c.answer(3, &act(&c, 1, BO, Act::Pick, 0, 0), 0).1);
        c.sync_seats(&who(&[(2, 1, "ann")]));
        let mut c = Camp { opted_in: true, ..new_camp("kcoop", 2) };
        c.sync_seats(&who(&[(2, 1, "ann"), (4, 2, "bo")]));
        assert!(c.reign.present().into_iter().all(|p| c.reign.hand(p).is_empty()) && c.reign.kingdom().is_empty());
        assert_eq!((c.reign.p_card(), c.reign.screens().len(), c.bench.len()), (0.0, 0, 0));
        let s = net::public(&c.reign);
        assert!(s.held.is_empty() && s.players == 3, "and so it is told to every screen");
    }

    /// The answer to a choice travels; the screen does not wait for it.
    #[test]
    fn a_clients_screen_moves_on_at_once() {
        let c = crew_of_three();
        let state = StateMsg { camp: "t".into(), on: true, day: 1, now: Now::default(), show: true, threat: true, snap: net::public(&c.reign) };
        let offer = OfferMsg { snap: net::screens_of(&c.reign, 1), vote: c.vote_view(1), forced: false, answers: vec![] };
        let r = restore_reign(&net::joined(&state, Some(&offer)));
        let own = screen_for(&c, ANN);
        let crew = screen_for(&c, Owner::Crew);
        let sent = |act, screen, writ: Option<&str>| vec![Sent { camp: "t".into(), msg: ActMsg { n: 1, screen, act, writ: writ.map(|w| w.into()), paid: Cost::default() }, at: 0, cut: false }];
        let table = |sent| Table { r: &r, me: 1, vote: offer.vote.clone(), threat: true, sent };
        assert_eq!(table(&[]).front().map(|s| s.id), Some(own.id));
        let s = sent(Act::Pick, own.id, None);
        assert_eq!(table(&s).front().map(|s| s.id), Some(crew.id), "the next screen at once");
        // A reroll: that card is blank and nothing can be taken twice, the others stay readable.
        let w = r.card(own.offers[1].card).id.clone();
        let s = sent(Act::Reroll, own.id, Some(&w));
        let t = table(&s);
        let (v, ch) = view(&t, t.front().unwrap(), Mode::Choose, (9, 9));
        assert_eq!(v.cards.iter().map(|c| c.name == "...").collect::<Vec<_>>(), [false, true, false]);
        assert!(ch.iter().all(|c| c.is_none()));
        // The vote: one coin, shown; this player does not break ties, so only votes are offered.
        let (v, ch) = view(&table(&[]), &crew, Mode::Choose, (9, 9));
        assert_eq!((v.title.as_str(), v.actions.len(), ch.len()), ("The realm votes: 1 coin", 1, 4));
        let (v, _) = view(&table(&[]), &crew, Mode::Choose, (0, 0));
        assert_eq!(v.title, "The realm votes");
        let host = Table { r: &c.reign, me: 0, vote: c.vote_view(0), threat: true, sent: &[] };
        let (v, _) = view(&host, &crew, Mode::Choose, (9, 9));
        assert_eq!((v.title.as_str(), v.actions.len()), ("The realm votes: 1 coin, you break ties", 4));
    }

    /// A link that drops between paying and the answer: the coins come back only if the host never
    /// did it, and only in that host's campaign.
    #[test]
    fn a_lost_connection_neither_costs_nor_gives() {
        let x = Sent { camp: "a".into(), msg: ActMsg { n: 50, screen: 1, act: Act::Reroll, writ: None, paid: Cost { coins: 2, gems: 0 } }, at: 0, cut: true };
        assert!(x.settled("a", &[(50, true)]), "done: paid for");
        assert!(!x.settled("a", &[(50, false)]), "refused: back");
        assert!(!x.settled("a", &[(49, true)]) && !x.settled("a", &[]), "never arrived: back");
        // One choice on each of two screens was under way: the later one done, this one refused.
        assert!(!x.settled("a", &[(50, false), (51, true)]), "refused before a later one was done: back");
        assert!(x.settled("a", &[(50, true), (51, false)]));
        assert!(x.settled("a", &[(51, true)]), "older than all the host still knows: answered long ago");
        assert!(x.settled("b", &[]), "another campaign's purse never paid it");
        // The host keeps them apart, and only so many.
        let mut c = crew_of_three();
        assert!(!c.answer(2, &act(&c, 1, ANN, Act::Reroll, 0, 9), 0).1);
        assert!(c.answer(2, &act(&c, 2, Owner::Crew, Act::Pick, 0, 1), 0).1);
        assert_eq!(c.seats[&1].answers, [(1, false), (2, true)]);
        assert!(!c.answer(2, &act(&c, 1, ANN, Act::Reroll, 0, 0), 0).1, "said again, still refused");
        for n in 3..40 {
            c.answer(2, &act(&c, n, ANN, Act::Pick, 0, 9), 0);
        }
        assert_eq!(c.seats[&1].answers.len(), ANSWERS_KEPT);
    }
}
