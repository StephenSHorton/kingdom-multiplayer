//! Coinfall's reads and calls into the game (main thread only).

use crate::coop::{invoke_inst, kingdom, singleton, ACS};
use crate::debug::{call_bool, call_i32, clock, currency, field_ptr, local_monarch, position, wallet_of};
use crate::il2cpp::{Ptr, Runtime};
use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

/// Detours `class.method/argc` through the hook multiplexer. Priority 10: closer to the game than
/// the co-op layer's links, so their result (the test rig's held pay key) is what we see.
pub unsafe fn hook(rt: &Runtime, class: &str, method: &str, argc: i32, handler: usize, slot: &'static AtomicUsize) -> Result<(), String> {
    let m = rt.class(ACS, "", class).and_then(|k| rt.method(k, method, argc)).ok_or(format!("{class}.{method}/{argc} not found"))?;
    hook_method(rt, m, &format!("{class}.{method}"), handler, slot)
}

/// [`hook`] for one of several overloads.
pub unsafe fn hook_method(rt: &Runtime, m: Ptr, name: &str, handler: usize, slot: &'static AtomicUsize) -> Result<(), String> {
    let p = rt.method_pointer(m).filter(|p| rt.in_module(*p)).ok_or(format!("{name} has no code"))?;
    let hk = crate::detour::chain::register(p, crate::detour::chain::Link::wrap(super::ID, 10, handler, slot)).map_err(|e| format!("cannot hook {name}: {e}"))?;
    info!("coinfall: hooked {name} at GameAssembly+0x{:X} (stole {})", p - rt.base, hk.stolen);
    Ok(())
}

/// What the world looks like to the draft, read each poll.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Facts {
    /// `Director.TotalDaysInReign`: rises by one at every dawn, across islands.
    pub day: u32,
    pub night: bool,
    /// The Director's clock is running (false in the opening and during transitions).
    pub playing: bool,
    pub season: i32,
    pub red_moon: bool,
    pub land: i32,
    pub reign: i32,
}

pub unsafe fn facts(rt: &Runtime, campaign: Ptr) -> Option<Facts> {
    let m = singleton(rt, "Managers")?;
    let c = clock(rt)?;
    let d = field_ptr(rt, m, "director")?;
    let em = field_ptr(rt, m, "enemies");
    Some(Facts {
        day: c.reign_days?.max(0) as u32,
        night: c.night?,
        playing: call_bool(rt, d, "get_playing")?,
        season: c.season.unwrap_or(0),
        red_moon: em.and_then(|e| call_bool(rt, e, "get_isRedMoon")).unwrap_or(false),
        land: call_i32(rt, campaign, "get_CurrentLand")?,
        reign: rt.get_field::<i32>(campaign, "reign").unwrap_or(0),
    })
}

/// A session of any kind: ours, or the game's own Steam co-op, which runs without a kmp session
/// (`NetworkBigBoss.IsOnline`, the test the content and counter mods use too).
pub unsafe fn in_session(rt: &Runtime) -> bool {
    crate::modnet::role() != crate::modnet::Role::None
        || crate::coop::is_client(rt)
        || rt.call_static(ACS, "", "NetworkBigBoss", "get_IsOnline", &mut []).ok().and_then(|b| rt.unbox::<u8>(b)) == Some(1)
}

/// The game's own Steam co-op, which runs without a kmp session: no host of ours to ask.
pub unsafe fn foreign_session(rt: &Runtime) -> bool {
    crate::modnet::role() == crate::modnet::Role::None && in_session(rt)
}

/// The kingdom's borders (left, right).
pub(crate) unsafe fn borders(rt: &Runtime) -> Option<(f32, f32)> {
    let k = kingdom(rt)?;
    let side = |mut s: i32| invoke_inst(rt, k, "GetBorderSide", &mut [&mut s as *mut i32 as *mut c_void]).ok().and_then(|b| rt.unbox::<f32>(b));
    let (a, b) = (side(-1)?, side(1)?);
    Some((a.min(b), a.max(b)))
}

/// The local monarch stands inside the kingdom's borders.
pub unsafe fn at_home(rt: &Runtime) -> bool {
    let Some(x) = local_monarch(rt).and_then(|m| position(rt, m)).map(|p| p[0]) else { return false };
    borders(rt).is_some_and(|(a, b)| x >= a && x <= b)
}

pub unsafe fn purse(rt: &Runtime) -> (u32, u32) {
    let Some(w) = local_monarch(rt).and_then(|m| wallet_of(rt, m)) else { return (0, 0) };
    (currency(rt, w, 0).unwrap_or(0).max(0) as u32, currency(rt, w, 1).unwrap_or(0).max(0) as u32)
}

/// Coins this mod took from the local purse (drafts, rooks, levies): none of them paid a build.
pub static C_CHARGED: AtomicU64 = AtomicU64::new(0);

/// Takes coins and gems from the local purse; false (and nothing taken) when it holds too few.
pub unsafe fn charge(rt: &Runtime, coins: u32, gems: u32) -> bool {
    let (c, g) = purse(rt);
    if c < coins || g < gems {
        return false;
    }
    let Some(w) = local_monarch(rt).and_then(|m| wallet_of(rt, m)) else { return false };
    for (ty, n) in [(0i32, coins), (1, gems)] {
        if n > 0 {
            let (mut t, mut n) = (ty, n as i32);
            let _ = invoke_inst(rt, w, "RemoveCurrency", &mut [&mut t as *mut i32 as *mut c_void, &mut n as *mut i32 as *mut c_void]);
        }
    }
    C_CHARGED.fetch_add(coins as u64, Ordering::Relaxed);
    let (c2, g2) = purse(rt);
    (c2, g2) == (c - coins, g - gems)
}

/// Puts coins and gems into the local purse: a refused payment back, or a reward too big to drop.
pub unsafe fn put(rt: &Runtime, coins: u32, gems: u32) -> bool {
    let Some(w) = local_monarch(rt).and_then(|m| wallet_of(rt, m)) else { return false };
    let mut ok = true;
    for (ty, n) in [(0i32, coins), (1, gems)] {
        if n > 0 {
            let (mut t, mut n) = (ty, n as i32);
            ok &= invoke_inst(rt, w, "AddCurrency", &mut [&mut t as *mut i32 as *mut c_void, &mut n as *mut i32 as *mut c_void]).is_ok();
        }
    }
    ok
}

/// The bag's own upgrade sparkle on the local purse (a top-up paid, COINFALL-PASS-2 §1.4).
pub unsafe fn sparkle(rt: &Runtime) {
    let Some(bag) = local_monarch(rt).and_then(|m| invoke_inst(rt, m, "GetCurrencyBag", &mut []).ok()).filter(|b| !b.is_null()) else { return };
    let _ = invoke_inst(rt, bag, "PlayUpgradeEffect", &mut []);
}

/// The castle's x.
pub unsafe fn castle_x(rt: &Runtime) -> Option<f32> {
    let k = kingdom(rt)?;
    invoke_inst(rt, k, "get_castle", &mut []).ok().filter(|p| !p.is_null()).and_then(|c| position(rt, c)).map(|p| p[0])
}

/// A reward larger than this is paid straight into the purse (a late reign's coins a dawn).
const MAX_DROPPED: u32 = 12;
pub static C_COINS: AtomicU64 = AtomicU64::new(0);
pub static C_GEMS: AtomicU64 = AtomicU64::new(0);

/// Drops coins or gems above a place, the way the game spawns them. Returns how many fell and how
/// many were too many to drop: the caller puts those into the player's purse.
pub unsafe fn spawn(rt: &Runtime, gem: bool, n: u32, at: [f32; 3]) -> Result<(u32, u32), String> {
    let k = rt.class(ACS, "", "CurrencyManagerExt").ok_or("CurrencyManagerExt")?;
    let m = rt.methods_named(k, "SpawnCurrency", 4).into_iter().find(|m| !(rt.api.il2cpp_method_is_generic)(*m)).ok_or("SpawnCurrency")?;
    let mut done = 0;
    for i in 0..n.min(MAX_DROPPED) {
        let mut ty = gem as i32;
        // Spread over a unit so they do not fall as one.
        let mut pos = [at[0] + (i as f32 - (n.min(MAX_DROPPED) - 1) as f32 / 2.0) * 0.15, at[1] + 1.5, at[2]];
        let mut rot = [0.0f32, 0.0, 0.0, 1.0];
        let c = rt.invoke(m, std::ptr::null_mut(), &mut [&mut ty as *mut i32 as *mut c_void, pos.as_mut_ptr() as *mut c_void, rot.as_mut_ptr() as *mut c_void, std::ptr::null_mut()])?;
        if !c.is_null() {
            done += 1;
        }
    }
    let rest = n - n.min(MAX_DROPPED);
    if gem { &C_GEMS } else { &C_COINS }.fetch_add((done + rest) as u64, Ordering::Relaxed);
    Ok((done, rest))
}

/// Fields someone is farming right now.
pub unsafe fn working_farmlands(rt: &Runtime) -> u32 {
    crate::rules::find_objects(rt, "Farmland").into_iter().filter(|f| crate::coop::get_bool(rt, *f, "_isFarmed") == Some(true)).count() as u32
}

/// `Farmland.EmpowerFarmland` on every field, or the one nearest `x`.
pub unsafe fn empower(rt: &Runtime, nearest: Option<f32>) -> u32 {
    let mut fields = crate::rules::find_objects(rt, "Farmland");
    if let Some(x) = nearest {
        fields.retain(|f| crate::coop::get_bool(rt, *f, "isEmpowered") == Some(false));
        let d = |f: &Ptr| position(rt, *f).map(|p| (p[0] - x).abs()).unwrap_or(f32::MAX);
        fields.sort_by(|a, b| d(a).total_cmp(&d(b)));
        fields.truncate(1);
    }
    let mut n = 0;
    for f in fields {
        let mut points: u8 = 1;
        if invoke_inst(rt, f, "EmpowerFarmland", &mut [&mut points as *mut u8 as *mut c_void]).is_ok() {
            n += 1;
        }
    }
    n
}

/// Saddle Full: the local monarch's steed is rested.
pub unsafe fn rest_steed(rt: &Runtime) {
    let Some(s) = local_monarch(rt).and_then(|m| field_ptr(rt, m, "_steed")) else { return };
    let mut full = 1.0f32;
    let _ = invoke_inst(rt, s, "set_Stamina", &mut [&mut full as *mut f32 as *mut c_void]);
}

/// Statues active in this campaign (`CampaignSaveData.GetDeityStatus` = Activated), for gates.
pub unsafe fn statues(rt: &Runtime) -> std::collections::BTreeSet<kmp_coinfall::card::Deity> {
    use kmp_coinfall::card::Deity::*;
    const ACTIVATED: i32 = 2;
    [Archer, Worker, Knight, Farmer, Time, Pike, Javelin]
        .into_iter()
        .enumerate()
        .filter(|(i, _)| {
            let mut d = *i as i32;
            rt.call_static(ACS, "", "CampaignSaveData", "GetDeityStatus", &mut [&mut d as *mut i32 as *mut c_void, std::ptr::null_mut()]).ok().and_then(|b| rt.unbox::<i32>(b)) == Some(ACTIVATED)
        })
        .map(|(_, d)| d)
        .collect()
}
