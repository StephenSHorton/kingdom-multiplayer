//! Coinfall's messages (AUGMENTS §5.4), on the mod channel `MOD_RELIABLE` with mod id `coinfall`.
//!
//! | Message | Way | Carries |
//! |---|---|---|
//! | STATE | host -> every client | the writs everyone holds, the moment (night, blood moon), whether the campaign plays Coinfall; sent on a join and on every change |
//! | OFFER | host -> one client | its own open screens and the crew's, reroll counts, the vote, the last ACTs answered |
//! | ACT | client -> host | one choice: screen, writ by id, and the coins or gems already taken for it |
//! | CONFIRM | host -> that client | the answer to an ACT: done, or refused (the client takes its coins back) |
//! | PAY | host -> one client | coins or gems for its purse that were too many to drop |
//!
//! Body: `version u8 | kind u8 | JSON`. A body of another version, a cut or oversized one, or one
//! whose JSON lacks what it needs decodes to None and is ignored as a whole. Who sent a message is
//! the session's word (the origin peer), never something in the body.

use super::save;
use crate::json::Json;
use kmp_coinfall::effects::Now;
use kmp_coinfall::engine::{Cost, Owner, Reign};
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

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    State(StateMsg),
    Offer(OfferMsg),
    Act(ActMsg),
    Confirm { n: u32, ok: bool, text: String },
    Pay(Cost),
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
    };
    let mut v = vec![VERSION, kind];
    v.extend_from_slice(j.dump().as_bytes());
    v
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
    if v != VERSION || text.len() > if matches!(kind, 1 | 2) { MAX_BODY } else { MAX_ACT } {
        return None;
    }
    let j = Json::parse(std::str::from_utf8(text).ok()?).ok()?;
    Some(match kind {
        1 => Msg::State(StateMsg {
            camp: j.str("camp")?.to_string(),
            on: j.bool("on")?,
            day: num(&j, "day")?,
            now: Now { red_moon: j.bool("red_moon")?, night: j.bool("night")?, winter: j.bool("winter").unwrap_or(false) },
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
        5 => Msg::Pay(cost(&j)?),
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

    fn msgs() -> Vec<Msg> {
        let mut r = super::super::new_camp("knet", 1).reign;
        r.seat(2, None);
        r.start_island();
        r.open_draft();
        let id = r.screens()[0].id;
        r.pick(id, Choice::Offer(1)).unwrap();
        let vote = VoteView { screen: 9, holder: Some(2), voted: true, paid: true, votes: [("a".to_string(), 2), (SKIP.to_string(), 1)].into(), cast: 3, of: 4 };
        vec![
            Msg::State(StateMsg { camp: "c".into(), on: true, day: 7, now: Now { red_moon: true, night: false, winter: false }, show: true, threat: false, snap: public(&r) }),
            Msg::Offer(OfferMsg { snap: screens_of(&r, 2), vote: Some(vote), forced: true, answers: vec![(3, true), (4, false), (5, true)] }),
            Msg::Offer(OfferMsg { snap: Snapshot { players: 1, ..Snapshot::default() }, ..OfferMsg::default() }),
            Msg::Act(ActMsg { n: u32::MAX, screen: 3, act: Act::Banish, writ: Some("long_stride".into()), paid: Cost { coins: 0, gems: 1 } }),
            Msg::Act(ActMsg { n: 1, screen: 3, act: Act::Skip, writ: None, paid: Cost::default() }),
            Msg::Confirm { n: 4, ok: false, text: "the \"price\" changed".into() },
            Msg::Pay(Cost { coins: 30, gems: 0 }),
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

    /// A client sees every hand, only its own and the crew's screens, and never the RNG.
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
