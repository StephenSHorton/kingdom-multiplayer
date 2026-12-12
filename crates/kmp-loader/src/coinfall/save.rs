//! The campaign's Coinfall state as sidecar JSON (AUGMENTS §5.5): the reign's snapshot plus the
//! draft calendar. 64-bit values go as hex text, because a JSON number holds 53 bits.

use super::Camp;
use crate::json::Json;
use kmp_coinfall::card::{Condition, Event, Who};
use kmp_coinfall::snapshot::*;

fn strs(v: &[String]) -> Json {
    Json::Arr(v.iter().map(|s| Json::from(s.as_str())).collect())
}
fn list<'a>(j: &'a Json, k: &str) -> &'a [Json] {
    match j.get(k) {
        Some(Json::Arr(a)) => a,
        _ => &[],
    }
}
fn texts(j: &Json, k: &str) -> Vec<String> {
    list(j, k).iter().filter_map(|x| if let Json::Str(s) = x { Some(s.clone()) } else { None }).collect()
}
fn int(j: &Json, k: &str) -> u32 {
    j.num(k).filter(|x| *x >= 0.0).map(|x| x as u32).unwrap_or(0)
}
fn flag(j: &Json, k: &str) -> bool {
    j.bool(k).unwrap_or(false)
}

pub fn snapshot_json(s: &Snapshot) -> Json {
    let held = s.held.iter().map(|h| Json::obj().with("owner", owner_name(h.owner)).with("id", h.id.clone()).with("seals", h.seals)).collect::<Vec<_>>();
    let screens = s
        .screens
        .iter()
        .map(|x| {
            Json::obj()
                .with("id", x.id)
                .with("owner", owner_name(x.owner))
                .with("tier", tier_name(x.tier))
                .with("offers", x.offers.iter().map(|(id, k)| Json::obj().with("id", id.clone()).with("kind", kind_name(*k))).collect::<Vec<_>>())
                .with("greedmark", x.greedmark.clone())
                .with("opening", x.opening)
                .with("bonus", x.bonus)
                .with("waive_gates", x.waive_gates)
                .with("draft", x.draft)
                .with("size", x.size)
                .with("seen", strs(&x.seen))
        })
        .collect::<Vec<_>>();
    let pending = s
        .pending
        .iter()
        .map(|p| Json::obj().with("event", p.event.name()).with("condition", p.condition.map(|c| c.name())).with("who", p.who.name()).with("waive_gates", p.waive_gates).with("owner", owner_name(p.owner)))
        .collect::<Vec<_>>();
    Json::obj()
        .with("players", s.players)
        .with("step", s.step as u32)
        .with("rng", format!("{:016x}", s.rng))
        .with("island", s.island)
        .with("island_draft", s.island_draft)
        .with("seq", s.seq)
        .with("copper_streak", s.copper_streak)
        .with("draft_no", s.draft_no)
        .with("next_id", s.next_id)
        .with("held", held)
        .with("greedmarks_island", strs(&s.greedmarks_island))
        .with("banished", s.banished.iter().map(|(o, id)| Json::obj().with("owner", owner_name(*o)).with("id", id.clone())).collect::<Vec<_>>())
        .with("rerolls", s.rerolls.iter().map(|(o, n)| Json::obj().with("owner", owner_name(*o)).with("n", *n)).collect::<Vec<_>>())
        .with("screens", screens)
        .with("pending", pending)
        .with("portal_destroyed", s.portal_destroyed)
}

pub fn snapshot_from(j: &Json) -> Option<Snapshot> {
    let owner = |x: &Json| x.str("owner").and_then(owner_from);
    let id = |x: &Json| x.str("id").map(|s| s.to_string());
    Some(Snapshot {
        players: int(j, "players").max(1) as usize,
        step: int(j, "step") as u8,
        // Without its RNG position this is not a reign we wrote.
        rng: u64::from_str_radix(j.str("rng")?, 16).ok()?,
        island: int(j, "island"),
        island_draft: int(j, "island_draft"),
        seq: int(j, "seq") as usize,
        copper_streak: int(j, "copper_streak"),
        draft_no: int(j, "draft_no"),
        next_id: int(j, "next_id"),
        held: list(j, "held").iter().filter_map(|x| Some(HeldSnap { owner: owner(x)?, id: id(x)?, seals: int(x, "seals") })).collect(),
        greedmarks_island: texts(j, "greedmarks_island"),
        banished: list(j, "banished").iter().filter_map(|x| Some((owner(x)?, id(x)?))).collect(),
        rerolls: list(j, "rerolls").iter().filter_map(|x| Some((owner(x)?, int(x, "n")))).collect(),
        screens: list(j, "screens")
            .iter()
            .filter_map(|x| {
                Some(ScreenSnap {
                    id: int(x, "id"),
                    owner: owner(x)?,
                    tier: tier_from(x.str("tier")?)?,
                    offers: list(x, "offers").iter().filter_map(|o| Some((id(o)?, kind_from(o.str("kind")?)?))).collect(),
                    greedmark: x.str("greedmark").map(|s| s.to_string()),
                    opening: flag(x, "opening"),
                    bonus: flag(x, "bonus"),
                    waive_gates: flag(x, "waive_gates"),
                    draft: int(x, "draft"),
                    size: int(x, "size") as usize,
                    seen: texts(x, "seen"),
                })
            })
            .collect(),
        pending: list(j, "pending")
            .iter()
            .filter_map(|x| {
                Some(PendingSnap {
                    event: Event::parse(x.str("event")?)?,
                    condition: x.str("condition").and_then(Condition::parse),
                    who: Who::parse(x.str("who")?)?,
                    waive_gates: flag(x, "waive_gates"),
                    owner: owner(x)?,
                })
            })
            .collect(),
        portal_destroyed: flag(j, "portal_destroyed"),
    })
}

pub fn camp_json(c: &Camp) -> Json {
    Json::obj()
        .with("v", 1)
        .with("key", c.key.clone())
        .with("opted_in", c.opted_in)
        .with("reign", c.reign_no)
        .with("land", c.land)
        .with("last_dawn", c.last_dawn)
        .with("dry_dawns", c.dry_dawns)
        .with("season", c.season)
        .with("blood_moon", c.blood_moon)
        .with("portal_fell", c.portal_fell)
        .with("owed", strs(&c.owed))
        .with("caps", Json::Obj(c.caps.iter().map(|(k, (p, n))| (k.clone(), Json::obj().with("in", p.clone()).with("paid", *n))).collect()))
        .with("draft", snapshot_json(&c.reign.snapshot()))
}

/// Fills `c` (a fresh campaign state) from its sidecar. False when the file holds no draft state
/// (an opted-out campaign, or not ours).
pub fn camp_from(j: &Json, c: &mut Camp) -> bool {
    c.opted_in = flag(j, "opted_in");
    let Some(s) = j.get("draft").and_then(snapshot_from) else { return false };
    c.reign = super::restore_reign(&s);
    c.reign_no = int(j, "reign") as i32;
    c.land = j.num("land").map(|x| x as i32).unwrap_or(-1);
    c.last_dawn = int(j, "last_dawn");
    c.dry_dawns = int(j, "dry_dawns");
    c.season = int(j, "season") as i32;
    c.blood_moon = flag(j, "blood_moon");
    c.portal_fell = flag(j, "portal_fell");
    c.owed = texts(j, "owed");
    if let Some(Json::Obj(kv)) = j.get("caps") {
        c.caps = kv.iter().map(|(k, v)| (k.clone(), (v.str("in").unwrap_or("").to_string(), int(v, "paid")))).collect();
    }
    true
}
