//! Coinfall's messages (AUGMENTS §5.4), on the mod channel `MOD_RELIABLE` with mod id `coinfall`.
//!
//! | Message | Way | Carries |
//! |---|---|---|
//! | STATE | host -> every client | the writs everyone holds, the moment (night, blood moon), whether the campaign plays Coinfall; sent on a join and on every change |
//! | OFFER | host -> one client | its own open screens and the crew's, reroll counts, the vote, the last ACTs answered |
//! | ACT | client -> host | one choice: screen, writ by id, and the coins or gems already taken for it |
//! | CONFIRM | host -> that client | the answer to an ACT: done, or refused (the client takes its coins back) |
//! | PAY | host -> one client | coins or gems for its purse that were too many to drop; `sparkle` = show the bag's upgrade sparkle |
//!
//! The crew writs' messages (docs/design/COINFALL-COOP-CARDS.md §5.1; numbered in build order):
//!
//! | Kind | Message | Way | Carries |
//! |---|---|---|---|
//! | 6 | STASH | client -> host | its stash's coins and room, and coins it caught into the Common Purse since the last (`put`) |
//! | 7 | POOL | host -> one client | the Common Purse: coins, size, room to catch into, this player's own balance |
//! | 8 | CREW | host -> every client | what every screen draws: the open alarm, rooks perched and in flight, the siege and the roof at a build, the reins, the lines in the water (Royal Angler) |
//! | 9 | SIGNAL | client -> host | the signal key or button was pressed (the host reads the context) |
//! | 10 | HIT | host -> one client | Greed hit that client's monarch on the host: coins lost, stash coins spent as armour, and how many of those the hit left for its purse |
//! | 11 | SEND | client -> host | a rook's load, already taken from the purse |
//! | 12 | LEVY | host -> one client | give this many coins (Even Keel, Lead Rein) |
//! | 13 | LEVIED | client -> host | what was really taken for a LEVY |
//! | 14 | LET | client -> host | the player's own direction took the steed back: a led follower lets go of the rein, an angler's line comes in |
//! | 15 | RAGGED | host -> every client | riders behind each slot (Ragged Riders), the whole count each time: on a change, when someone comes or goes, and every 5 s |
//! | 16 | MARK | host -> one client | the things in the world that player may see (`gold.rs`), the whole list each time: on a change, when they come, and every 5 s while there are any. A mark that is kept from them is not in it |
//!
//! Body: `version u8 | kind u8 | JSON`. A body of another version, a cut or oversized one, or one
//! whose JSON lacks what it needs decodes to None and is ignored as a whole. Who sent a message is
//! the session's word (the origin peer), never something in the body.

use super::save;
use crate::json::Json;
use kmp_coinfall::effects::Now;
use kmp_coinfall::engine::{Cost, Owner, Reign};
use kmp_coinfall::gold::{Kind, MAX_MARKS};
use kmp_coinfall::snapshot::{ScreenSnap, Snapshot};
use std::collections::BTreeMap;

pub const VERSION: u8 = 1;
/// Far above a long reign's hands and screens (a few KB), far below a kmp message.
const MAX_BODY: usize = 128 * 1024;
const MAX_ACT: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Pick,
    Reroll,
    Gamble,
    Banish,
    Skip,
}

impl Act {
    const ALL: [(Act, &'static str); 5] = [(Act::Pick, "pick"), (Act::Reroll, "reroll"), (Act::Gamble, "gamble"), (Act::Banish, "banish"), (Act::Skip, "skip")];
    pub fn name(self) -> &'static str {
        Act::ALL.iter().find(|a| a.0 == self).map_or("", |a| a.1)
    }
    pub fn parse(s: &str) -> Option<Act> {
        Act::ALL.iter().find(|a| a.1 == s).map(|a| a.0)
    }
    /// The screen is done with for this player once it goes through.
    pub fn closes(self) -> bool {
        matches!(self, Act::Pick | Act::Skip)
    }
}

/// One choice on one screen, paid for.
#[derive(Clone, Debug, PartialEq)]
pub struct ActMsg {
    /// Counts up per player, so an answer finds its question and nothing is done twice.
    pub n: u32,
    pub screen: u32,
    pub act: Act,
    /// The writ meant (pick, reroll, banish): a slot that was redrawn meanwhile is not taken.
    pub writ: Option<String>,
    pub paid: Cost,
}

/// The crew's vote as one player sees it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VoteView {
    pub screen: u32,
    /// The player whose turn it is to break ties.
    pub holder: Option<usize>,
    pub voted: bool,
    /// This player paid for this screen before.
    pub paid: bool,
    /// Votes per writ id, and `skip`.
    pub votes: BTreeMap<String, u32>,
    pub cast: u32,
    pub of: u32,
}
pub const SKIP: &str = "skip";

#[derive(Clone, Debug, PartialEq)]
pub struct StateMsg {
    /// Names the host's campaign and reign.
    pub camp: String,
    pub on: bool,
    pub day: u32,
    pub now: Now,
    /// Screens may be shown (daylight, no blood moon).
    pub show: bool,
    /// The threat director runs: the cards show their Tithe.
    pub threat: bool,
    /// Held writs; no screens, no RNG.
    pub snap: Snapshot,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OfferMsg {
    /// `screens` and `rerolls` only.
    pub snap: Snapshot,
    pub vote: Option<VoteView>,
    /// Opened by a test command: shown at any hour, anywhere.
    pub forced: bool,
    /// The last ACTs of this player the host answered, (number, done), oldest first.
    pub answers: Vec<(u32, bool)>,
}

/// A rook in the air (Rook Post).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Flight {
    pub id: u32,
    pub from_x: f32,
    pub to_x: f32,
    pub ms: u32,
    pub left_ms: u32,
    pub coins: u32,
    /// Taken by Greed on the way.
    pub lost: bool,
}

/// One line in the water (Royal Angler).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LineView {
    pub slot: u32,
    /// 0 out, 1 bite, 2 catch, 3 quiet (flat water).
    pub state: u32,
    pub left: u32,
    /// What hangs on it (`kmp_coinfall::fishing::Catch::look`), 0 before the catch.
    pub catch: u32,
    /// Ripple rings, 0 to 3.
    pub fish: u32,
    /// Which shadow circles, 0 to 3.
    pub row: u32,
}

/// What every screen draws for the crew writs, from the host.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CrewView {
    /// (victim slot, x, ms left)
    pub alarm: Option<(u32, f32, u32)>,
    /// (slot, ms left, coins it takes)
    pub perched: Vec<(u32, u32, u32)>,
    pub flights: Vec<Flight>,
    /// (x, slots counted)
    pub siege: Option<(f32, Vec<u32>)>,
    pub roof: Option<(f32, Vec<u32>)>,
    /// (leader, follower)
    pub reins: Vec<(u32, u32)>,
    /// Slots whose steed walks itself home (Lead Rein alone).
    pub home: Vec<u32>,
    /// At most one a slot.
    pub lines: Vec<LineView>,
}

impl CrewView {
    /// The view with its clocks cleared: what changed for the eye.
    pub fn shape(&self) -> CrewView {
        CrewView {
            alarm: self.alarm.map(|a| (a.0, a.1, 0)),
            perched: self.perched.iter().map(|p| (p.0, 0, p.2)).collect(),
            flights: self.flights.iter().map(|f| Flight { left_ms: 0, ..*f }).collect(),
            lines: self.lines.iter().map(|l| LineView { left: 0, ..*l }).collect(),
            ..self.clone()
        }
    }
}

/// One thing in the world as one player may know it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MarkView {
    pub id: u32,
    pub kind: Kind,
    pub x: f32,
    pub stage: u32,
}

/// The Common Purse as one player's machine needs it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PoolView {
    pub count: u32,
    pub cap: u32,
    /// Coins this player may catch into it before the next word.
    pub room: u32,
    /// What this player put in less what they drew (Strongbox armour spends only this).
    pub own: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    State(StateMsg),
    Offer(OfferMsg),
    Act(ActMsg),
    Confirm { n: u32, ok: bool, text: String },
    Pay(Cost),
    /// PAY with the bag's sparkle (Even Keel, a rook's coins).
    PayShown(Cost),
    /// `fell` = every coin that ever fell from its bag (Lead Rein: a spill is no payment).
    Stash { coins: u32, cap: u32, put: u32, fell: u32 },
    Pool(PoolView),
    Crew(CrewView),
    Signal,
    Hit { lost: u32, armour: u32, left: u32 },
    Send { n: u32, coins: u32 },
    Levy { n: u32, coins: u32 },
    Levied { n: u32, taken: u32 },
    Let,
    /// Riders behind each slot that has any (Ragged Riders), as they are now.
    Ragged(Vec<(u32, u32)>),
    Mark(Vec<MarkView>),
}

fn num(j: &Json, k: &str) -> Option<u32> {
    j.num(k).filter(|x| *x >= 0.0 && *x <= u32::MAX as f64 && x.fract() == 0.0).map(|x| x as u32)
}
fn cost(j: &Json) -> Option<Cost> {
    Some(Cost { coins: num(j, "coins")?, gems: num(j, "gems")? })
}

/// Answered ACTs as JSON, also in the sidecar: two lists of numbers.
pub fn answers_json(v: &[(u32, bool)]) -> Json {
    let of = |done: bool| v.iter().filter(|a| a.1 == done).map(|a| Json::from(a.0)).collect::<Vec<_>>();
    Json::obj().with("done", of(true)).with("refused", of(false))
}
/// Their number order is the order they were answered in.
pub fn answers_from(j: &Json) -> Option<Vec<(u32, bool)>> {
    let a = j.get("answers")?;
    let mut v = Vec::new();
    for (k, done) in [("done", true), ("refused", false)] {
        let Some(Json::Arr(x)) = a.get(k) else { return None };
        for n in x {
            match n {
                Json::Num(n) if *n >= 0.0 && *n <= u32::MAX as f64 && n.fract() == 0.0 => v.push((*n as u32, done)),
                _ => return None,
            }
        }
    }
    v.sort_unstable();
    Some(v)
}

/// What the others need of a reign: who holds what. Their screens are their own business, and the
/// RNG is the host's.
pub fn public(r: &Reign) -> Snapshot {
    Snapshot { rng: 0, screens: vec![], rerolls: vec![], banished: vec![], pending: vec![], ..r.snapshot() }
}

/// Player `p`'s screens and the crew's.
pub fn screens_of(r: &Reign, p: usize) -> Snapshot {
    let s = r.snapshot();
    let mine = |o: Owner| o == Owner::Crew || o == Owner::Player(p);
    let screens = s.screens.into_iter().filter(|x| mine(x.owner)).map(|x| ScreenSnap { seen: vec![], ..x });
    Snapshot {
        players: 1,
        screens: screens.collect(),
        rerolls: s.rerolls.into_iter().filter(|x| mine(x.0)).collect(),
        ..Snapshot::default()
    }
}

/// The reign a client works with: the host's, with its own screens.
pub fn joined(state: &StateMsg, offer: Option<&OfferMsg>) -> Snapshot {
    let (screens, rerolls) = offer.map(|o| (o.snap.screens.clone(), o.snap.rerolls.clone())).unwrap_or_default();
    Snapshot { screens, rerolls, ..state.snap.clone() }
}

pub fn encode(m: &Msg) -> Vec<u8> {
    let (kind, j) = match m {
        Msg::State(s) => (
            1,
            Json::obj().with("camp", s.camp.clone()).with("on", s.on).with("day", s.day).with("red_moon", s.now.red_moon).with("night", s.now.night).with("winter", s.now.winter).with("show", s.show).with("threat", s.threat).with("reign", save::snapshot_json(&s.snap)),
        ),
        Msg::Offer(o) => {
            let vote = o.vote.as_ref().map(|v| {
                Json::obj()
                    .with("screen", v.screen)
                    .with("holder", v.holder.map(|h| h as u32))
                    .with("voted", v.voted)
                    .with("paid", v.paid)
                    .with("votes", Json::Obj(v.votes.iter().map(|(k, n)| (k.clone(), Json::from(*n))).collect()))
                    .with("cast", v.cast)
                    .with("of", v.of)
            });
            (2, Json::obj().with("reign", save::snapshot_json(&o.snap)).with("vote", vote).with("forced", o.forced).with("answers", answers_json(&o.answers)))
        }
        Msg::Act(a) => (3, Json::obj().with("n", a.n).with("screen", a.screen).with("do", a.act.name()).with("writ", a.writ.clone()).with("coins", a.paid.coins).with("gems", a.paid.gems)),
        Msg::Confirm { n, ok, text } => (4, Json::obj().with("n", *n).with("ok", *ok).with("text", text.clone())),
        Msg::Pay(c) => (5, Json::obj().with("coins", c.coins).with("gems", c.gems)),
        Msg::PayShown(c) => (5, Json::obj().with("coins", c.coins).with("gems", c.gems).with("sparkle", true)),
        Msg::Stash { coins, cap, put, fell } => (6, Json::obj().with("coins", *coins).with("cap", *cap).with("put", *put).with("fell", *fell)),
        Msg::Pool(p) => (7, Json::obj().with("count", p.count).with("cap", p.cap).with("room", p.room).with("own", p.own)),
        Msg::Crew(v) => (8, crew_json(v)),
        Msg::Signal => (9, Json::obj()),
        Msg::Hit { lost, armour, left } => (10, Json::obj().with("lost", *lost).with("armour", *armour).with("left", *left)),
        Msg::Send { n, coins } => (11, Json::obj().with("n", *n).with("coins", *coins)),
        Msg::Levy { n, coins } => (12, Json::obj().with("n", *n).with("coins", *coins)),
        Msg::Levied { n, taken } => (13, Json::obj().with("n", *n).with("taken", *taken)),
        Msg::Let => (14, Json::obj()),
        Msg::Ragged(v) => (15, Json::obj().with("aboard", Json::Arr(v.iter().map(|x| seats(&[x.0, x.1])).collect()))),
        Msg::Mark(v) => (16, Json::obj().with("marks", Json::Arr(v.iter().map(|m| Json::obj().with("id", m.id).with("kind", m.kind.name()).with("x", m.x).with("stage", m.stage)).collect()))),
    };
    let mut v = vec![VERSION, kind];
    v.extend_from_slice(j.dump().as_bytes());
    v
}

fn seats(v: &[u32]) -> Json {
    Json::Arr(v.iter().map(|s| Json::from(*s)).collect())
}

const LINE_STATES: [&str; 4] = ["out", "bite", "catch", "quiet"];

fn line_from(j: &Json) -> Option<LineView> {
    let to = |k: &str, max: u32| num(j, k).filter(|n| *n <= max);
    Some(LineView {
        slot: to("slot", crate::nplayer::MAX_PLAYERS as u32 - 1)?,
        state: LINE_STATES.iter().position(|s| Some(*s) == j.str("state"))? as u32,
        left: to("left", 60_000)?,
        catch: to("catch", kmp_coinfall::fishing::LOOKS)?,
        fish: to("fish", 3)?,
        row: to("row", 3)?,
    })
}

fn crew_json(v: &CrewView) -> Json {
    let at = |x: &Option<(f32, Vec<u32>)>| x.as_ref().map(|(x, s)| Json::obj().with("x", *x).with("slots", seats(s)));
    Json::obj()
        .with("alarm", v.alarm.map(|a| Json::obj().with("victim", a.0).with("x", a.1).with("left", a.2)))
        .with("perched", Json::Arr(v.perched.iter().map(|p| Json::obj().with("slot", p.0).with("left", p.1).with("max", p.2)).collect()))
        .with(
            "flights",
            Json::Arr(v.flights.iter().map(|f| Json::obj().with("id", f.id).with("from", f.from_x).with("to", f.to_x).with("ms", f.ms).with("left", f.left_ms).with("coins", f.coins).with("lost", f.lost)).collect()),
        )
        .with("siege", at(&v.siege))
        .with("roof", at(&v.roof))
        .with("reins", Json::Arr(v.reins.iter().map(|r| seats(&[r.0, r.1])).collect()))
        .with("home", seats(&v.home))
        .with("lines", Json::Arr(v.lines.iter().map(|l| Json::obj().with("slot", l.slot).with("state", LINE_STATES[l.state as usize % 4]).with("left", l.left).with("catch", l.catch).with("fish", l.fish).with("row", l.row)).collect()))
}

fn crew_from(j: &Json) -> Option<CrewView> {
    let max = crate::nplayer::MAX_PLAYERS as u32;
    let slot = |v: &Json, k: &str| num(v, k).filter(|s| *s < max);
    let x = |v: &Json, k: &str| v.num(k).filter(|x| x.is_finite() && x.abs() < 1e6).map(|x| x as f32);
    let list = |k: &str| match j.get(k) {
        Some(Json::Arr(a)) if a.len() <= 64 => Some(a.as_slice()),
        _ => None,
    };
    let slots = |v: Option<&Json>| -> Option<Vec<u32>> {
        let Some(Json::Arr(a)) = v else { return None };
        a.iter().take(16).map(|s| if let Json::Num(n) = s { Some(*n as u32).filter(|s| *s < max && n.fract() == 0.0) } else { None }).collect()
    };
    let at = |k: &str| -> Option<Option<(f32, Vec<u32>)>> {
        match j.get(k) {
            Some(v @ Json::Obj(_)) => Some(Some((x(v, "x")?, slots(v.get("slots"))?))),
            _ => Some(None),
        }
    };
    Some(CrewView {
        alarm: match j.get("alarm") {
            Some(a @ Json::Obj(_)) => Some((slot(a, "victim")?, x(a, "x")?, num(a, "left")?)),
            _ => None,
        },
        perched: list("perched")?.iter().map(|p| Some((slot(p, "slot")?, num(p, "left")?, num(p, "max")?))).collect::<Option<_>>()?,
        flights: list("flights")?
            .iter()
            .map(|f| Some(Flight { id: num(f, "id")?, from_x: x(f, "from")?, to_x: x(f, "to")?, ms: num(f, "ms")?, left_ms: num(f, "left")?, coins: num(f, "coins")?, lost: f.bool("lost")? }))
            .collect::<Option<_>>()?,
        siege: at("siege")?,
        roof: at("roof")?,
        reins: list("reins")?.iter().map(|r| slots(Some(r)).filter(|v| v.len() == 2).map(|v| (v[0], v[1]))).collect::<Option<_>>()?,
        home: slots(j.get("home"))?,
        lines: {
            let v = list("lines")?.iter().map(line_from).collect::<Option<Vec<_>>>()?;
            if v.iter().enumerate().any(|(i, l)| v[..i].iter().any(|o| o.slot == l.slot)) {
                return None;
            }
            v
        },
    })
}

/// Each slot once, within the session's seats, with 1 to 6 riders.
fn ragged_from(j: &Json) -> Option<Vec<(u32, u32)>> {
    let Some(Json::Arr(a)) = j.get("aboard") else { return None };
    let mut v: Vec<(u32, u32)> = Vec::new();
    for x in a {
        let Json::Arr(p) = x else { return None };
        let [Json::Num(s), Json::Num(n)] = p.as_slice() else { return None };
        let ok = s.fract() == 0.0 && n.fract() == 0.0 && (0.0..crate::nplayer::MAX_PLAYERS as f64).contains(s) && (1.0..=kmp_coinfall::ragged::MAX_RIDERS as f64).contains(n);
        if !ok || v.iter().any(|o| o.0 == *s as u32) {
            return None;
        }
        v.push((*s as u32, *n as u32));
    }
    Some(v)
}

/// At most [`MAX_MARKS`], each of them once.
fn marks_from(j: &Json) -> Option<Vec<MarkView>> {
    let Some(Json::Arr(a)) = j.get("marks") else { return None };
    if a.len() > MAX_MARKS {
        return None;
    }
    let mut v: Vec<MarkView> = Vec::new();
    for m in a {
        let kind = Kind::parse(m.str("kind")?)?;
        let m = MarkView {
            id: num(m, "id")?,
            kind,
            x: m.num("x").filter(|x| x.is_finite() && x.abs() < 1e5)? as f32,
            stage: num(m, "stage").filter(|s| *s <= kind.top_stage())?,
        };
        if v.iter().any(|o| o.id == m.id) {
            return None;
        }
        v.push(m);
    }
    Some(v)
}

/// A snapshot whose every owner is a seat of this session, with sane sizes.
fn snap(j: &Json) -> Option<Snapshot> {
    let s = save::snapshot_from(j.get("reign")?)?;
    let max = crate::nplayer::MAX_PLAYERS as usize;
    let seat = |o: Owner| !matches!(o, Owner::Player(p) if p >= max);
    let ok = s.players <= max
        && s.screens.len() <= 256
        && s.held.len() <= 4096
        && s.held.iter().all(|h| seat(h.owner))
        && s.screens.iter().all(|x| seat(x.owner) && x.offers.len() <= 8)
        && s.rerolls.iter().all(|r| seat(r.0));
    ok.then_some(s)
}

pub fn decode(b: &[u8]) -> Option<Msg> {
    let (&[v, kind], text) = (b.first_chunk::<2>()?, b.get(2..)?);
    if v != VERSION || text.len() > if matches!(kind, 1 | 2 | 8 | 16) { MAX_BODY } else { MAX_ACT } {
        return None;
    }
    let j = Json::parse(std::str::from_utf8(text).ok()?).ok()?;
    Some(match kind {
        1 => Msg::State(StateMsg {
            camp: j.str("camp")?.to_string(),
            on: j.bool("on")?,
            day: num(&j, "day")?,
            now: Now { red_moon: j.bool("red_moon")?, night: j.bool("night")?, winter: j.bool("winter").unwrap_or(false), ..Now::default() },
            show: j.bool("show")?,
            threat: j.bool("threat")?,
            snap: snap(&j)?,
        }),
        2 => {
            let vote = match j.get("vote") {
                Some(v @ Json::Obj(_)) => Some(VoteView {
                    screen: num(v, "screen")?,
                    holder: num(v, "holder").map(|h| h as usize),
                    voted: v.bool("voted")?,
                    paid: v.bool("paid")?,
                    votes: match v.get("votes")? {
                        Json::Obj(kv) if kv.len() <= 16 => kv.iter().filter_map(|(k, _)| Some((k.clone(), num(v.get("votes")?, k)?))).collect(),
                        _ => return None,
                    },
                    cast: num(v, "cast")?,
                    of: num(v, "of")?,
                }),
                _ => None,
            };
            Msg::Offer(OfferMsg { snap: snap(&j)?, vote, forced: j.bool("forced")?, answers: answers_from(&j)? })
        }
        3 => Msg::Act(ActMsg { n: num(&j, "n")?, screen: num(&j, "screen")?, act: Act::parse(j.str("do")?)?, writ: j.str("writ").map(|s| s.to_string()), paid: cost(&j)? }),
        4 => Msg::Confirm { n: num(&j, "n")?, ok: j.bool("ok")?, text: j.str("text")?.to_string() },
        5 if j.bool("sparkle") == Some(true) => Msg::PayShown(cost(&j)?),
        5 => Msg::Pay(cost(&j)?),
        6 => Msg::Stash { coins: num(&j, "coins")?, cap: num(&j, "cap")?, put: num(&j, "put")?, fell: num(&j, "fell")? },
        7 => Msg::Pool(PoolView { count: num(&j, "count")?, cap: num(&j, "cap")?, room: num(&j, "room")?, own: num(&j, "own")? }),
        8 => Msg::Crew(crew_from(&j)?),
        9 => Msg::Signal,
        10 => Msg::Hit { lost: num(&j, "lost")?, armour: num(&j, "armour")?, left: num(&j, "left")? },
        11 => Msg::Send { n: num(&j, "n")?, coins: num(&j, "coins")? },
        12 => Msg::Levy { n: num(&j, "n")?, coins: num(&j, "coins")? },
        13 => Msg::Levied { n: num(&j, "n")?, taken: num(&j, "taken")? },
        14 => Msg::Let,
        15 => Msg::Ragged(ragged_from(&j)?),
        16 => Msg::Mark(marks_from(&j)?),
        _ => return None,
    })
}

/// Host: the players whose game has caught up, (peer, slot, name), by slot. Empty with no session.
pub fn roster() -> Vec<(u16, usize, String)> {
    let names = crate::modnet::peer_names();
    let g = crate::coop::lock(&crate::coop::NET);
    let Some(n) = g.as_ref().filter(|n| matches!(n.sess, crate::coop::Sess::Host(_))) else { return vec![] };
    let mut v: Vec<_> = n.np.caught.iter().filter_map(|p| Some((*p, *n.np.slots.get(p)? as usize, names.get(p).cloned().unwrap_or_default()))).collect();
    drop(g);
    v.sort_by_key(|x| x.1);
    v
}

pub fn send(to: Option<u16>, m: &Msg) -> bool {
    matches!(crate::modnet::send_reliable(super::ID, to, &encode(m)), Ok(n) if n > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kmp_coinfall::engine::Choice;

    fn line(slot: u32, state: u32) -> LineView {
        LineView { slot, state, left: 1234, catch: if state == 2 { 6 } else { 0 }, fish: 3, row: 1 }
    }

    fn marks(n: u32) -> Vec<MarkView> {
        (0..n).map(|i| MarkView { id: u32::MAX - i, kind: Kind::ALL[i as usize % Kind::ALL.len()].0, x: -123.456_78 - i as f32, stage: 0 }).collect()
    }

    fn msgs() -> Vec<Msg> {
        let mut r = super::super::new_camp("knet", 1).reign;
        r.seat(2, None);
        r.start_island();
        r.open_draft();
        let id = r.screens()[0].id;
        r.pick(id, Choice::Offer(1)).unwrap();
        let vote = VoteView { screen: 9, holder: Some(2), voted: true, paid: true, votes: [("a".to_string(), 2), (SKIP.to_string(), 1)].into(), cast: 3, of: 4 };
        vec![
            Msg::State(StateMsg { camp: "c".into(), on: true, day: 7, now: Now { red_moon: true, night: false, winter: false, ..Now::default() }, show: true, threat: false, snap: public(&r) }),
            Msg::Offer(OfferMsg { snap: screens_of(&r, 2), vote: Some(vote), forced: true, answers: vec![(3, true), (4, false), (5, true)] }),
            Msg::Offer(OfferMsg { snap: Snapshot { players: 1, ..Snapshot::default() }, ..OfferMsg::default() }),
            Msg::Act(ActMsg { n: u32::MAX, screen: 3, act: Act::Banish, writ: Some("long_stride".into()), paid: Cost { coins: 0, gems: 1 } }),
            Msg::Act(ActMsg { n: 1, screen: 3, act: Act::Skip, writ: None, paid: Cost::default() }),
            Msg::Confirm { n: 4, ok: false, text: "the \"price\" changed".into() },
            Msg::Pay(Cost { coins: 30, gems: 0 }),
            Msg::PayShown(Cost { coins: 4, gems: 0 }),
            Msg::Stash { coins: 12, cap: 40, put: 3, fell: 9 },
            Msg::Pool(PoolView { count: 50, cap: 85, room: 35, own: 7 }),
            Msg::Crew(CrewView {
                alarm: Some((1, -12.5, 9000)),
                perched: vec![(2, 3000, 10)],
                flights: vec![Flight { id: 3, from_x: 4.0, to_x: -60.5, ms: 4900, left_ms: 2000, coins: 9, lost: true }],
                siege: Some((88.0, vec![0, 1])),
                roof: None,
                reins: vec![(0, 2)],
                home: vec![1],
                lines: vec![line(0, 2), line(11, 0)],
            }),
            Msg::Crew(CrewView::default()),
            Msg::Signal,
            Msg::Hit { lost: 3, armour: 5, left: 4 },
            Msg::Send { n: 1, coins: 10 },
            Msg::Levy { n: 2, coins: 20 },
            Msg::Levied { n: 2, taken: 19 },
            Msg::Let,
            Msg::Ragged(vec![(0, 2), (11, 6)]),
            Msg::Ragged(vec![]),
            Msg::Mark(marks(3)),
            Msg::Mark(vec![]),
        ]
    }

    #[test]
    fn messages_round_trip() {
        for m in msgs() {
            assert_eq!(decode(&encode(&m)), Some(m));
        }
    }

    #[test]
    fn cut_wrong_and_oversized_bodies_are_ignored() {
        for m in msgs() {
            let b = encode(&m);
            for cut in (0..b.len()).step_by((b.len() / 200).max(1)) {
                assert_eq!(decode(&b[..cut]), None, "cut at {cut} of {m:?}");
            }
            assert_eq!(decode(&[&[VERSION + 1], &b[1..]].concat()), None, "another version");
            assert_eq!(decode(&[&b[..], b"}"].concat()), None, "something after the end");
            assert_eq!(decode(&[&b[..1], &[77], &b[2..]].concat()), None, "an unknown kind");
        }
        assert_eq!(decode(&[VERSION, 3, 0xff, 0xfe]), None, "not text");
        assert_eq!(decode(b"\x01\x03[1,2]"), None);
        let act = |s: &str| decode(&[&[VERSION, 3], s.as_bytes()].concat());
        assert!(act("{\"n\":1,\"screen\":2,\"do\":\"skip\",\"coins\":0,\"gems\":0}").is_some());
        for bad in ["-1", "1.5", "1e30", "\"1\"", "null"] {
            assert_eq!(act(&format!("{{\"n\":{bad},\"screen\":2,\"do\":\"skip\",\"coins\":0,\"gems\":0}}")), None, "{bad}");
        }
        assert_eq!(act("{\"n\":1,\"screen\":2,\"do\":\"steal\",\"coins\":0,\"gems\":0}"), None);
        let long = format!("{{\"n\":1,\"screen\":2,\"do\":\"skip\",\"coins\":0,\"gems\":0,\"writ\":\"{}\"}}", "x".repeat(MAX_ACT));
        assert_eq!(act(&long), None, "a client's message is small");
        assert_eq!(decode(&[&[VERSION, 1][..], &vec![b' '; MAX_BODY + 1]].concat()), None);
        // A seat past the session's twelve would index past the table.
        let mut s = OfferMsg::default();
        s.snap.rerolls = vec![(Owner::Player(12), 1)];
        assert_eq!(decode(&encode(&Msg::Offer(s))), None);
    }

    #[test]
    fn a_line_and_a_mark_survive_the_wire() {
        let full = Msg::Mark(marks(MAX_MARKS as u32));
        assert!(encode(&full).len() > MAX_ACT, "a full list is more than a small message");
        assert_eq!(decode(&encode(&full)), Some(full));
        assert_eq!(decode(&encode(&Msg::Mark(marks(MAX_MARKS as u32 + 1)))), None, "too many");
        let v = CrewView { lines: (0..12).map(|s| line(s, s % 4)).collect(), ..CrewView::default() };
        assert_eq!(decode(&encode(&Msg::Crew(v.clone()))), Some(Msg::Crew(v.clone())));
        // A clock that runs on is nothing new for the eye; a bite is.
        let mut w = v.clone();
        w.lines[0].left = 1;
        assert_eq!(w.shape(), v.shape());
        w.lines[0].state = 1;
        assert_ne!(w.shape(), v.shape());
    }

    #[test]
    fn a_line_out_of_range_is_refused() {
        let with = |l: &str| {
            let j = String::from_utf8(encode(&Msg::Crew(CrewView::default()))[2..].to_vec()).unwrap();
            let j = j.replace("\"lines\":[]", &format!("\"lines\":{l}"));
            decode(&[&[VERSION, 8], j.as_bytes()].concat())
        };
        let one = |slot: &str, state: &str, left: &str, catch: &str, fish: &str, row: &str| format!("{{\"slot\":{slot},\"state\":\"{state}\",\"left\":{left},\"catch\":{catch},\"fish\":{fish},\"row\":{row}}}");
        let good = one("11", "catch", "1000", "6", "3", "3");
        assert!(with(&format!("[{good}]")).is_some_and(|m| matches!(m, Msg::Crew(v) if v.lines.len() == 1)));
        for bad in [
            one("12", "out", "1", "0", "1", "0"),
            one("-1", "out", "1", "0", "1", "0"),
            one("1", "gone", "1", "0", "1", "0"),
            one("1", "out", "60001", "0", "1", "0"),
            one("1", "catch", "1", "7", "1", "0"),
            one("1", "out", "1", "0", "4", "0"),
            one("1", "out", "1", "0", "1", "1.5"),
            format!("{good},{good}"),
            "3".into(),
        ] {
            assert_eq!(with(&format!("[{bad}]")), None, "{bad}");
        }
        assert_eq!(with("null"), None);
        assert_eq!(with(&format!("[{}]", vec![good; 65].join(","))), None, "too many");
        // No client message speaks of a line, a catch or a fish: the signal and letting go are empty.
        assert_eq!((encode(&Msg::Signal).len(), encode(&Msg::Let).len()), (4, 4));
    }

    #[test]
    fn a_mark_out_of_range_is_refused() {
        let with = |m: &str| decode(&[&[VERSION, 16], format!("{{\"marks\":{m}}}").as_bytes()].concat());
        let one = |id: &str, kind: &str, x: &str, stage: &str| format!("{{\"id\":{id},\"kind\":\"{kind}\",\"x\":{x},\"stage\":{stage}}}");
        let good = one("3", "cross", "-61.5", "0");
        assert_eq!(with(&format!("[{good}]")), Some(Msg::Mark(vec![MarkView { id: 3, kind: Kind::Cross, x: -61.5, stage: 0 }])));
        for bad in [one("-3", "cross", "1", "0"), one("3", "star", "1", "0"), one("3", "flag", "1e9", "0"), one("3", "flag", "null", "0"), one("3", "flag", "1", "1"), one("3", "cross", "1", "0.5"), one("3", "deer", "1", "1"), one("3", "tree", "1", "7"), format!("{good},{good}"), "3".into()] {
            assert_eq!(with(&format!("[{bad}]")), None, "{bad}");
        }
        assert_eq!(with("null"), None);
    }

    #[test]
    fn rider_counts_have_bounds() {
        let r = |s: &str| decode(&[&[VERSION, 15], format!("{{\"aboard\":{s}}}").as_bytes()].concat());
        assert_eq!(r("[[1,6]]"), Some(Msg::Ragged(vec![(1, 6)])));
        for bad in ["[[12,1]]", "[[1,7]]", "[[1,0]]", "[[-1,2]]", "[[1,1.5]]", "[[1,2],[1,3]]", "[[1]]", "[3]", "null"] {
            assert_eq!(r(bad), None, "{bad}");
        }
        let full: Vec<(u32, u32)> = (0..12).map(|s| (s, 6)).collect();
        assert_eq!(decode(&encode(&Msg::Ragged(full.clone()))), Some(Msg::Ragged(full)), "a full table fits a small message");
    }

    /// A client sees every hand, only its own and the crew's screens, and never the RNG.
    /// A full table with a rook or two each in the air is more than a small message holds.
    #[test]
    fn a_busy_crews_view_gets_through() {
        let f = |i: u32| Flight { id: 1000 + i, from_x: -160.3 - i as f32, to_x: 144.7, ms: 21_000, left_ms: 20_000 - i, coins: 15, lost: false };
        let v = Msg::Crew(CrewView { flights: (0..16).map(f).collect(), perched: (0..8).map(|s| (s, 4000, 15)).collect(), ..CrewView::default() });
        assert!(encode(&v).len() > MAX_ACT);
        assert_eq!(decode(&encode(&v)), Some(v));
    }

    #[test]
    fn a_client_gets_its_own_screens_and_no_rng() {
        let m = msgs();
        let (Msg::State(s), Msg::Offer(o)) = (&m[0], &m[1]) else { panic!() };
        assert_eq!((s.snap.rng, s.snap.screens.len()), (0, 0));
        assert_eq!(s.snap.held.len(), 1);
        let owners: Vec<Owner> = o.snap.screens.iter().map(|x| x.owner).collect();
        assert_eq!(owners, [Owner::Player(2), Owner::Crew]);
        let r = super::super::restore_reign(&joined(s, Some(o)));
        assert_eq!((r.present(), r.screens().len()), (vec![0, 2], 2));
        let total = encode(&m[0]).len();
        assert!(total < 2000, "{total}");
    }
}
