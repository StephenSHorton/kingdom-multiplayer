//! Vagrants (the game's `Beggar`) as the host moves them: who is there, taking one out of the world
//! and putting one back, through the game's own synced pool, so every machine sees the same people.
//!
//! What the game itself does, found in its code and live (docs/design/COINFALL-PASS-2.md §12):
//! - A vagrant with a `camp` walks around it. One without idles on the spot, and after `timeToCamp`
//!   (50 s) joins the nearest camp, unless `settler` is set: a settler walks to the castle and stays
//!   around it. The save keeps `settler` and never the camp. So a delivered vagrant is a settler.
//! - `Pool.Despawn` runs its `OnDisable`, which takes it off the kingdom's and the camp's lists.

use crate::coop::{invoke_inst, ACS};
use crate::debug::{call_bool, field_ptr, position};
use crate::il2cpp::{Ptr, Runtime};
use crate::json::Json;
use std::ffi::c_void;

/// One vagrant in the world.
#[derive(Clone, Copy, Debug)]
pub struct Vagrant {
    pub obj: Ptr,
    pub at: [f32; 3],
    pub camp: bool,
    pub settler: bool,
    /// Nothing else has a claim on it: no coin it runs for, no baker, no player leading it, no
    /// fright. Only these are picked up, so a hire under way is never cut off.
    pub free: bool,
}

unsafe fn flag(rt: &Runtime, o: Ptr, name: &str) -> bool {
    rt.get_field::<u8>(o, name).is_some_and(|b| b != 0)
}

pub unsafe fn all(rt: &Runtime) -> Vec<Vagrant> {
    let now = rt.class("UnityEngine.CoreModule.dll", "UnityEngine", "Time").and_then(|k| rt.method(k, "get_time", 0)).and_then(|m| rt.invoke(m, std::ptr::null_mut(), &mut []).ok()).and_then(|b| rt.unbox::<f32>(b)).unwrap_or(0.0);
    let set = |o: Ptr, f: &str| field_ptr(rt, o, f).is_some_and(|p| crate::overlay::alive(rt, p));
    crate::rules::find_objects(rt, "Beggar")
        .into_iter()
        .filter_map(|o| {
            let at = position(rt, o)?;
            let scared = rt.get_field::<f32>(o, "_scaredUntil").is_some_and(|t| t > now);
            let busy = scared || flag(rt, o, "_isEating") || set(o, "coin") || field_ptr(rt, o, "_unitController").is_some() || call_bool(rt, o, "get_hasFoundBaker") == Some(true) || call_bool(rt, o, "ShouldPlayerControl") == Some(true);
            Some(Vagrant { obj: o, at, camp: set(o, "camp"), settler: flag(rt, o, "settler"), free: !busy })
        })
        .collect()
}

/// Out of the world, on every machine.
pub unsafe fn take(rt: &Runtime, v: Ptr) -> Result<(), String> {
    let go = invoke_inst(rt, v, "get_gameObject", &mut [])?;
    if go.is_null() {
        return Err("no GameObject".into());
    }
    let mut sync = 1u8;
    let k = rt.class(ACS, "", "Pool").ok_or("Pool")?;
    let m = rt.methods_named(k, "Despawn", 2).into_iter().next().ok_or("Pool.Despawn")?;
    rt.invoke(m, std::ptr::null_mut(), &mut [go, &mut sync as *mut u8 as *mut c_void]).map(|_| ())
}

/// A new vagrant at `at`, on every machine. A settler waits at the castle; `home`: it belongs to the
/// nearest camp at once (the game would see to that after 50 s) and is frightened for a moment, so
/// it goes there.
pub unsafe fn put(rt: &Runtime, at: [f32; 3], settler: bool, home: bool) -> Result<Ptr, String> {
    let prefab = prefab(rt)?;
    let go = invoke_inst(rt, prefab, "get_gameObject", &mut [])?;
    let layer = crate::rules::managers_field(rt, "world").and_then(|w| invoke_inst(rt, w, "get_gameLayer", &mut []).ok()).filter(|p| !p.is_null()).ok_or("no game layer")?;
    let k = rt.class(ACS, "", "Pool").ok_or("Pool")?;
    let m = rt.methods_named(k, "SpawnGO", 7).into_iter().next().ok_or("Pool.SpawnGO")?;
    let (mut at, mut turn) = (at, [0.0f32, 0.0, 0.0, 1.0]);
    let (mut inst, mut pool, mut check) = (0u8, 0u8, 1u8);
    let b = |x: &mut u8| x as *mut u8 as *mut c_void;
    let new = rt.invoke(m, std::ptr::null_mut(), &mut [go, at.as_mut_ptr() as *mut c_void, turn.as_mut_ptr() as *mut c_void, layer, b(&mut inst), b(&mut pool), b(&mut check)])?;
    if new.is_null() {
        return Err("the pool gave nobody".into());
    }
    let v = crate::nplayer::component(rt, new, ACS, "", "Beggar", false)?;
    set_settler(rt, v, settler);
    // One out of the pool still points at the camp it had before (seen live): a settler would walk
    // back there.
    let camp = if home { nearest_camp(rt, at[0]) } else { None };
    if let Some(a) = crate::coop::field_addr(rt, v, "camp") {
        rt.set_ref_field(v, a, camp.unwrap_or(std::ptr::null_mut()));
    }
    if home {
        if camp.is_some() {
            let mut secs = 6.0f32;
            let _ = invoke_inst(rt, v, "Scare", &mut [&mut secs as *mut f32 as *mut c_void]);
        }
    }
    Ok(v)
}

pub unsafe fn prefab(rt: &Runtime) -> Result<Ptr, String> {
    let h = crate::rules::managers_field(rt, "holder").ok_or("no holder")?;
    invoke_inst(rt, h, "GetCharacterByTag", &mut [rt.new_string("Beggar")]).ok().filter(|p| !p.is_null()).ok_or("no vagrant prefab".into())
}

pub unsafe fn set_settler(rt: &Runtime, v: Ptr, on: bool) {
    if let Some(a) = crate::coop::field_addr(rt, v, "settler") {
        *(a as *mut u8) = on as u8;
    }
}

unsafe fn nearest_camp(rt: &Runtime, x: f32) -> Option<Ptr> {
    let k = crate::coop::kingdom(rt)?;
    let mut x = x;
    invoke_inst(rt, k, "GetClosestBeggarCamp", &mut [&mut x as *mut f32 as *mut c_void]).ok().filter(|p| crate::overlay::alive(rt, *p))
}

pub unsafe fn json(rt: &Runtime) -> Json {
    let v: Vec<Json> = all(rt).iter().map(|v| Json::obj().with("x", v.at[0] as f64).with("camp", v.camp).with("settler", v.settler).with("free", v.free)).collect();
    let mut m = Vec::new();
    for s in crate::players::players().seen(rt) {
        let p = s.monarch as Ptr;
        let steed = field_ptr(rt, p, "steed").or_else(|| invoke_inst(rt, p, "get_steed", &mut []).ok().filter(|x| !x.is_null()));
        let seat = steed.and_then(|d| invoke_inst(rt, d, "get_Passenger", &mut []).ok()).filter(|x| !x.is_null()).and_then(|t| position(rt, t));
        m.push(
            Json::obj()
                .with("slot", s.slot as u32)
                .with("x", position(rt, p).map(|a| a[0] as f64))
                .with("running", call_bool(rt, p, "get_isRunning"))
                .with("speed", crate::debug::call_f32(rt, p, "get_currentSpeed").map(|f| f as f64))
                .with("hermit", passenger(rt, p).is_some())
                .with("steed", steed.and_then(|d| crate::debug::field_i32(rt, d, "steedType")))
                .with("seat", seat.map(|a| a.iter().map(|f| Json::from(*f as f64)).collect::<Vec<_>>())),
        );
    }
    Json::obj().with("count", v.len()).with("monarchs", m).with("castle_x", super::game::castle_x(rt).map(|x| x as f64)).with("vagrants", v)
}

/// The hermit in a monarch's seat.
pub unsafe fn passenger(rt: &Runtime, monarch: Ptr) -> Option<Ptr> {
    invoke_inst(rt, monarch, "get_passenger", &mut []).ok().filter(|p| crate::overlay::alive(rt, *p))
}

/// Test only: `{op?: "put" | "take" | "landfall", x? | dx?, n?, settler?, home?}`.
pub fn cmd(req: &Json) -> Json {
    let Some(sh) = crate::shared() else { return super::fail("failed", "runtime not up") };
    let rt = &sh.rt;
    unsafe {
        let Some(op) = req.str("op") else { return json(rt) };
        if crate::coop::is_client(rt) {
            return super::fail("not_host", "only the host moves vagrants");
        }
        let Some(me) = crate::debug::local_monarch(rt).and_then(|m| position(rt, m)) else { return super::fail("failed", "no monarch") };
        let x = req.num("x").map(|x| x as f32).unwrap_or(me[0] + req.num("dx").unwrap_or(0.0) as f32);
        let n = req.num("n").unwrap_or(1.0).clamp(1.0, 12.0) as usize;
        let mut done = 0;
        let mut err = None;
        match op {
            "put" => {
                for i in 0..n {
                    match put(rt, [x + i as f32 * 0.4, me[1], me[2]], req.bool("settler") == Some(true), req.bool("home") == Some(true)) {
                        Ok(_) => done += 1,
                        Err(e) => err = Some(e),
                    }
                }
            }
            "take" => {
                let mut v = all(rt);
                v.sort_by(|a, b| (a.at[0] - x).abs().total_cmp(&(b.at[0] - x).abs()));
                for v in v.into_iter().take(n) {
                    match take(rt, v.obj) {
                        Ok(()) => done += 1,
                        Err(e) => err = Some(e),
                    }
                }
            }
            "landfall" => done = super::ragged::landfall(),
            _ => return super::fail("bad_args", "op: put | take | landfall"),
        }
        Json::obj().with("done", done).with("error", err)
    }
}
