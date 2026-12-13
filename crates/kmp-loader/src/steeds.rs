//! Content-pack steeds in a kmp session (part of the `content` mod, PACKS.md section 9).
//!
//! The host's game decides who rides what. It publishes one table (MOD_RELIABLE, id `content`):
//! per player slot the steed its monarch rides on the host, a pack steed by its `pack/key` name
//! (never by number), with the steed object's net id. Every client compares the table with the
//! monarchs it shows (its own, the host's and the puppets) and gives a monarch that rides the
//! wrong steed the right one: a real steed object made from the pack's template, registered under
//! the host's net id, put under the monarch by the game's own `Player.Ride`.
//!
//! The game's own messages are not enough for this. A host's `Player.Ride` outside a steed's
//! `Pay` reaches nobody, and slots past P2 are clones (Pk on the host, puppets on clients) no game
//! message re-steeds. A clone also starts on a copy of the steed its source rides, so a puppet or
//! a new Pk made from a monarch on a pack steed is put on its own steed here.
//!
//! Pack steeds nobody rides (their rider paid for another one) are listed too. The game syncs them
//! itself, also to a late joiner; a client that still lacks one (seen live on a third player's game
//! after P2 changed steeds) makes it.
//!
//! Vanilla steeds are left to the game: a slot's vanilla steed is only enforced once the slot had
//! a pack steed (or a granted one) in this session, or where a pack steed is shown in its place.
//!
//! A player who leaves on a pack steed gets it back when a player of the same name joins again in
//! this session (the host's memory, by kmp name).

use crate::content::{self, field_i32, field_ptr, get_obj, Part};
use crate::coop::{invoke_inst, lock};
use crate::il2cpp::{Ptr, Runtime};
use crate::json::Json;
use crate::nplayer as np;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::c_void;
use std::sync::Mutex;

/// One row of the host's table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub slot: u8,
    /// The pack steed (`pack/key`), or empty for a vanilla one.
    pub id: String,
    /// The vanilla `SteedType` when `id` is empty (else -1: types are not sent for pack steeds).
    pub ty: i32,
    pub net: i16,
    /// The host changed this slot's steed in this session: clients enforce a vanilla type too.
    pub enforce: bool,
}

/// A pack steed nobody rides: its name, net id and place.
#[derive(Clone, Debug, PartialEq)]
pub struct Free {
    pub id: String,
    pub net: i16,
    pub x: f32,
}

const VERSION: u8 = 1;

/// `[version][n]` n rows, `[m]` m free steeds.
pub fn encode(rows: &[Row], free: &[Free]) -> Vec<u8> {
    let mut v = vec![VERSION, rows.len() as u8];
    for r in rows {
        v.push(r.slot);
        v.push(r.enforce as u8);
        v.extend_from_slice(&r.ty.to_le_bytes());
        v.extend_from_slice(&r.net.to_le_bytes());
        v.push(r.id.len() as u8);
        v.extend_from_slice(r.id.as_bytes());
    }
    let free = &free[..free.len().min(u8::MAX as usize)];
    v.push(free.len() as u8);
    for f in free {
        v.extend_from_slice(&f.net.to_le_bytes());
        v.extend_from_slice(&f.x.to_le_bytes());
        v.push(f.id.len() as u8);
        v.extend_from_slice(f.id.as_bytes());
    }
    v
}

/// None for anything malformed: the table is then ignored as a whole.
pub fn decode(b: &[u8]) -> Option<(Vec<Row>, Vec<Free>)> {
    let (&[v, n], mut b) = (b.first_chunk::<2>()?, b.get(2..)?);
    if v != VERSION || n > np::MAX_SLOT + 1 {
        return None;
    }
    let mut out: Vec<Row> = Vec::new();
    for _ in 0..n {
        let h = b.first_chunk::<9>()?;
        let len = h[8] as usize;
        let id = std::str::from_utf8(b.get(9..9 + len)?).ok()?.to_string();
        let r = Row { slot: h[0], enforce: h[1] != 0, ty: i32::from_le_bytes([h[2], h[3], h[4], h[5]]), net: i16::from_le_bytes([h[6], h[7]]), id };
        if r.slot > np::MAX_SLOT || out.iter().any(|o| o.slot == r.slot) {
            return None;
        }
        out.push(r);
        b = &b[9 + len..];
    }
    let (&m, mut b) = b.split_first()?;
    let mut free = Vec::new();
    for _ in 0..m {
        let h = b.first_chunk::<7>()?;
        let len = h[6] as usize;
        let f = Free { id: std::str::from_utf8(b.get(7..7 + len)?).ok()?.to_string(), net: i16::from_le_bytes([h[0], h[1]]), x: f32::from_le_bytes([h[2], h[3], h[4], h[5]]) };
        // Only the pack steeds' own ids: anything else would name another object of the world.
        if !pack_net(f.net) || !f.x.is_finite() || f.x.abs() > 10_000.0 {
            return None;
        }
        free.push(f);
        b = &b[7 + len..];
    }
    b.is_empty().then_some((out, free))
}

fn pack_net(id: i16) -> bool {
    (content::NET_ID_BASE..content::NET_ID_END).contains(&(id as i32))
}

/// What a monarch shows now: its steed's type and, for a pack steed, its `pack/key`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    pub ty: i32,
    pub id: Option<String>,
}

/// Whether the monarch must be given another steed to match `want`.
pub fn wrong(want: &Row, now: &Shown) -> bool {
    match (&now.id, want.id.as_str()) {
        (Some(_), "") => true,
        (None, "") => want.enforce && want.ty >= 0 && now.ty != want.ty,
        (have, id) => have.as_deref() != Some(id),
    }
}

/// A wrong steed must stay wrong this long before it is replaced when the host's steed already
/// exists here: a steed paid for in the game changes on both sides through the game's own message,
/// at slightly different times. A steed this game has never seen is made at once, so the host's
/// messages about it find it.
const SETTLE_MS: u64 = 400;
/// After a failed swap.
const RETRY_MS: u64 = 5000;
const POLL_MS: u64 = 100;
/// The host looks for free pack steeds this often.
const FREE_MS: u64 = 1500;
/// A listed free steed must be missing this long before a client makes it: longer than a list that
/// still holds a steed the host just lost.
const LACK_MS: u64 = 4000;
/// `SteedType.P2Default`, by name at runtime.
const DEFAULT_STEED: &str = "P2Default";

#[derive(Default)]
struct State {
    next: u64,
    /// Messages for the next tick (the host's tables).
    inbox: Vec<(kmp_net::PeerId, Vec<u8>)>,
    // host
    enforce: BTreeSet<u8>,
    /// Slot -> (player name, pack steed ridden), of the players in now.
    riders: BTreeMap<u8, (String, Option<String>)>,
    /// Players who left on a pack steed, by name.
    memory: BTreeMap<String, String>,
    sent: Option<(Vec<u8>, u64)>,
    next_free: u64,
    /// Pack steeds nobody rides, as last found (host) or received (client).
    free: Vec<Free>,
    /// The table: as last made (host) or received (client).
    table: Vec<Row>,
    // client
    /// Slot -> (the row it does not match yet, act from this time on).
    wait: BTreeMap<u8, (Row, u64)>,
    /// Net id of a listed free steed not here -> make it from this time on.
    lack: BTreeMap<i16, u64>,
    // both
    swaps: u64,
    errors: u64,
    last_error: Option<String>,
}

static ST: Mutex<Option<State>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    f(lock(&ST).get_or_insert_with(State::default))
}

/// A session starts or ended: nothing carries over.
pub fn reset() {
    *lock(&ST) = None;
}

/// The steed to show for a rider on the loading screen when it is a pack steed: the template, for
/// a pack type or for what the table says that slot rides. The game passes the campaign's type
/// there: the base, or the default horse when another player rides a steed of the same base (the
/// campaign keeps one rider per type).
pub unsafe fn loader_look(rt: &Runtime, slot: Option<u8>, ty: i32) -> Option<Ptr> {
    if !content::packs_live() {
        return None;
    }
    let d = content::def_of_type(ty).or_else(|| {
        let slot = slot?;
        let id = with(|x| x.table.iter().find(|r| r.slot == slot).map(|r| r.id.clone()))?;
        content::def_of_id(&id)
    })?;
    content::template_of(rt, &d)
}

unsafe fn steed_of(rt: &Runtime, monarch: Ptr) -> Option<Ptr> {
    field_ptr(rt, monarch, "_steed").filter(|s| crate::overlay::alive(rt, *s))
}

unsafe fn shown(rt: &Runtime, monarch: Ptr) -> Option<(Ptr, Shown)> {
    let st = steed_of(rt, monarch)?;
    let ty = field_i32(rt, st, "steedType")?;
    Some((st, Shown { ty, id: content::def_of_type(ty).map(|d| content::id_of(&d)) }))
}

/// A monarch this game shows, on its steed.
pub struct Rider {
    pub slot: u8,
    pub monarch: Ptr,
    pub steed: Ptr,
    /// This game's own player.
    pub local: bool,
}

/// Every player's monarch this game shows (layer.rs, gun.rs).
pub unsafe fn riders(rt: &Runtime) -> Vec<Rider> {
    if content::part(rt) == Part::Foreign {
        return vec![];
    }
    let one = |m: crate::players::SeenPlayer| Some(Rider { slot: m.slot, monarch: m.monarch as Ptr, steed: steed_of(rt, m.monarch as Ptr)?, local: m.local });
    np::seen_monarchs(rt).into_iter().filter_map(one).collect()
}

unsafe fn ridden(rt: &Runtime) -> Vec<(Ptr, bool)> {
    riders(rt).into_iter().map(|r| (r.steed, r.local)).collect()
}

/// A message on the `content` channel that is not a gun's (content.rs hands them out).
pub fn hear(from: kmp_net::PeerId, b: Vec<u8>) {
    with(|x| x.inbox.push((from, b)));
}

pub unsafe fn tick(rt: &Runtime) {
    let now = crate::win::tick_ms();
    if !content::shared_live() {
        return;
    }
    let due = with(|s| {
        let due = now >= s.next;
        if due {
            s.next = now + POLL_MS;
        }
        due
    });
    if !due {
        return;
    }
    match content::part(rt) {
        Part::Host => tick_host(rt, now),
        Part::Client => tick_client(rt, now),
        _ => {}
    }
}

// ------------------------------------------------------------------ host

/// What the others can show of a steed: one from a pack only this host runs (it was ridden before
/// the session began) is its base steed there.
fn for_peers(s: Shown, d: Option<content::SteedDef>) -> Shown {
    match d {
        Some(d) if !d.shared => Shown { ty: d.base_type, id: None },
        _ => s,
    }
}

unsafe fn tick_host(rt: &Runtime, now: u64) {
    let names = np::slot_names();
    let seen = np::seen_monarchs(rt);
    let mut rows = Vec::new();
    let mut riders = BTreeMap::new();
    for m in &seen {
        let Some((st, s)) = shown(rt, m.monarch as Ptr) else { continue };
        let d = content::def_of_type(s.ty);
        // The game sends such a steed's own type, which the others do not know: they are told.
        let private = d.as_ref().is_some_and(|d| !d.shared);
        let s = for_peers(s, d);
        if s.id.is_some() {
            with(|x| x.enforce.insert(m.slot));
        }
        if m.slot > 0 {
            riders.insert(m.slot, (names.get(&m.slot).cloned().unwrap_or_default(), s.id.clone()));
        }
        let enforce = private || with(|x| x.enforce.contains(&m.slot));
        rows.push(Row { slot: m.slot, ty: if s.id.is_some() { -1 } else { s.ty }, id: s.id.unwrap_or_default(), net: np::net_id_of(rt, st).unwrap_or(-1), enforce });
    }
    // Players who went: remember a pack steed by name. A new player in slot 1 who left on one
    // earlier (then maybe in another slot) gets it back; slots past it got theirs at admission.
    let back: Vec<(u8, String)> = with(|x| {
        for (slot, (name, id)) in std::mem::take(&mut x.riders) {
            if !riders.contains_key(&slot) {
                if slot >= 2 {
                    x.enforce.remove(&slot);
                }
                if let (false, Some(id)) = (name.is_empty(), id) {
                    info!("steeds: {name} (slot {slot}) left riding {id}; kept for a rejoin");
                    x.memory.insert(name, id);
                }
            }
        }
        x.riders = riders;
        let back = x.riders.iter().filter_map(|(slot, (name, id))| x.memory.get(name).filter(|m| id.as_ref() != Some(m)).map(|m| (*slot, m.clone()))).collect();
        let here: Vec<String> = x.riders.values().map(|v| v.0.clone()).collect();
        x.memory.retain(|n, _| !here.contains(n));
        back
    });
    for (slot, id) in back {
        let Some(m) = seen.iter().find(|m| m.slot == slot) else { continue };
        match content::def_of_id(&id).ok_or_else(|| format!("{id} is not loaded")).and_then(|d| give(rt, slot, m.monarch as Ptr, d.mod_type, None)) {
            Ok(_) => info!("steeds: slot {slot} is back on its {id}"),
            Err(e) => error_once(format!("slot {slot}: {e}")),
        }
    }
    if with(|x| now >= x.next_free) {
        let free = find_free(rt);
        with(|x| {
            x.next_free = now + FREE_MS;
            x.free = free;
        });
    }
    // Free steeds wander and the game syncs that; the list only follows by whole units, so a
    // client that makes a missing one puts it where it is now.
    let (body, full) = with(|x| {
        let still: Vec<Free> = x.free.iter().map(|f| Free { x: f.x.round(), ..f.clone() }).collect();
        (encode(&rows, &still), encode(&rows, &x.free))
    });
    with(|x| x.table = rows);
    let gen = crate::modnet::join_gen();
    if with(|x| x.sent.as_ref() == Some(&(body.clone(), gen))) {
        return;
    }
    if crate::modnet::send_reliable(content::ID, None, &full).is_ok() {
        with(|x| x.sent = Some((body, gen)));
    }
}

/// The pack steeds nobody rides: what is registered in the pack steeds' id blocks.
unsafe fn find_free(rt: &Runtime) -> Vec<Free> {
    // Also under a monarch without a player: the others would show a steed the host hides.
    let ridden: Vec<Ptr> = np::host_monarchs(rt).into_iter().filter_map(|m| steed_of(rt, m)).collect();
    let mut out = Vec::new();
    for d in content::shared_defs() {
        for net in (0..content::SLOTS).map(|s| content::net_id(&d, s) as i16) {
            let Some(st) = steed_under(rt, net).filter(|s| !ridden.contains(s) && field_i32(rt, *s, "steedType") == Some(d.mod_type)) else { continue };
            if let Some(x) = crate::coop::pos_x(rt, st) {
                out.push(Free { id: content::id_of(&d), net, x });
            }
        }
    }
    out
}

/// The live steed registered under a net id.
unsafe fn steed_under(rt: &Runtime, net: i16) -> Option<Ptr> {
    let go = np::object_for_id(rt, net).filter(|g| crate::overlay::alive(rt, *g))?;
    np::component(rt, go, crate::coop::ACS, "", "Steed", false).ok()
}

/// Host: a monarch for `slot` (Pk) was just cloned from P2 and its player is about to join. It
/// gets the steed that player left on, or the default horse if it copied P2's pack steed.
pub unsafe fn on_new_monarch(rt: &Runtime, slot: u8, monarch: Ptr) {
    if !content::shared_live() || content::part(rt) != Part::Host {
        return;
    }
    let Some((_, s)) = shown(rt, monarch) else { return };
    let name = np::slot_names().get(&slot).cloned().unwrap_or_default();
    let kept = with(|x| x.memory.remove(&name)).and_then(|id| content::def_of_id(&id)).map(|d| d.mod_type);
    let Some(ty) = kept.or_else(|| s.id.as_ref().and_then(|_| content::steed_type_by_name(rt, DEFAULT_STEED))) else { return };
    if ty == s.ty && s.id.is_none() {
        return;
    }
    match give(rt, slot, monarch, ty, None) {
        Ok(_) => info!("steeds: slot {slot} ({name}) starts on steed type {ty} ({})", if kept.is_some() { "the one it left on" } else { "not on a copy of P2's pack steed" }),
        Err(e) => error_once(format!("slot {slot}: {e}")),
    }
}

/// Host, `debug.grant_steed`: the monarch of `slot` rides a new steed of `ty` on every screen.
pub unsafe fn grant(rt: &Runtime, slot: u8, ty: i32) -> Result<i32, String> {
    let m = np::seen_monarchs(rt).into_iter().find(|m| m.slot == slot).ok_or_else(|| format!("no player in slot {slot}"))?;
    give(rt, slot, m.monarch as Ptr, ty, None)
}

// ------------------------------------------------------------------ client

unsafe fn tick_client(rt: &Runtime, now: u64) {
    for (from, b) in with(|x| std::mem::take(&mut x.inbox)) {
        match decode(&b) {
            Some((t, f)) if from == kmp_net::HOST_PEER => with(|x| (x.table, x.free) = (t, f)),
            _ => warn!("steeds: malformed steed table from peer {from} ignored"),
        }
    }
    let table = with(|x| x.table.clone());
    // The host lists a slot once its player caught up. Until we are in the list, the monarchs
    // here may still be those of the campaign we came from.
    let Some(me) = np::client_slot() else { return };
    if !table.iter().any(|r| r.slot == me) || !crate::coop::is_client(rt) {
        return;
    }
    for m in np::seen_monarchs(rt) {
        let Some(mut want) = table.iter().find(|r| r.slot == m.slot).cloned() else { continue };
        let p = m.monarch as Ptr;
        // A monarch without a steed is wrong too (type -1), once the host enforces the slot.
        let (st, s) = shown(rt, p).map(|(st, s)| (Some(st), s)).unwrap_or((None, Shown { ty: -1, id: None }));
        let net = np::sigma(me, want.net);
        if want.id.is_empty() && wrong(&want, &s) {
            // A host-only pack's base may be missing in this biome: the game's stand-in is right.
            want.ty = steed_for(rt, want.ty).map_or(want.ty, |p| p.1);
        }
        if !wrong(&want, &s) {
            with(|x| x.wait.remove(&m.slot));
            let Some(st) = st.filter(|_| s.id.is_some() && want.net >= 0) else { continue };
            if np::net_id_of(rt, st) != Some(net) {
                // Right steed, other id (the host's changed, or ours was never registered).
                let was = np::net_id_of(rt, st);
                let r = take_id(rt, net, st).and_then(|_| if was.is_some() { np::rename(rt, st, net).map(|_| ()) } else { np::register(rt, st, net) });
                info!("steeds: slot {} steed registered as {net} (was {was:?}): {r:?}", m.slot);
            }
            continue;
        }
        let known = st.is_none() || want.net >= 0 && np::object_for_id(rt, net).is_some_and(|g| crate::overlay::alive(rt, g));
        let due = with(|x| match x.wait.get(&m.slot) {
            Some((r, at)) if *r == want => now >= *at,
            _ => {
                let wait = if known { SETTLE_MS } else { 0 };
                x.wait.insert(m.slot, (want.clone(), now + wait));
                !known
            }
        });
        if !due {
            continue;
        }
        let ty = if want.id.is_empty() { Some(want.ty).filter(|t| *t >= 0) } else { content::mod_type_by_name(&want.id) };
        let r = match ty {
            Some(ty) => give(rt, m.slot, p, ty, (want.net >= 0).then_some(net)),
            None => Err(format!("steed '{}' ({}) is not known here", want.id, want.ty)),
        };
        match r {
            Ok(_) => info!("steeds: slot {} now rides {} (type {}), as on the host", m.slot, if want.id.is_empty() { "its vanilla steed" } else { &want.id }, ty.unwrap_or(-1)),
            Err(e) => {
                with(|x| x.wait.insert(m.slot, (want.clone(), now + RETRY_MS)));
                error_once(format!("slot {}: {e}", m.slot));
            }
        }
    }
    make_missing(rt, now);
}

/// Client: makes the host's free pack steeds that are missing here, as the game does for a steed
/// the host tells it about: the steed at its place, registered under its id.
unsafe fn make_missing(rt: &Runtime, now: u64) {
    for f in with(|x| x.free.clone()) {
        if steed_under(rt, f.net).is_some() {
            with(|x| x.lack.remove(&f.net));
            continue;
        }
        if now < with(|x| *x.lack.entry(f.net).or_insert(now + LACK_MS)) {
            continue;
        }
        with(|x| x.lack.insert(f.net, now + RETRY_MS));
        let r = (|| -> Result<(), String> {
            let d = content::def_of_id(&f.id).ok_or("not known here")?;
            let t = content::template_of(rt, &d).ok_or("no template")?;
            let st = np::instantiate(rt, t)?;
            // Height and depth are the prefab's own, as when the game makes a steed the host sent.
            let tr = get_obj(rt, st, "get_transform").ok_or("transform")?;
            let mut v = rt.unbox::<[f32; 3]>(invoke_inst(rt, tr, "get_position", &mut [])?).ok_or("position")?;
            v[0] = f.x;
            invoke_inst(rt, tr, "set_position", &mut [v.as_mut_ptr() as *mut c_void])?;
            take_id(rt, f.net, st).and_then(|_| np::register(rt, st, f.net)).inspect_err(|_| discard(rt, st))
        })();
        match r {
            Ok(()) => info!("steeds: free {} made at x {:.1}, net id {}, as on the host", f.id, f.x, f.net),
            Err(e) => error_once(format!("free {}: {e}", f.id)),
        }
    }
}

fn error_once(e: String) {
    let new = with(|x| {
        x.errors += 1;
        x.last_error.replace(e.clone()).as_ref() != Some(&e)
    });
    if new {
        warn!("steeds: {e}");
    }
}

// ------------------------------------------------------------------ the swap

/// Frees `net` on a client: a dead or other object still registered under it goes out of the table.
unsafe fn take_id(rt: &Runtime, net: i16, keep: Ptr) -> Result<(), String> {
    let Some(go) = np::object_for_id(rt, net) else { return Ok(()) };
    if !crate::overlay::alive(rt, go) || get_obj(rt, keep, "get_gameObject") == Some(go) {
        return Ok(());
    }
    let tr = get_obj(rt, go, "get_transform").ok_or("transform")?;
    np::deregister(rt, tr).map(|_| ()).ok_or_else(|| format!("net id {net} is taken"))
}

/// Takes a steed this mod just made out of the world again.
unsafe fn discard(rt: &Runtime, steed: Ptr) {
    if let Some(go) = get_obj(rt, steed, "get_gameObject") {
        crate::overlay::destroy(rt, go);
    }
}

/// The prefab the game has for `ty` in this biome, and its type (another one when it lacks `ty`).
unsafe fn steed_for(rt: &Runtime, ty: i32) -> Result<(Ptr, i32), String> {
    let assets = content::cur_biome_assets(rt).ok_or("no biome assets")?;
    let mut t = ty;
    let prefab = invoke_inst(rt, assets, "GetSteedByType", &mut [&mut t as *mut i32 as *mut c_void]).ok().filter(|p| !p.is_null()).ok_or("GetSteedByType gave nothing")?;
    Ok((prefab, field_i32(rt, prefab, "steedType").unwrap_or(-1)))
}

/// Puts `monarch` on a new steed of `ty`. `net` (clients): the id the host has it under; on the
/// host `Player.Ride` registers it (content.rs `h_code`, nplayer.rs `h_steedcode`).
unsafe fn give(rt: &Runtime, slot: u8, monarch: Ptr, ty: i32, net: Option<i16>) -> Result<i32, String> {
    let (prefab, got) = steed_for(rt, ty)?;
    if got != ty {
        return Err(format!("this biome has no steed of type {ty} (the game offers type {got} instead)"));
    }
    let client = content::part(rt) == Part::Client;
    let clone = np::is_clone(monarch);
    let old = steed_of(rt, monarch);
    let pos = get_obj(rt, monarch, "get_transform").and_then(|t| invoke_inst(rt, t, "get_position", &mut []).ok()).and_then(|b| rt.unbox::<[f32; 3]>(b));
    // A steed already registered under the id and of the right type (a roaming one) is the one.
    let there = net
        .and_then(|n| steed_under(rt, n))
        .filter(|s| Some(*s) != old && field_i32(rt, *s, "steedType") == Some(ty) && !ridden(rt).iter().any(|r| r.0 == *s));
    let new = match there {
        Some(s) => s,
        None => np::instantiate(rt, prefab)?,
    };
    if let (Some(mut v), Some(tr)) = (pos, get_obj(rt, new, "get_transform")) {
        let _ = invoke_inst(rt, tr, "set_position", &mut [v.as_mut_ptr() as *mut c_void]);
    }
    // The new steed was already here, so its rider paid for it, and the game leaves the old one
    // free. Only a pack steed: it was mounted by the game's own Ride, also on a clone.
    // (A copy a clone started on has no id of the pack steeds' range.)
    let frees_old = there.is_some() && old.and_then(|o| np::net_id_of(rt, o)).is_some_and(pack_net);
    // Seen live on a joiner: the game put two monarchs on one steed (two steeds of a type this
    // biome lacks fall back to the same horse). The other rider keeps it.
    let double = old.is_some_and(|o| ridden(rt).iter().filter(|r| r.0 == o).count() > 1);
    if (clone || double) && !frees_old {
        // A clone's first steed never ran the game's own mount: `Steed.SetMode` throws on it when
        // Ride dismounts it. It leaves here instead, and Ride sees a monarch without a steed.
        if let Some(o) = old {
            if let Some(a) = crate::coop::field_addr(rt, monarch, "_steed") {
                rt.set_ref_field(monarch, a, std::ptr::null_mut());
            }
            if !double {
                np::deregister(rt, o);
            }
            if let Some(go) = get_obj(rt, o, "get_gameObject").filter(|_| !double) {
                let mut off: u8 = 0;
                let _ = invoke_inst(rt, go, "SetActive", &mut [&mut off as *mut u8 as *mut c_void]);
                crate::overlay::destroy(rt, go);
            }
        }
    }
    if let (Some(n), None) = (net, there) {
        if let Err(e) = take_id(rt, n, new).and_then(|_| np::register(rt, new, n)) {
            // Tried again later: this one must not stay in the world.
            discard(rt, new);
            return Err(e);
        }
    }
    let mut replace: u8 = !frees_old as u8;
    // The campaign keeps one ridden steed each for P1 and P2, and only on the host.
    let mut apply: u8 = (!client && !clone) as u8;
    invoke_inst(rt, monarch, "Ride", &mut [new, &mut replace as *mut u8 as *mut c_void, &mut apply as *mut u8 as *mut c_void]).map_err(|e| format!("Player.Ride: {e}"))?;
    if clone {
        // Driven by its player's own messages, like the rest of the clone.
        for ps in np::components_in_children(rt, get_obj(rt, new, "get_gameObject").unwrap_or(std::ptr::null_mut()), "PositionSync") {
            let (mut send, mut rb) = (0u8, 1u8);
            let _ = invoke_inst(rt, ps, "SetLocalSyncState", &mut [&mut send as *mut u8 as *mut c_void, &mut rb as *mut u8 as *mut c_void]);
        }
    } else if let Some(o) = old.filter(|o| *o != new && !double && !frees_old) {
        // Ride destroys the replaced steed at the end of the frame; its id is free from now on.
        np::deregister(rt, o);
    }
    let after = field_ptr(rt, monarch, "_steed").and_then(|s| field_i32(rt, s, "steedType")).unwrap_or(-1);
    with(|x| {
        x.swaps += 1;
        if !client {
            x.enforce.insert(slot);
            x.next = 0;
        }
    });
    info!("steeds: slot {slot} steed type {:?} -> {after}, net id {:?} (clone {clone})", old.and_then(|o| field_i32(rt, o, "steedType")), np::net_id_of(rt, new));
    if after != ty {
        return Err(format!("Player.Ride ran but the monarch rides type {after}, not {ty}"));
    }
    Ok(after)
}

/// A clone is about to be destroyed because its player left. A steed of the world it had paid for
/// stays in the world, where the player got off; its own horse and a pack steed go with it.
pub unsafe fn leave_behind(rt: &Runtime, clone: Ptr, name: &str) {
    let Some(st) = steed_of(rt, clone) else { return };
    let Some(net) = np::net_id_of(rt, st).filter(|n| !pack_net(*n) && np::block_owner(*n).is_none()) else { return };
    let r = (|| -> Result<(), String> {
        let t = get_obj(rt, st, "get_transform").ok_or("transform")?;
        // Where the game puts a steed its rider gets off: beside the rider (a clone is at the root).
        let up = get_obj(rt, clone, "get_transform").and_then(|c| get_obj(rt, c, "get_parent")).unwrap_or(std::ptr::null_mut());
        invoke_inst(rt, t, "SetParent", &mut [up])?;
        let mut free = 0i32;
        invoke_inst(rt, st, "SetMode", &mut [&mut free as *mut i32 as *mut c_void, std::ptr::null_mut()])?;
        invoke_inst(rt, st, "ClearRiderVisual", &mut []).map(|_| ())?;
        rt.set_ref_field(clone, crate::coop::field_addr(rt, clone, "_steed").ok_or("_steed")?, std::ptr::null_mut());
        Ok(())
    })();
    info!("steeds: {name} leaves its steed {net} in the world: {r:?}");
}

/// `content.packs` `co_op`.
pub unsafe fn status_json(rt: &Runtime) -> Json {
    let steeds: Vec<Json> = np::seen_monarchs(rt)
        .into_iter()
        .filter_map(|m| {
            let (st, s) = shown(rt, m.monarch as Ptr)?;
            Some(Json::obj().with("slot", m.slot as i64).with("local", m.local).with("type", s.ty).with("id", s.id).with("net_id", np::net_id_of(rt, st).map(|n| n as i64)))
        })
        .collect();
    with(|x| {
        Json::obj()
            .with("steeds", steeds)
            .with("host_table", x.table.iter().map(|r| Json::obj().with("slot", r.slot as i64).with("id", r.id.as_str()).with("type", r.ty).with("net_id", r.net as i64).with("enforce", r.enforce)).collect::<Vec<_>>())
            .with("free", x.free.iter().map(|f| Json::obj().with("id", f.id.as_str()).with("net_id", f.net as i64).with("x", f.x as f64)).collect::<Vec<_>>())
            .with("remembered", x.memory.iter().map(|(n, i)| Json::obj().with("name", n.as_str()).with("id", i.as_str())).collect::<Vec<_>>())
            .with("swaps", x.swaps)
            .with("errors", x.errors)
            .with("last_error", x.last_error.clone())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(slot: u8, id: &str, ty: i32, enforce: bool) -> Row {
        Row { slot, id: id.into(), ty, net: 100 + slot as i16, enforce }
    }

    #[test]
    fn the_table_round_trips_and_bad_ones_are_refused() {
        let t = vec![row(0, "steeds-extra/grey_warhorse", -1, true), row(1, "", 9, false), row(11, "", 34, true)];
        let f = vec![Free { id: "a/b".into(), net: 101, x: -12.5 }];
        let b = encode(&t, &f);
        assert_eq!(decode(&b), Some((t.clone(), f)));
        assert_eq!(decode(&encode(&[], &[])), Some((vec![], vec![])));
        let free = |net, x| decode(&encode(&[], &[Free { id: "a/b".into(), net, x }]));
        assert!(free(699, 0.0).is_some() && free(700, 0.0).is_none() && free(99, 0.0).is_none(), "only pack steed ids");
        assert!(free(101, f32::NAN).is_none() && free(101, 1e9).is_none());
        for cut in 0..b.len() {
            assert_eq!(decode(&b[..cut]), None, "cut at {cut}");
        }
        assert_eq!(decode(&[b.clone(), vec![0]].concat()), None, "trailing bytes");
        assert_eq!(decode(&[vec![9], b[1..].to_vec()].concat()), None, "other version");
        assert_eq!(decode(&encode(&[row(1, "", 9, false), row(1, "a/b", -1, true)], &[])), None, "a slot twice");
        assert_eq!(decode(&encode(&[row(12, "", 9, false)], &[])), None, "no such slot");
    }

    #[test]
    fn a_steed_of_a_pack_only_the_host_has_is_its_base_to_the_others() {
        let toml = "[entry]\nkey = \"grey\"\ntype = \"steed\"\n[base]\nprefab = \"P1Warhorse\"\n[look]\nbody = \"P1Warhorse\"\n";
        let mut d = content::parse_steed("p", "grey", toml).unwrap().unwrap();
        (d.base_type, d.mod_type) = (7, 100);
        let s = Shown { ty: 100, id: Some("p/grey".into()) };
        assert_eq!(for_peers(s.clone(), Some(d.clone())), Shown { ty: 7, id: None });
        d.shared = true;
        assert_eq!(for_peers(s.clone(), Some(d)), s);
        assert_eq!(for_peers(Shown { ty: 9, id: None }, None), Shown { ty: 9, id: None });
    }

    #[test]
    fn only_pack_steeds_and_enforced_slots_are_corrected() {
        let vanilla = |ty| Shown { ty, id: None };
        let pack = |id: &str| Shown { ty: 100, id: Some(id.into()) };
        assert!(wrong(&row(0, "a/b", -1, true), &vanilla(7)));
        assert!(wrong(&row(0, "a/b", -1, true), &pack("a/c")));
        assert!(!wrong(&row(0, "a/b", -1, true), &pack("a/b")));
        // A puppet cloned from a monarch on a pack steed shows a copy of it.
        assert!(wrong(&row(2, "", 9, false), &pack("a/b")));
        // Vanilla steeds are the game's business until the host changed the slot's steed.
        assert!(!wrong(&row(2, "", 9, false), &vanilla(34)));
        assert!(wrong(&row(2, "", 9, true), &vanilla(34)));
        assert!(!wrong(&row(2, "", 9, true), &vanilla(9)));
    }
}
