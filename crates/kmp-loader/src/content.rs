//! `content` mod (ECOSYSTEM mod 3c): content packs, single player and kmp co-op sessions.
//!
//! A pack (`packs/<id>/`, docs/design/PACKS.md) is read from `%KMP_PACKS%`, `<mod home>/packs`
//! and `<dll folder>/kmp-packs`. A steed entry becomes a hidden template: a clone of the base
//! prefab made under an inactive holder (so `Awake` never runs on it), with the pack's colours
//! and stats written into its `Steed` fields and its own `SteedType` (100 + its index in the
//! sorted (pack, key) list). A steed made from the template runs the game's own `Awake`, which
//! hands the colours to the renderer (decision 19: the vanilla body, recoloured at runtime).
//!
//! Saves only ever hold vanilla values (ECOSYSTEM 2.6): hooks map the mod type to the base type
//! wherever it would index a campaign array or reach a save. A roaming mod steed is saved as its
//! base with a name marker (`[kmp:<pack>/<key>]` on its GameObject, copied into
//! `ObjectData.name`), which `IslandSaveData.TryCreateOrFind` turns back into the mod steed. A
//! ridden steed is rebuilt by the campaign (`CampaignSaveData.ApplyAppearance`), so a sidecar
//! records which player rode which mod steed, written after the game's own save. It is keyed by
//! the core's campaign id (`<home>/sidecar/content/k<id>.json`, sidecar.rs), so a slot shift after
//! a delete, a restart or a new campaign in a reused slot never hands a steed to another campaign,
//! and a deleted campaign's file goes with it. The old slot-keyed file
//! (`<save folder>/kmp/content/ridden.toml`, `c<slot>.p<player>`) is moved over at first sight of
//! each slot's campaign. With the mod or pack removed, everything loads as the base steed.
//!
//! In a kmp session every peer runs the host's `client_required` packs (packnet.rs), so all of
//! them derive the same steed types and build the same templates: the *active set* is the boot
//! set in single player and on a host (only its `client_required` entries may be created in a
//! session), and the session set on a joiner. steeds.rs keeps every player's ridden steed the same
//! on every screen. In the game's own Steam co-op (no kmp session) nothing is created and the
//! safety mappings (mod type -> base) are all that runs. The hooks go in when the first usable
//! entry appears, at boot or when a host's packs arrive.
//!
//! Probes (read-only, ECOSYSTEM 3a live part): `probe_steeds` lists every steed prefab's
//! abilities, look fields and material; `probe_recolor` reads the ridden steed's recolour state
//! and the raw colours of its current sprite. `recolor_test` (test only) sets one recolour
//! channel on the ridden steed's renderer, for the key-rule screenshots.

use crate::coop::{field_addr, invoke_inst, lock, ACS};
use crate::ctl::{self, Command};
use crate::il2cpp::{Ptr, Runtime};
use crate::json::Json;
use std::cell::Cell;
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
use std::sync::Mutex;

macro_rules! tramp {
    ($slot:ident, $ty:ty) => {
        std::mem::transmute::<usize, $ty>($slot.load(Ordering::Acquire))
    };
}

pub const ID: &str = "content";
const CORE: &str = "UnityEngine.CoreModule.dll";

pub struct ContentMod;

/// Set once at least one pack entry was usable and the hooks went in.
static PACKS_LIVE: AtomicBool = AtomicBool::new(false);

/// Whether the pack hooks are installed (at least one entry was usable, at boot or in a session).
pub fn packs_live() -> bool {
    PACKS_LIVE.load(Ordering::Acquire)
}

impl crate::mods::Mod for ContentMod {
    fn id(&self) -> &'static str {
        ID
    }
    /// Never in the code-mods list: the packs themselves are the check. After the kmp WELCOME
    /// the host offers its `client_required` packs (id, version, content hash) and a joiner
    /// downloads what it lacks; a pack set that cannot be matched is refused there with the
    /// `ModsMismatch` path (packnet.rs). So a player with no packs, or with `content` on only
    /// for its probes (a ctl port), never refuses or is refused by anyone over `content` alone.
    fn in_handshake(&self) -> bool {
        false
    }
    unsafe fn on_load(&self, cx: &crate::mods::LoadCx) -> Result<crate::mods::Loaded, String> {
        use crate::mods::Loaded;
        if !cx.layout_ok {
            return Ok(Loaded::Off("MethodInfo layout check failed".into()));
        }
        let dirs = pack_dirs();
        let (packs, defs, bundles) = load_packs_with(&dirs, |id| cx.cfg.pack_enabled(id));
        for p in &packs {
            match (&p.error, &p.hash) {
                (None, Some(h)) => info!("content: pack {} {} ({}, {} bytes, hash {})", p.id, p.version, p.multiplayer, p.bytes, &crate::packfiles::hex(h)[..16]),
                (Some(e), _) => warn!("content: pack {} not loaded: {e}", p.id),
                _ => {}
            }
        }
        for d in &defs {
            match &d.skipped {
                None => info!("content: steed {}/{} '{}' = SteedType {} (base {}), net id {}", d.pack, d.key, d.name, d.mod_type, d.base, net_id(d, 0)),
                Some(why) => info!("content: steed {}/{} not loaded: {why}", d.pack, d.key),
            }
        }
        {
            let mut r = lock(&REG);
            r.dirs = dirs.iter().map(|d| d.display().to_string()).collect();
            r.packs = packs;
            r.defs = defs;
            r.bundles = bundles;
            r.dirty = false;
        }
        // With nothing usable it is on with nothing hooked: a joiner receives a host's packs only
        // with `content` on (packnet.rs), and the probes stay available.
        activate(cx.rt);
        Ok(Loaded::On)
    }
    unsafe fn on_tick(&self, rt: &Runtime) {
        refresh(rt);
        tick_sidecar(rt);
        for (from, b) in crate::modnet::take_reliable(ID) {
            if crate::gun::is_word(&b) {
                crate::gun::hear(from, &b);
            } else {
                crate::steeds::hear(from, b);
            }
        }
        crate::steeds::tick(rt);
        if crate::layer::has_layers() {
            let riders = crate::steeds::riders(rt);
            crate::gun::tick(rt, &riders);
            crate::layer::tick(rt, &riders.iter().map(|r| (r.steed, r.local)).collect::<Vec<_>>());
        }
    }
    fn register_commands(&self) {
        register_commands();
    }
}

/// Makes the active set usable: resolves base types, loads the weapon layers and, the first time
/// an entry is usable (at boot or when a host's packs arrive), installs the hooks. Main thread.
unsafe fn activate(rt: &Runtime) {
    let (names, session) = {
        let r = lock(&REG);
        (r.active().iter().map(|d| d.base.clone()).collect::<Vec<String>>(), r.session_defs.is_some())
    };
    let bases: Vec<Option<i32>> = names.iter().map(|n| steed_type_by_name(rt, n)).collect();
    let (layers, guns): (Vec<crate::layer::Loaded>, Vec<crate::gun::Gun>) = {
        let mut r = lock(&REG);
        // An unknown base skips that entry only (one bad pack must not take the others down).
        for (d, b) in r.active_mut().iter_mut().zip(bases) {
            if d.skipped.is_some() {
                continue;
            }
            match b {
                Some(t) => {
                    d.base_type = t;
                    BASE_OF[(d.mod_type - MOD_TYPE_BASE) as usize].store(t, Ordering::Release);
                }
                None => {
                    warn!("content: steed {}/{} not loaded: unknown base SteedType {}", d.pack, d.key, d.base);
                    d.skipped = Some(format!("unknown base SteedType {}", d.base));
                }
            }
        }
        let dirs: Vec<(String, String)> = if session { r.session.iter().map(|p| (p.id.clone(), p.dir.clone())).collect() } else { r.packs.iter().map(|p| (p.id.clone(), p.dir.clone())).collect() };
        let layers = r
            .active()
            .iter()
            .filter(|d| d.skipped.is_none())
            .filter_map(|d| {
                let lr = d.layer.as_ref()?;
                let dir = &dirs.iter().find(|p| p.0 == d.pack)?.1;
                crate::layer::load(Path::new(dir), &id_of(d), lr).map_err(|e| warn!("content: weapon layer {}: {e}", id_of(d))).ok()
            })
            .collect();
        let guns = r
            .active()
            .iter()
            .filter(|d| d.skipped.is_none())
            .filter_map(|d| {
                let dir = &dirs.iter().find(|p| p.0 == d.pack)?.1;
                load_gun(Path::new(dir), d).map_err(|e| warn!("content: gun {} does not fire: {e}", id_of(d))).ok()?
            })
            .collect();
        (layers, guns)
    };
    for l in &layers {
        info!("content: weapon layer {} for {} ({} sequences, sheet {}x{})", l.spec.id, l.id, l.spec.seqs.len(), l.img.w, l.img.h);
    }
    crate::layer::set_layers(rt, layers);
    for g in &guns {
        info!("content: gun {} for {} ({} rounds/s, range {} px, overheats after {} s, cools in {} s)", g.def.weapon, g.id, g.def.fire_rate, g.def.range_px, g.def.overheat_after_s, g.def.cool_s);
    }
    crate::gun::set_guns(guns);
    drop_templates(rt);
    let live = lock(&REG).active().iter().filter(|d| d.skipped.is_none()).count();
    if live == 0 {
        return;
    }
    if !PACKS_LIVE.swap(true, Ordering::AcqRel) {
        let n = install_hooks(rt);
        info!("content: {n} hooks");
    }
    info!("content: {live} steed(s) usable ({})", if session { "the host's packs, this session" } else { "installed packs" });
}

/// Activates the set again after it changed (a session's packs arrived, or the session ended).
/// Main thread; called every tick and by packnet.rs right after it stored the host's packs.
pub unsafe fn refresh(rt: &Runtime) {
    if std::mem::replace(&mut lock(&REG).dirty, false) {
        activate(rt);
    }
}

/// `pack/key`.
pub fn id_of(d: &SteedDef) -> String {
    format!("{}/{}", d.pack, d.key)
}

pub(crate) fn fail(code: &str, e: impl Into<String>) -> Json {
    Json::obj().with("ok", false).with("error", e.into()).with("code", code)
}

// ------------------------------------------------------------------ small il2cpp helpers

pub(crate) unsafe fn get_obj(rt: &Runtime, obj: Ptr, m: &str) -> Option<Ptr> {
    invoke_inst(rt, obj, m, &mut []).ok().filter(|p| !p.is_null())
}

pub(crate) unsafe fn obj_name(rt: &Runtime, obj: Ptr) -> Option<String> {
    invoke_inst(rt, obj, "get_name", &mut []).ok().and_then(|s| rt.read_string(s))
}

pub(crate) unsafe fn field_ptr(rt: &Runtime, obj: Ptr, name: &str) -> Option<Ptr> {
    field_addr(rt, obj, name).map(|a| *(a as *const Ptr)).filter(|p| !p.is_null())
}

pub(crate) unsafe fn field_i32(rt: &Runtime, obj: Ptr, name: &str) -> Option<i32> {
    field_addr(rt, obj, name).map(|a| *(a as *const i32))
}

unsafe fn field_color(rt: &Runtime, obj: Ptr, name: &str) -> Option<[f32; 4]> {
    field_addr(rt, obj, name).map(|a| *(a as *const [f32; 4]))
}

/// A Unity colour as `#rrggbb` (alpha appended when not opaque).
pub fn hex(c: [f32; 4]) -> String {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    if b(c[3]) == 255 {
        format!("#{:02x}{:02x}{:02x}", b(c[0]), b(c[1]), b(c[2]))
    } else {
        format!("#{:02x}{:02x}{:02x}{:02x}", b(c[0]), b(c[1]), b(c[2]), b(c[3]))
    }
}

/// `#rrggbb` (or `rrggbb`) to a Unity colour, alpha 1.
pub fn parse_hex(s: &str) -> Option<[f32; 4]> {
    let h = s.strip_prefix('#').unwrap_or(s);
    if h.len() != 6 || !h.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let v = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok().map(|b| b as f32 / 255.0);
    Some([v(0)?, v(2)?, v(4)?, 1.0])
}

unsafe fn resources_load(rt: &Runtime, path: &str) -> Result<Ptr, String> {
    let k = rt.class(CORE, "UnityEngine", "Resources").ok_or("UnityEngine.Resources not found")?;
    let load = rt.methods_named(k, "Load", 1).into_iter().find(|m| !(rt.api.il2cpp_method_is_generic)(*m)).ok_or("Resources.Load(string) not found")?;
    rt.invoke(load, std::ptr::null_mut(), &mut [rt.new_string(path)])
}

/// `SteedX.GetPrefabPath(type)`: the `Resources` path of a steed type's prefab.
unsafe fn prefab_path(rt: &Runtime, ty: i32) -> Option<String> {
    let mut t = ty;
    rt.call_static(ACS, "", "SteedX", "GetPrefabPath", &mut [&mut t as *mut i32 as *mut c_void]).ok().and_then(|s| rt.read_string(s))
}

/// `SteedType.Total` and the constant names by value.
unsafe fn steed_type_names(rt: &Runtime) -> (i32, Vec<(i32, String)>) {
    let Some(k) = rt.class(ACS, "", "SteedType") else { return (0, vec![]) };
    let total = rt.get_static_field::<i32>(k, "Total").unwrap_or(0);
    let mut out = Vec::new();
    for v in 0..total.max(0) {
        if let Some(name) = enum_name(rt, k, v) {
            out.push((v, name));
        }
    }
    (total, out)
}

/// `Enum.ToString()` of a boxed enum value of class `k`.
unsafe fn enum_name(rt: &Runtime, k: Ptr, v: i32) -> Option<String> {
    let boxed = (rt.api.il2cpp_object_new)(k);
    if boxed.is_null() {
        return None;
    }
    let p = (rt.api.il2cpp_object_unbox)(boxed) as *mut i32;
    if p.is_null() {
        return None;
    }
    *p = v;
    invoke_inst(rt, boxed, "ToString", &mut []).ok().and_then(|s| rt.read_string(s))
}

/// The steed component of a prefab or instance GameObject.
unsafe fn steed_of(rt: &Runtime, go: Ptr) -> Option<Ptr> {
    crate::nplayer::component(rt, go, ACS, "", "Steed", false).ok()
}

/// Abilities in the GameObject and its children (prefab assets: no Awake runs).
unsafe fn abilities_json(rt: &Runtime, go: Ptr) -> Vec<Json> {
    crate::nplayer::components_in_children(rt, go, "SteedAbility")
        .into_iter()
        .map(|a| {
            let class = rt.class_name_of(a);
            let on = get_obj(rt, a, "get_gameObject").and_then(|g| obj_name(rt, g));
            let mut j = Json::obj().with("class", class.as_str()).with("on", on);
            if class == "SpitSteedAbility" {
                let off = field_addr(rt, a, "_spitOffset").map(|p| *(p as *const [f32; 3]));
                let spit = field_ptr(rt, a, "_spitPrefab").and_then(|g| obj_name(rt, g));
                let ignore = field_addr(rt, a, "_ignoreAnimation").map(|p| *(p as *const u8) != 0);
                let force = field_addr(rt, a, "_useForce").map(|p| *(p as *const u8) != 0);
                j = j
                    .with("spit_prefab", spit)
                    .with("spit_offset", off.map(|v| Json::from(vec![Json::from(v[0] as f64), Json::from(v[1] as f64), Json::from(v[2] as f64)])))
                    .with("ignore_animation", ignore)
                    .with("use_force", force);
            }
            j
        })
        .collect()
}

/// Shader, keywords and recolour colours of a material.
pub(crate) unsafe fn material_json(rt: &Runtime, mat: Ptr) -> Json {
    let mut j = Json::obj().with("name", obj_name(rt, mat));
    if let Some(sh) = get_obj(rt, mat, "get_shader") {
        j = j.with("shader", obj_name(rt, sh));
    }
    let kw = invoke_inst(rt, mat, "IsKeywordEnabled", &mut [rt.new_string("RECOLOR_ON")]).ok().and_then(|b| rt.unbox::<u8>(b)).map(|v| v != 0);
    j = j.with("recolor_on", kw);
    if let Some(arr) = get_obj(rt, mat, "get_shaderKeywords") {
        let n = (rt.api.il2cpp_array_length)(arr) as usize;
        let mut kws = Vec::new();
        for i in 0..n.min(32) {
            let s = *((arr as usize + 0x20 + i * 8) as *const Ptr);
            if let Some(t) = rt.read_string(s) {
                kws.push(Json::from(t.as_str()));
            }
        }
        j = j.with("keywords", kws);
    }
    let k = (rt.api.il2cpp_object_get_class)(mat);
    let by_string = |name: &str| rt.methods_named(k, name, 1).into_iter().find(|m| rt.param_type_name(*m, 0) == "System.String");
    if let (Some(has), Some(get)) = (by_string("HasProperty"), by_string("GetColor")) {
        for p in ["_RecolorA", "_RecolorB", "_RecolorC", "_Overlay", "_OutlineColor"] {
            let present = rt.invoke(has, mat, &mut [rt.new_string(p)]).ok().and_then(|b| rt.unbox::<u8>(b)).is_some_and(|v| v != 0);
            if present {
                if let Some(v) = rt.invoke(get, mat, &mut [rt.new_string(p)]).ok().and_then(|b| rt.unbox::<[f32; 4]>(b)) {
                    j = j.with(p, hex(v));
                }
            }
        }
    }
    j
}

/// Look fields of a Steed component.
unsafe fn look_json(rt: &Runtime, steed: Ptr) -> Json {
    let mut j = Json::obj()
        .with("steed_type", field_i32(rt, steed, "steedType"))
        .with("recolor_to_coat_of_arms", field_addr(rt, steed, "recolorToCoatOfArms").map(|a| *(a as *const u8) != 0));
    for (k, f) in [("coat", "coatColor"), ("mane", "maneColor"), ("coat2", "coatColor2")] {
        j = j.with(k, field_color(rt, steed, f).map(hex));
    }
    if let Some(fx) = field_ptr(rt, steed, "_spriteFX") {
        j = j.with("fx", fx_json(rt, fx));
    }
    j
}

unsafe fn fx_json(rt: &Runtime, fx: Ptr) -> Json {
    let mut j = Json::obj();
    for (k, f) in [("recolor_a", "_recolorA"), ("recolor_b", "_recolorB"), ("recolor_c", "_recolorC")] {
        j = j.with(k, field_color(rt, fx, f).map(hex));
    }
    j = j.with("deviates", field_addr(rt, fx, "_deviatesFromSharedMaterial").map(|a| *(a as *const u8) != 0));
    if let Some(m) = field_ptr(rt, fx, "_sharedMaterial") {
        j = j.with("shared_material", material_json(rt, m));
    }
    if let Some(m) = field_ptr(rt, fx, "_instancedMaterial") {
        j = j.with("instanced_material", material_json(rt, m));
    }
    j
}

/// The SpriteRenderer of a GameObject's root (shared material and current sprite).
unsafe fn renderer_of(rt: &Runtime, go: Ptr) -> Option<Ptr> {
    crate::nplayer::component(rt, go, CORE, "UnityEngine", "SpriteRenderer", false).ok()
}

fn cmd_probe_steeds(req: &Json) -> Json {
    let Some(s) = crate::shared() else { return fail("failed", "runtime not up") };
    let rt = &s.rt;
    unsafe {
        let (total, names) = steed_type_names(rt);
        let only = req.str("type").map(|t| t.to_string());
        let mut list = Vec::new();
        let (mut spit, mut buff) = (Vec::new(), Vec::new());
        for (v, name) in &names {
            if only.as_deref().is_some_and(|o| o != name && o != v.to_string()) {
                continue;
            }
            let path = prefab_path(rt, *v);
            let mut j = Json::obj().with("type", *v).with("name", name.as_str()).with("path", path.clone());
            let go = path.as_deref().and_then(|p| resources_load(rt, p).ok()).filter(|g| !g.is_null());
            match go {
                None => j = j.with("loaded", false),
                Some(go) => {
                    j = j.with("loaded", true).with("prefab", obj_name(rt, go));
                    let ab = abilities_json(rt, go);
                    for a in &ab {
                        match a.str("class") {
                            Some("SpitSteedAbility") => spit.push(Json::from(name.as_str())),
                            Some("BuffUnitsSteedAbility") => buff.push(Json::from(name.as_str())),
                            _ => {}
                        }
                    }
                    j = j.with("abilities", ab);
                    if let Some(st) = steed_of(rt, go) {
                        j = j.with("look", look_json(rt, st));
                    }
                    if let Some(r) = renderer_of(rt, go) {
                        if let Some(m) = get_obj(rt, r, "get_sharedMaterial") {
                            j = j.with("material", material_json(rt, m));
                        }
                        if let Some(sp) = get_obj(rt, r, "get_sprite") {
                            j = j.with("sprite", obj_name(rt, sp));
                        }
                    }
                }
            }
            list.push(j);
        }
        // The current biome's steed list (BiomeSpecificAssets.biomeSteeds).
        let mut biome = Vec::new();
        if let Some(assets) = cur_biome_assets(rt) {
            if let Some(l) = field_ptr(rt, assets, "biomeSteeds") {
                let n = field_i32(rt, l, "_size").unwrap_or(0).max(0) as usize;
                if let Some(items) = field_ptr(rt, l, "_items") {
                    for st in crate::rules::array_items(rt, items, n) {
                        biome.push(Json::obj().with("type", field_i32(rt, st, "steedType")).with("prefab", get_obj(rt, st, "get_gameObject").and_then(|g| obj_name(rt, g))));
                    }
                }
            }
        }
        Json::obj().with("total", total).with("steeds", list).with("spit", spit).with("buff_units", buff).with("biome_steeds", biome)
    }
}

pub(crate) unsafe fn cur_biome_assets(rt: &Runtime) -> Option<Ptr> {
    let holder = rt.call_static(ACS, "", "BiomeHolder", "get_Inst", &mut []).ok().filter(|o| !o.is_null())?;
    get_obj(rt, holder, "get_curBiomeAssets")
}

pub(crate) unsafe fn ridden_steed(rt: &Runtime) -> Option<Ptr> {
    let p = crate::coop::player(rt, crate::coop::is_client(rt))?;
    field_ptr(rt, p, "_steed")
}

/// Distinct opaque colours of a sprite's texels with their counts (GPU read-back of the atlas).
pub(crate) unsafe fn sprite_colors(rt: &Runtime, sprite: Ptr) -> Result<Json, String> {
    let tex = get_obj(rt, sprite, "get_texture").ok_or("sprite texture")?;
    let tr = rt.unbox::<[f32; 4]>(invoke_inst(rt, sprite, "get_textureRect", &mut [])?).ok_or("textureRect")?;
    let r = [tr[0].round() as i32, tr[1].round() as i32, tr[2].round() as i32, tr[3].round() as i32];
    if r[2] <= 0 || r[3] <= 0 || r[2] > 256 || r[3] > 256 {
        return Err(format!("texture rect {r:?}"));
    }
    let px = crate::overlay::read_rgba(rt, tex, r)?;
    let mut counts: Vec<(String, u32)> = Vec::new();
    let mut semi = 0u32;
    for c in &px {
        if c[3] < 0.004 {
            continue;
        }
        if c[3] < 0.996 {
            semi += 1;
        }
        // Alpha kept: the warhorse atlas holds part-transparent texels (alpha may carry a key).
        let h = hex([c[0], c[1], c[2], c[3]]);
        match counts.iter_mut().find(|e| e.0 == h) {
            Some(e) => e.1 += 1,
            None => counts.push((h, 1)),
        }
    }
    counts.sort_by(|a, b| b.1.cmp(&a.1));
    let list: Vec<Json> = counts.iter().map(|(h, n)| Json::obj().with("c", h.as_str()).with("n", *n as u64)).collect();
    Ok(Json::obj().with("rect", r.iter().map(|v| Json::from(*v as i64)).collect::<Vec<_>>()).with("colors", list).with("semi_transparent", semi as u64))
}

fn cmd_probe_recolor(_: &Json) -> Json {
    let Some(s) = crate::shared() else { return fail("failed", "runtime not up") };
    let rt = &s.rt;
    unsafe {
        let Some(st) = ridden_steed(rt) else { return fail("failed", "no ridden steed") };
        let mut j = look_json(rt, st);
        if let Some(go) = get_obj(rt, st, "get_gameObject") {
            j = j.with("object", obj_name(rt, go));
            if let Some(r) = renderer_of(rt, go) {
                if let Some(sp) = get_obj(rt, r, "get_sprite") {
                    j = j.with("sprite", obj_name(rt, sp));
                    j = j.with("texels", sprite_colors(rt, sp).unwrap_or_else(|e| Json::obj().with("error", e)));
                }
                if let Some(m) = get_obj(rt, r, "get_sharedMaterial") {
                    j = j.with("renderer_material", material_json(rt, m));
                }
            }
        }
        j
    }
}

/// `{channel: a|b|c, color: "#rrggbb"}`: `SpriteRendererFX.set_recolorX` on the ridden steed.
fn cmd_recolor_test(req: &Json) -> Json {
    let Some(s) = crate::shared() else { return fail("failed", "runtime not up") };
    let rt = &s.rt;
    unsafe {
        let setter = match req.str("channel") {
            Some("a") => "set_recolorA",
            Some("b") => "set_recolorB",
            Some("c") => "set_recolorC",
            _ => return fail("bad_args", "channel must be a, b or c"),
        };
        let Some(mut c) = req.str("color").and_then(parse_hex) else { return fail("bad_args", "color must be #rrggbb") };
        let Some(st) = ridden_steed(rt) else { return fail("failed", "no ridden steed") };
        let Some(fx) = field_ptr(rt, st, "_spriteFX") else { return fail("failed", "steed has no SpriteRendererFX") };
        let before = fx_json(rt, fx);
        if let Err(e) = invoke_inst(rt, fx, setter, &mut [c.as_mut_ptr() as *mut c_void]) {
            return fail("failed", format!("{setter}: {e}"));
        }
        Json::obj().with("before", before).with("after", fx_json(rt, fx))
    }
}

pub fn register_commands() {
    for c in [
        Command { name: "probe_steeds", main_thread: true, handler: cmd_probe_steeds, help: "{type?}: read-only: every steed prefab (Resources, SteedX.GetPrefabPath) with its abilities (GetComponentsInChildren), look fields and material; plus the current biome's steed list" },
        Command { name: "probe_recolor", main_thread: true, handler: cmd_probe_recolor, help: "read-only: the ridden steed's recolour state (look fields, SpriteRendererFX colours, materials) and the raw colours of its current sprite" },
        Command { name: "packs", main_thread: true, handler: cmd_packs, help: "content packs: folders searched, packs, steed entries with their SteedType, net id, colours, stats, template and skip reason; the ridden-steed sidecar" },
        Command { name: "pack_tamper", main_thread: false, handler: crate::packnet::cmd_tamper, help: "{mode: off|flip|oversize|badfile|escape}: test profile only: corrupt the content packs this game offers to joiners from now on (a live host session too) (flip a byte on the wire, add a 5 MiB file, a program file or a ../ path), to prove a joiner refuses them" },
        Command { name: "layer", main_thread: true, handler: crate::layer::cmd_layer, help: "{state?, key?, nudge?: [dx, dy]}: the weapon layer on the ridden pack steed (look only): play a sequence, hold one key (null releases), nudge in game px; reports the layers, state and our renderer" },
        Command { name: "layer_probe", main_thread: true, handler: crate::layer::cmd_layer_probe, help: "read-only: the ridden steed's sprite renderers (body, rider layers, weapon layer) with sorting, material, facing and position in game px, and the rider anchor" },
        Command { name: "sprite_colors", main_thread: true, handler: crate::layer::cmd_sprite_colors, help: "{names?: [..], prefix?}: read-only: raw texel colours (GPU read-back) of loaded sprites by exact name, and the loaded sprite names with a prefix (palette measurement for tools/art)" },
        Command { name: "gun", main_thread: true, handler: crate::gun::cmd_gun, help: "{pull?: true, hold_ms?, all?}: the ridden steed's mounted gun: pull presses the ability key through the game's own input step (UpdateActionState) and holds it for hold_ms; reports phase, heat, rounds, hits, pool and what the rounds did to their target; all = units: also everything with hit points that near, and whether a round may hurt it" },
        Command { name: "recolor_test", main_thread: true, handler: cmd_recolor_test, help: "{channel: a|b|c, color: #rrggbb}: set one recolour channel on the ridden steed's renderer (key-rule probe)" },
    ] {
        ctl::register(c);
    }
}

// ------------------------------------------------------------------ packs (pure)

/// First mod `SteedType` value (above `SteedType.Total` = 46; a steed type travels as one byte in
/// some messages, so the range stays below 256).
pub const MOD_TYPE_BASE: i32 = 100;
pub const MOD_TYPE_MAX: i32 = 255;
/// Fixed net ids for mod steeds: one per player slot per steed, from the 100-699 block
/// (ECOSYSTEM 2.5.3; 700-899 belong to N-player).
pub const NET_ID_BASE: i32 = 100;
pub const NET_ID_END: i32 = 700;
pub const SLOTS: i32 = 12;

/// Pack stat keys (multipliers of the base steed's value) and the `Steed` field each scales.
pub const STAT_MULS: [(&str, &str); 14] = [
    ("walk_speed", "walkSpeed"),
    ("run_speed", "runSpeed"),
    ("forest_speed_multiplier", "forestSpeedMultiplier"),
    ("walk_stamina_rate", "walkStaminaRate"),
    ("run_stamina_rate", "runStaminaRate"),
    ("glide_stamina_rate", "glideStaminaRate"),
    ("stand_stamina_rate", "standStaminaRate"),
    ("reserve_stamina", "reserveStamina"),
    ("rearing_duration", "rearingDuration"),
    ("rearing_cooldown", "rearingCooldown"),
    ("eat_duration", "eatDuration"),
    ("well_fed_duration", "wellFedDuration"),
    ("tired_duration", "tiredDuration"),
    ("wander_range", "wanderRange"),
];
pub const STAT_BOOLS: [(&str, &str); 3] = [("can_eat", "canEat"), ("only_eats_at_night", "onlyEatsAtNight"), ("attracts_deer", "attractsDeer")];
/// Pack colour keys, the `Steed` field and the renderer channel `Awake` hands it to (live key
/// rule, research/STEED-PREFABS.md section 9).
pub const COLOURS: [(&str, &str, &str); 3] = [("mane_color", "maneColor", "set_recolorA"), ("coat_color", "coatColor", "set_recolorB"), ("coat_color2", "coatColor2", "set_recolorC")];

#[derive(Clone, Debug, PartialEq)]
pub struct SteedDef {
    pub pack: String,
    pub key: String,
    pub name: String,
    pub base: String,
    pub body: String,
    /// (Steed field, renderer setter, colour)
    pub colours: Vec<(&'static str, &'static str, [f32; 4])>,
    pub coat_of_arms: Option<bool>,
    /// (Steed field, multiplier)
    pub muls: Vec<(&'static str, f64)>,
    pub bools: Vec<(&'static str, bool)>,
    /// Why the entry is not offered (an unbuilt feature), or None.
    pub skipped: Option<String>,
    pub mod_type: i32,
    pub index: usize,
    /// Base `SteedType` value, resolved by name at load (-1 until then).
    pub base_type: i32,
    /// `[look] weapon_layer` (`src/<asset>.toml`): drawn on the rider anchor (layer.rs).
    pub layer: Option<String>,
    /// `[ability] kind = "mounted_gun"` and the projectile entry it names (gun.rs).
    pub gun: Option<crate::gun::GunDef>,
    pub bullet: Option<crate::gun::ProjDef>,
    /// What of the entry is not built and so not used (shown by `content.packs`).
    pub note: Option<String>,
    /// Its pack is `client_required`: every peer of a session has it, so it may be used in one.
    pub shared: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PackInfo {
    pub id: String,
    pub version: String,
    pub dir: String,
    pub error: Option<String>,
    /// `client_required`, `host_only` or `local_only` (PACKS.md section 3).
    pub multiplayer: String,
    /// sha256 of the pack's canonical bundle (packfiles.rs), when its files passed the checks.
    pub hash: Option<[u8; 32]>,
    /// Bundle size in bytes.
    pub bytes: usize,
}

/// The `multiplayer` values a pack may declare.
pub const MULTIPLAYER_VALUES: [&str; 3] = ["client_required", "host_only", "local_only"];

/// A pack this game runs for the current kmp session only: one the host sent (stored in the
/// per-session cache) or one of our own that matches the host's exactly.
#[derive(Clone, Debug)]
pub struct SessionPack {
    pub id: String,
    pub version: String,
    pub hash: [u8; 32],
    /// "local" (our own installed copy matched the host's) or "downloaded".
    pub source: &'static str,
    pub bytes: usize,
    pub dir: String,
    pub defs: Vec<SteedDef>,
    /// Download time in ms (0 for local).
    pub ms: u64,
}

fn s_of(m: &std::collections::BTreeMap<String, crate::config::Value>, k: &str) -> Option<String> {
    match m.get(k) {
        Some(crate::config::Value::Str(s)) => Some(s.clone()),
        _ => None,
    }
}

/// One content entry file. `Ok(None)` for entries that are not steeds (projectiles: mod 4).
pub fn parse_steed(pack: &str, file_key: &str, text: &str) -> Result<Option<SteedDef>, String> {
    use crate::config::Value;
    let (m, errs) = crate::config::parse(text);
    if let Some(e) = errs.first() {
        return Err(e.clone());
    }
    let key = s_of(&m, "entry.key").ok_or("[entry] key missing")?;
    if key != file_key {
        return Err(format!("[entry] key '{key}' differs from the file name '{file_key}'"));
    }
    if s_of(&m, "entry.type").as_deref() != Some("steed") {
        return Ok(None);
    }
    let base = s_of(&m, "base.prefab").ok_or("[base] prefab missing")?;
    let body = s_of(&m, "look.body").ok_or("[look] body missing")?;
    let mut d = SteedDef { pack: pack.into(), key: key.clone(), name: s_of(&m, "entry.name").unwrap_or(key), base: base.clone(), body: body.clone(), colours: vec![], coat_of_arms: None, muls: vec![], bools: vec![], skipped: None, mod_type: -1, index: 0, base_type: -1, layer: s_of(&m, "look.weapon_layer"), gun: crate::gun::parse_ability(&m)?, bullet: None, note: None, shared: false };
    for (k, field, setter) in COLOURS {
        if let Some(v) = s_of(&m, &format!("look.{k}")) {
            let c = parse_hex(&v).ok_or_else(|| format!("[look] {k} = \"{v}\" is not #rrggbb"))?;
            d.colours.push((field, setter, c));
        }
    }
    if let Some(Value::Bool(b)) = m.get("look.recolor_to_coat_of_arms") {
        d.coat_of_arms = Some(*b);
    }
    for (k, field) in STAT_MULS {
        match m.get(&format!("stats.{k}")) {
            Some(Value::Float(f)) if *f > 0.0 && *f <= 10.0 => d.muls.push((field, *f)),
            Some(Value::Int(i)) if *i > 0 && *i <= 10 => d.muls.push((field, *i as f64)),
            Some(_) => return Err(format!("[stats] {k} must be a multiplier in (0, 10]")),
            None => {}
        }
    }
    for (k, field) in STAT_BOOLS {
        if let Some(Value::Bool(b)) = m.get(&format!("stats.{k}")) {
            d.bools.push((field, *b));
        }
    }
    if base.starts_with("probe:") {
        d.skipped = Some(format!("[base] prefab {base} is unresolved"));
    } else if body != base {
        d.skipped = Some(format!("[look] body {body} differs from [base] prefab {base}: the runtime frame remap is not built"));
    } else if d.gun.is_some() && d.layer.is_none() {
        d.skipped = Some("a mounted_gun steed needs [look] weapon_layer".into());
    }
    Ok(Some(d))
}

/// Gives every loadable steed its `SteedType` and index: sorted by (pack, key), so every game
/// derives the same ids from the same pack set (ECOSYSTEM 2.5.3). `client_required` packs come
/// first: a host's ids for them are then the ones a joiner derives from the offered set alone,
/// whatever `host_only` / `local_only` packs the host also runs.
pub fn assign_ids(defs: &mut [SteedDef]) {
    defs.sort_by(|a, b| (!a.shared, a.pack.as_str(), a.key.as_str()).cmp(&(!b.shared, b.pack.as_str(), b.key.as_str())));
    let mut i = 0usize;
    for d in defs.iter_mut() {
        if d.skipped.is_some() {
            continue;
        }
        let ty = MOD_TYPE_BASE + i as i32;
        if ty > MOD_TYPE_MAX || NET_ID_BASE + (i as i32 + 1) * SLOTS > NET_ID_END {
            d.skipped = Some("too many mod steeds".into());
            continue;
        }
        d.mod_type = ty;
        d.index = i;
        i += 1;
    }
}

pub fn net_id(d: &SteedDef, slot: i32) -> i32 {
    NET_ID_BASE + d.index as i32 * SLOTS + slot
}

pub fn marker(d: &SteedDef) -> String {
    format!("[kmp:{}]", id_of(d))
}

/// `pack/key` from a name carrying `[kmp:pack/key]`.
pub fn parse_marker(name: &str) -> Option<&str> {
    let i = name.find("[kmp:")?;
    let rest = &name[i + 5..];
    let j = rest.find(']')?;
    let id = &rest[..j];
    let (p, k) = id.split_once('/')?;
    (!p.is_empty() && !k.is_empty()).then_some(id)
}

/// Pack folders, in search order.
pub fn pack_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(p) = std::env::var_os("KMP_PACKS") {
        v.push(PathBuf::from(p));
    }
    v.push(crate::log::home_dir().join("packs"));
    if let Some(me) = crate::SELF_PATH.get() {
        if let Some(dir) = Path::new(me).parent() {
            v.push(dir.join("kmp-packs"));
        }
    }
    v
}

/// Every pack under the given folders (the first folder wins for a pack id).
pub fn load_packs(dirs: &[PathBuf]) -> (Vec<PackInfo>, Vec<SteedDef>) {
    let (p, d, _) = load_packs_full(dirs);
    (p, d)
}

type Bundles = std::collections::BTreeMap<String, std::sync::Arc<Vec<u8>>>;

/// [`load_packs`] plus each good pack's canonical bundle (what a host sends a joiner). Every pack
/// is read once into memory under the packfiles.rs rules and parsed from those bytes, so what is
/// hashed and offered is exactly what was loaded.
pub fn load_packs_full(dirs: &[PathBuf]) -> (Vec<PackInfo>, Vec<SteedDef>, Bundles) {
    load_packs_with(dirs, |_| true)
}

/// Why a pack the player turned off is not loaded (`[packs] <id> = false`, the mod manager).
pub const PACK_OFF: &str = "turned off ([packs] in kmp.toml)";

/// [`load_packs_full`] where `on(pack id)` false leaves a pack out: listed with [`PACK_OFF`] as its
/// error, no entries, no bundle, so it is never offered to joiners and takes no steed ids.
pub fn load_packs_with(dirs: &[PathBuf], on: impl Fn(&str) -> bool) -> (Vec<PackInfo>, Vec<SteedDef>, Bundles) {
    let mut packs: Vec<PackInfo> = Vec::new();
    let mut defs = Vec::new();
    let mut bundles = Bundles::new();
    for root in dirs {
        let Ok(rd) = std::fs::read_dir(root) else { continue };
        let mut subs: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.join("mod.toml").is_file()).collect();
        subs.sort();
        for dir in subs {
            let folder = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            if packs.iter().any(|p| p.id == folder) {
                continue;
            }
            let mut info = PackInfo { id: folder.clone(), version: String::new(), dir: dir.display().to_string(), error: None, multiplayer: String::new(), hash: None, bytes: 0 };
            if !on(&folder) {
                info.error = Some(PACK_OFF.into());
                packs.push(info);
                continue;
            }
            let read = crate::packfiles::scan_dir(&dir).and_then(|files| read_pack_files(&files, &folder).map(|r| (r, files)));
            match read {
                Ok(((ver, mp, mut d), files)) => {
                    let bundle = crate::packfiles::encode(&files);
                    info.version = ver;
                    info.multiplayer = mp;
                    info.hash = Some(crate::packfiles::hash(&bundle));
                    info.bytes = bundle.len();
                    bundles.insert(folder.clone(), std::sync::Arc::new(bundle));
                    check_layers(&dir, &mut d);
                    for x in d.iter_mut().filter(|x| x.skipped.is_none()) {
                        if let Err(e) = load_gun(&dir, x) {
                            x.note = Some(format!("look only, the gun does not fire: {e}"));
                        }
                    }
                    defs.append(&mut d);
                }
                Err(e) => info.error = Some(e),
            }
            packs.push(info);
        }
    }
    assign_ids(&mut defs);
    (packs, defs, bundles)
}

/// Skips every entry whose weapon layer does not load from `dir`. Part of reading a pack, on the
/// host and on a joiner alike: a skipped entry takes no id, so both must skip the same ones.
pub fn check_layers(dir: &Path, defs: &mut [SteedDef]) {
    for x in defs.iter_mut() {
        if let (None, Some(r)) = (&x.skipped, x.layer.clone()) {
            if let Err(e) = crate::layer::load(dir, &id_of(x), &r) {
                x.skipped = Some(format!("weapon layer: {e}"));
            }
        }
    }
}

/// A steed entry's gun with its art (gun.rs). `Ok(None)` for a steed without one.
fn load_gun(dir: &Path, d: &SteedDef) -> Result<Option<crate::gun::Gun>, String> {
    let (Some(g), Some(layer)) = (&d.gun, &d.layer) else { return Ok(None) };
    let id = id_of(d);
    // The gun starts from the warhorses' own ability (BuffUnitsSteedAbility, STEED-PREFABS §9).
    if !["P1Warhorse", "P2Warhorse"].contains(&d.base.as_str()) {
        return Err(format!("[base] prefab {} has no ability key for a gun (P1Warhorse or P2Warhorse)", d.base));
    }
    let weapon = crate::layer::load(dir, &id, layer)?.spec;
    crate::gun::load(dir, &id, g, d.bullet.as_ref(), &weapon).map(Some)
}

/// Parses a pack from its checked files (packfiles.rs): the manifest, then every content entry.
/// The same function reads an installed pack and one a host sent. Returns (version, multiplayer,
/// steed entries).
pub fn read_pack_files(files: &[crate::packfiles::PackFile], folder: &str) -> Result<(String, String, Vec<SteedDef>), String> {
    let text = crate::packfiles::text(files, "mod.toml").ok_or("mod.toml missing")?;
    let (m, errs) = crate::config::parse(text);
    if let Some(e) = errs.first() {
        return Err(format!("mod.toml: {e}"));
    }
    let id = s_of(&m, "id").ok_or("mod.toml: id missing")?;
    if id != folder {
        return Err(format!("mod.toml id '{id}' differs from its folder '{folder}'"));
    }
    if s_of(&m, "kind").as_deref() != Some("data") {
        return Err("mod.toml kind must be \"data\"".into());
    }
    let version = s_of(&m, "version").unwrap_or_default();
    if !is_version(&version) {
        return Err(format!("mod.toml version '{version}' is not MAJOR.MINOR.PATCH"));
    }
    let mp = s_of(&m, "multiplayer").unwrap_or_default();
    if !MULTIPLAYER_VALUES.contains(&mp.as_str()) {
        return Err(format!("mod.toml multiplayer '{mp}' must be one of {}", MULTIPLAYER_VALUES.join(", ")));
    }
    let (mut out, mut bullets) = (Vec::new(), Vec::new());
    let mut entries: Vec<&crate::packfiles::PackFile> = files.iter().filter(|f| f.path.starts_with("content/")).collect();
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    for f in entries {
        let key = f.path.trim_start_matches("content/").trim_end_matches(".toml");
        let t = std::str::from_utf8(&f.bytes).map_err(|_| format!("{}: not UTF-8", f.path))?;
        match parse_steed(&id, key, t) {
            Ok(Some(mut d)) => {
                d.shared = mp == "client_required";
                out.push(d);
            }
            Ok(None) => {}
            Err(e) => return Err(format!("content/{key}.toml: {e}")),
        }
        if let Some(p) = crate::gun::parse_projectile(key, t).map_err(|e| format!("content/{key}.toml: {e}"))? {
            bullets.push(p);
        }
    }
    for d in out.iter_mut() {
        d.bullet = d.gun.as_ref().and_then(|g| bullets.iter().find(|p| p.key == g.projectile)).cloned();
    }
    Ok((version, mp, out))
}

pub fn is_version(v: &str) -> bool {
    let p: Vec<&str> = v.split('.').collect();
    p.len() == 3 && p.iter().all(|x| !x.is_empty() && x.len() <= 6 && x.bytes().all(|b| b.is_ascii_digit()))
}

/// The packs a host offers a joiner: good, `client_required`, with their bundles. Sorted by id.
pub fn offers() -> Vec<(String, String, [u8; 32], std::sync::Arc<Vec<u8>>)> {
    if !crate::mods::is_on(ID) {
        return Vec::new();
    }
    let r = lock(&REG);
    r.packs
        .iter()
        .filter(|p| p.error.is_none() && p.multiplayer == "client_required")
        .filter_map(|p| Some((p.id.clone(), p.version.clone(), p.hash?, r.bundles.get(&p.id)?.clone())))
        .collect()
}

/// This game's own installed `client_required` packs: (id, version, hash).
pub fn local_entries() -> Vec<(String, String, [u8; 32])> {
    offers().into_iter().map(|(i, v, h, _)| (i, v, h)).collect()
}

/// The pack set this game runs for the current session (the host's, matched or downloaded).
/// Returns it with the steed ids derived from the whole set.
pub fn set_session(mut packs: Vec<SessionPack>) -> Vec<SessionPack> {
    packs.sort_by(|a, b| a.id.cmp(&b.id));
    let mut all: Vec<SteedDef> = packs.iter_mut().flat_map(|p| std::mem::take(&mut p.defs)).collect();
    assign_ids(&mut all);
    for p in packs.iter_mut() {
        p.defs = all.iter().filter(|d| d.pack == p.id).cloned().collect();
    }
    let mut r = lock(&REG);
    r.session = packs.clone();
    r.session_defs = Some(all);
    r.dirty = true;
    drop(r);
    packs
}

/// The session is over (or a new one starts): back to the installed packs, on the next tick.
pub fn clear_session() {
    let mut r = lock(&REG);
    r.session.clear();
    r.dirty |= r.session_defs.take().is_some();
}

// ------------------------------------------------------------------ sidecar (pure)

/// `c<campaign>.p<player> = "pack/key"` lines: which player rode which mod steed when the game
/// last saved that campaign.
pub fn sidecar_parse(text: &str) -> Vec<(i32, i32, String)> {
    let (m, _) = crate::config::parse(text);
    m.into_iter()
        .filter_map(|(k, v)| {
            let crate::config::Value::Str(id) = v else { return None };
            let (c, p) = k.strip_prefix('c')?.split_once(".p")?;
            Some((c.parse().ok()?, p.parse().ok()?, id))
        })
        .collect()
}

pub fn sidecar_text(entries: &[(i32, i32, String)]) -> String {
    let mut v: Vec<&(i32, i32, String)> = entries.iter().collect();
    v.sort();
    let mut s = String::from("# kingdom-multiplayer content mod: mod steeds ridden when the game last saved (campaign, player)\n");
    for (c, p, id) in v {
        s.push_str(&format!("c{c}.p{p} = \"{id}\"\n"));
    }
    s
}

/// The campaign-id sidecar (`<home>/sidecar/content/k<id>.json`): `{v:1, ridden:{p<player>: id}}`.
pub fn ridden_json(entries: &[(i32, String)]) -> Json {
    let mut v: Vec<&(i32, String)> = entries.iter().collect();
    v.sort();
    let mut r = Json::obj();
    for (p, id) in v {
        r.set(&format!("p{p}"), id.as_str());
    }
    Json::obj().with("v", 1).with("ridden", r)
}

pub fn ridden_from_json(j: &Json) -> Vec<(i32, String)> {
    let Some(Json::Obj(kv)) = j.get("ridden") else { return vec![] };
    let mut v: Vec<(i32, String)> = kv
        .iter()
        .filter_map(|(k, v)| match v {
            Json::Str(id) => Some((k.strip_prefix('p')?.parse().ok()?, id.clone())),
            _ => None,
        })
        .collect();
    v.sort();
    v
}

/// The entries after setting `player` to `id` (None removes it).
pub fn ridden_set(entries: &[(i32, String)], player: i32, id: Option<&str>) -> Vec<(i32, String)> {
    let mut v: Vec<(i32, String)> = entries.iter().filter(|e| e.0 != player).cloned().collect();
    if let Some(id) = id {
        v.push((player, id.to_string()));
    }
    v.sort();
    v
}

/// The entries the campaign's next save will hold: what the players seen now ride, over the entries
/// already waiting for that save, else over the last save's. Player 2 may leave before the game
/// saves: its steed is then known from the waiting entries only, and the campaign still holds it.
pub fn ridden_now(saved: &[(i32, String)], pending: Option<&[(i32, String)]>, seen: &[(i32, Option<String>)]) -> Vec<(i32, String)> {
    seen.iter().fold(pending.unwrap_or(saved).to_vec(), |e, (p, id)| ridden_set(&e, *p, id.as_deref()))
}

/// The old slot-keyed entries of campaign slot `slot`, and the rest.
pub fn legacy_take(entries: &[(i32, i32, String)], slot: i32) -> (Vec<(i32, String)>, Vec<(i32, i32, String)>) {
    let taken: Vec<(i32, String)> = entries.iter().filter(|e| e.0 == slot).map(|e| (e.1, e.2.clone())).collect();
    let rest: Vec<(i32, i32, String)> = entries.iter().filter(|e| e.0 != slot).cloned().collect();
    (taken, rest)
}

/// Moves the old `<save folder>/kmp/content/ridden.toml` entries of slot `slot` to the campaign's
/// id file, once: only when the id file does not exist yet. The legacy file keeps the other slots'
/// entries (deleted when none are left). Returns the entries moved.
pub fn adopt_legacy_ridden_in(root: &Path, legacy: &Path, key: &str, slot: i32) -> Result<Vec<(i32, String)>, String> {
    if crate::sidecar::load_in(root, ID, key)?.is_some() {
        return Ok(vec![]);
    }
    let Ok(text) = std::fs::read_to_string(legacy) else { return Ok(vec![]) };
    let (taken, rest) = legacy_take(&sidecar_parse(&text), slot);
    if taken.is_empty() {
        return Ok(vec![]);
    }
    crate::sidecar::save_in(root, ID, key, &ridden_json(&taken))?;
    if rest.is_empty() {
        std::fs::remove_file(legacy).map_err(|e| format!("{}: {e}", legacy.display()))?;
    } else {
        write_atomic(legacy, &sidecar_text(&rest))?;
    }
    Ok(taken)
}

/// What happened to the campaign slots since the old slot-keyed file was written (the core
/// identity service reports it, sidecar.rs), so its not-yet-moved entries keep pointing at the
/// campaign they were written for.
#[derive(Clone, Debug, PartialEq)]
pub enum LegacySlotChange {
    /// The slots that hold a campaign in the save as loaded from disk (first sight in a launch):
    /// entries of any other slot are stale (a new game in an empty slot does not call
    /// `CreateNewCampaign`, so no `Replaced` would ever drop them; seen live).
    Present(Vec<i32>),
    /// Slot `n` was deleted: its entries go, later slots move down one (`List.RemoveAt`).
    Deleted(i32),
    /// Slot `n` holds a new campaign (new game, restart): its old entries go.
    Replaced(i32),
    /// Delete everything: no entry is valid any more.
    Wiped,
}

/// The old slot-keyed entries after `change`.
pub fn legacy_after(entries: &[(i32, i32, String)], change: LegacySlotChange) -> Vec<(i32, i32, String)> {
    match change {
        LegacySlotChange::Wiped => vec![],
        LegacySlotChange::Present(live) => entries.iter().filter(|e| live.contains(&e.0)).cloned().collect(),
        LegacySlotChange::Replaced(n) => entries.iter().filter(|e| e.0 != n).cloned().collect(),
        LegacySlotChange::Deleted(n) => entries.iter().filter(|e| e.0 != n).map(|e| if e.0 > n { (e.0 - 1, e.1, e.2.clone()) } else { e.clone() }).collect(),
    }
}

/// Applies `change` to the old file `<save folder>/kmp/content/ridden.toml` if it exists
/// (removed once empty). Called by the core identity service whether or not this mod is on, so
/// a later first sight never hands a stale slot entry to another campaign.
pub fn legacy_slot_change(save_folder: &Path, change: LegacySlotChange) {
    let path = save_folder.join("kmp").join("content").join("ridden.toml");
    let Ok(text) = std::fs::read_to_string(&path) else { return };
    let before = sidecar_parse(&text);
    let after = legacy_after(&before, change.clone());
    if after == before {
        return;
    }
    let res = if after.is_empty() { std::fs::remove_file(&path).map_err(|e| format!("{}: {e}", path.display())) } else { write_atomic(&path, &sidecar_text(&after)) };
    match res {
        Ok(()) => info!("content: legacy ridden sidecar {}: {change:?}, {} -> {} entr(ies)", path.display(), before.len(), after.len()),
        Err(e) => warn!("content: legacy ridden sidecar: {e}"),
    }
}

/// The sidecar entries after setting (campaign, player) to `id` (None removes it).
pub fn sidecar_set(entries: &[(i32, i32, String)], campaign: i32, player: i32, id: Option<&str>) -> Vec<(i32, i32, String)> {
    let mut v: Vec<(i32, i32, String)> = entries.iter().filter(|e| !(e.0 == campaign && e.1 == player)).cloned().collect();
    if let Some(id) = id {
        v.push((campaign, player, id.to_string()));
    }
    v.sort();
    v
}

// ------------------------------------------------------------------ registry

/// (campaign key, the ridden entries it should hold, since when).
type Pending = Option<(String, Vec<(i32, String)>, std::time::SystemTime)>;

struct Reg {
    dirs: Vec<String>,
    packs: Vec<PackInfo>,
    defs: Vec<SteedDef>,
    /// GC handle of the inactive holder object.
    holder: usize,
    /// (def index, base prefab it was cloned from, GC handle of the template Steed), of the
    /// active set (dropped when it changes)
    templates: Vec<(usize, usize, usize)>,
    /// (campaign key, [(player, id)]) the game's last save of that campaign holds, as read from /
    /// written to `<home>/sidecar/content/<key>.json`.
    side: Option<(String, Vec<(i32, String)>)>,
    /// Each good pack's canonical bundle, by id (offered to joiners when `client_required`).
    bundles: Bundles,
    /// Joiner: the host's packs for the current kmp session (packnet.rs).
    session: Vec<SessionPack>,
    /// Joiner: their entries with ids; the active set while present.
    session_defs: Option<Vec<SteedDef>>,
    /// The active set changed: [`refresh`] activates it on the main thread.
    dirty: bool,
    /// What the campaign's players ride now, not yet covered by a game save, and since when.
    side_pending: Pending,
    next_poll: u64,
    converted: u64,
    redirected: u64,
    mapped: u64,
    net_logged: bool,
}

impl Reg {
    /// The entries in use: the host's in a session we joined, else the installed ones.
    fn active(&self) -> &Vec<SteedDef> {
        self.session_defs.as_ref().unwrap_or(&self.defs)
    }
    fn active_mut(&mut self) -> &mut Vec<SteedDef> {
        self.session_defs.as_mut().unwrap_or(&mut self.defs)
    }
}

/// Base type of each mod type ever activated. Kept when the set changes: after a session the old
/// world still holds its steeds until it is torn down, and an unmapped mod type would index a
/// campaign array out of bounds.
static BASE_OF: [AtomicI32; (MOD_TYPE_MAX - MOD_TYPE_BASE + 1) as usize] = [const { AtomicI32::new(-1) }; (MOD_TYPE_MAX - MOD_TYPE_BASE + 1) as usize];

static REG: Mutex<Reg> = Mutex::new(Reg {
    dirs: Vec::new(),
    packs: Vec::new(),
    defs: Vec::new(),
    holder: 0,
    templates: Vec::new(),
    side: None,
    bundles: Bundles::new(),
    session: Vec::new(),
    session_defs: None,
    dirty: false,
    side_pending: None,
    next_poll: 0,
    converted: 0,
    redirected: 0,
    mapped: 0,
    net_logged: false,
});

/// The usable def for a mod `SteedType`.
pub fn def_of_type(ty: i32) -> Option<SteedDef> {
    if ty < MOD_TYPE_BASE {
        return None;
    }
    lock(&REG).active().iter().find(|d| d.skipped.is_none() && d.mod_type == ty).cloned()
}

pub fn def_of_id(id: &str) -> Option<SteedDef> {
    lock(&REG).active().iter().find(|d| d.skipped.is_none() && id_of(d) == id).cloned()
}

/// `pack/key` of the usable def with a weapon layer for a mod `SteedType`.
pub fn layer_id_of_type(ty: i32) -> Option<String> {
    if ty < MOD_TYPE_BASE {
        return None;
    }
    lock(&REG).active().iter().find(|d| d.skipped.is_none() && d.mod_type == ty && d.layer.is_some()).map(id_of)
}

/// The usable entries that may be in a session (their net id blocks are scanned by steeds.rs).
pub fn shared_defs() -> Vec<SteedDef> {
    lock(&REG).active().iter().filter(|d| d.skipped.is_none() && d.shared).cloned().collect()
}

/// Whether a steed every peer of a session has is usable: without one no table is sent, and the
/// other games would not read it (the hooks stay in once installed, whatever the packs are now).
pub fn shared_live() -> bool {
    packs_live() && lock(&REG).active().iter().any(|d| d.skipped.is_none() && d.shared)
}

/// Base type of a mod type (unchanged for any other value).
pub fn to_base(ty: i32) -> i32 {
    if !(MOD_TYPE_BASE..=MOD_TYPE_MAX).contains(&ty) {
        return ty;
    }
    match BASE_OF[(ty - MOD_TYPE_BASE) as usize].load(Ordering::Acquire) {
        -1 => ty,
        b => b,
    }
}

/// A usable mod steed type by `pack/key`, `key` (if only one pack has it) or number, for
/// `debug.grant_steed`.
pub fn mod_type_by_name(name: &str) -> Option<i32> {
    let r = lock(&REG);
    let live: Vec<&SteedDef> = r.active().iter().filter(|d| d.skipped.is_none()).collect();
    if let Some(d) = live.iter().find(|d| id_of(d) == name) {
        return Some(d.mod_type);
    }
    let by_key: Vec<&&SteedDef> = live.iter().filter(|d| d.key == name).collect();
    if by_key.len() == 1 {
        return Some(by_key[0].mod_type);
    }
    name.parse::<i32>().ok().filter(|n| live.iter().any(|d| d.mod_type == *n))
}

/// Who this game is to content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Solo,
    /// Host of a kmp session.
    Host,
    /// Joined a kmp session.
    Client,
    /// The game's own Steam co-op without a kmp session: the peers may not run our packs.
    Foreign,
}

pub unsafe fn part(rt: &Runtime) -> Part {
    if crate::coop::session_active() {
        return if crate::coop::CLIENT.load(Ordering::Acquire) { Part::Client } else { Part::Host };
    }
    // `NetworkBigBoss.IsOnline` also covers the game's own Steam co-op (the counter mod uses the
    // same test for its "solo" role).
    let online = rt.call_static(ACS, "", "NetworkBigBoss", "get_IsOnline", &mut []).ok().and_then(|b| rt.unbox::<u8>(b)) == Some(1);
    if online || crate::coop::is_client(rt) {
        Part::Foreign
    } else {
        Part::Solo
    }
}

/// Whether a steed of `d` may exist here now: always alone, in a kmp session when every peer has
/// its pack.
fn usable(part: Part, d: &SteedDef) -> bool {
    match part {
        Part::Solo => true,
        Part::Host | Part::Client => d.shared,
        Part::Foreign => false,
    }
}

/// Single player: no kmp session and not online.
pub unsafe fn is_solo(rt: &Runtime) -> bool {
    matches!(part(rt), Part::Solo)
}

/// Whether a mod steed of type `ty` may be created now.
pub unsafe fn may_create(rt: &Runtime, ty: i32) -> bool {
    def_of_type(ty).is_some_and(|d| usable(part(rt), &d))
}

pub(crate) unsafe fn steed_type_by_name(rt: &Runtime, name: &str) -> Option<i32> {
    let k = rt.class(ACS, "", "SteedType")?;
    let f = rt.field(k, name)?;
    if !crate::debug::is_static_literal((rt.api.il2cpp_field_get_flags)(f)) {
        return None;
    }
    rt.get_static_field::<i32>(k, name)
}

// ------------------------------------------------------------------ templates

unsafe fn handle_target(rt: &Runtime, h: usize) -> Ptr {
    if h == 0 {
        return std::ptr::null_mut();
    }
    let o = (rt.api.il2cpp_gchandle_get_target)(h);
    if crate::overlay::alive(rt, o) {
        o
    } else {
        std::ptr::null_mut()
    }
}

unsafe fn new_holder(rt: &Runtime) -> Result<Ptr, String> {
    let k = crate::nplayer::unity_class(rt, "GameObject").ok_or("GameObject class")?;
    let ctor = rt.methods_named(k, ".ctor", 1).into_iter().find(|m| rt.param_type_name(*m, 0) == "System.String").ok_or("GameObject(string)")?;
    let go = (rt.api.il2cpp_object_new)(k);
    if go.is_null() {
        return Err("object_new GameObject".into());
    }
    rt.invoke(ctor, go, &mut [rt.new_string("kmp content templates")])?;
    let mut off: u8 = 0;
    invoke_inst(rt, go, "SetActive", &mut [&mut off as *mut u8 as *mut c_void])?;
    let ok = crate::nplayer::unity_class(rt, "Object").ok_or("Object class")?;
    let dd = rt.method(ok, "DontDestroyOnLoad", 1).ok_or("Object.DontDestroyOnLoad")?;
    rt.invoke(dd, std::ptr::null_mut(), &mut [go])?;
    Ok(go)
}

/// The transform of the inactive holder all our templates sit under (made on first use).
pub(crate) unsafe fn holder_transform(rt: &Runtime) -> Result<Ptr, String> {
    let mut holder = handle_target(rt, lock(&REG).holder);
    if holder.is_null() {
        holder = new_holder(rt)?;
        lock(&REG).holder = (rt.api.il2cpp_gchandle_new)(holder, false);
    }
    get_obj(rt, holder, "get_transform").ok_or_else(|| "holder transform".into())
}

/// `Object.Instantiate(Object original, Transform parent, bool instantiateInWorldSpace)`.
pub(crate) unsafe fn instantiate_under(rt: &Runtime, obj: Ptr, parent: Ptr) -> Result<Ptr, String> {
    let k = crate::nplayer::unity_class(rt, "Object").ok_or("UnityEngine.Object not found")?;
    let m = rt
        .methods_named(k, "Instantiate", 3)
        .into_iter()
        .find(|m| !(rt.api.il2cpp_method_is_generic)(*m) && rt.param_type_name(*m, 1) == "UnityEngine.Transform")
        .ok_or("Object.Instantiate(Object, Transform, bool) not found")?;
    let mut world: u8 = 0;
    let r = rt.invoke(m, std::ptr::null_mut(), &mut [obj, parent, &mut world as *mut u8 as *mut c_void])?;
    if r.is_null() {
        return Err("Instantiate returned null".into());
    }
    Ok(r)
}

/// The base prefab for a def in the current biome (`GetSteedByType`, through to the original).
unsafe fn base_prefab(rt: &Runtime, d: &SteedDef) -> Result<Ptr, String> {
    let assets = cur_biome_assets(rt).ok_or("no biome assets")?;
    let mut t = d.base_type;
    let p = if T_GETSTEED.load(Ordering::Acquire) != 0 {
        let mi = rt.class(ACS, "", "BiomeSpecificAssets").and_then(|k| rt.method(k, "GetSteedByType", 1)).unwrap_or(std::ptr::null_mut());
        tramp!(T_GETSTEED, GetSteedFn)(assets, t, mi as *const c_void)
    } else {
        invoke_inst(rt, assets, "GetSteedByType", &mut [&mut t as *mut i32 as *mut c_void])?
    };
    if !p.is_null() && field_i32(rt, p, "steedType") == Some(d.base_type) {
        return Ok(p);
    }
    // The biome swaps the base type for another steed: take the base prefab itself
    // (`Resources.Load(SteedX.GetPrefabPath(base))`), so the body stays the vanilla one.
    let path = prefab_path(rt, d.base_type).ok_or_else(|| format!("no prefab path for {}", d.base))?;
    let go = resources_load(rt, &path)?;
    let st = (!go.is_null()).then(|| steed_of(rt, go)).flatten().ok_or_else(|| format!("{path}: no Steed prefab"))?;
    if field_i32(rt, st, "steedType") != Some(d.base_type) {
        return Err(format!("{path}: the prefab is not a {}", d.base));
    }
    Ok(st)
}

/// Writes the pack's look and stats into a Steed. `base` is the vanilla prefab's Steed (stat
/// multipliers apply to its values, so writing twice gives the same result). `live`: the steed
/// already ran `Awake`, so the colours also go to its renderer.
unsafe fn apply_def(rt: &Runtime, steed: Ptr, base: Ptr, d: &SteedDef, live: bool) {
    if let Some(a) = field_addr(rt, steed, "steedType") {
        *(a as *mut i32) = d.mod_type;
    }
    if let Some(b) = d.coat_of_arms {
        if let Some(a) = field_addr(rt, steed, "recolorToCoatOfArms") {
            *(a as *mut u8) = b as u8;
        }
    }
    for (field, setter, c) in &d.colours {
        if let Some(a) = field_addr(rt, steed, field) {
            *(a as *mut [f32; 4]) = *c;
        }
        if live {
            if let Some(fx) = field_ptr(rt, steed, "_spriteFX") {
                let mut v = *c;
                let _ = invoke_inst(rt, fx, setter, &mut [v.as_mut_ptr() as *mut c_void]);
            }
        }
    }
    for (field, mul) in &d.muls {
        if let (Some(src), Some(dst)) = (field_addr(rt, base, field), field_addr(rt, steed, field)) {
            *(dst as *mut f32) = *(src as *const f32) * *mul as f32;
        }
    }
    for (field, b) in &d.bools {
        if let Some(a) = field_addr(rt, steed, field) {
            *(a as *mut u8) = *b as u8;
        }
    }
}

/// The hidden template Steed for a def, built (or rebuilt after a biome change) on demand.
unsafe fn template(rt: &Runtime, d: &SteedDef) -> Result<Ptr, String> {
    let prefab = base_prefab(rt, d)?;
    let known = lock(&REG).templates.iter().find(|t| t.0 == d.index).map(|t| (t.1, t.2));
    if let Some((p, h)) = known {
        let t = handle_target(rt, h);
        if p == prefab as usize && !t.is_null() {
            return Ok(t);
        }
    }
    let htr = holder_transform(rt)?;
    let t = instantiate_under(rt, prefab, htr)?;
    apply_def(rt, t, prefab, d, false);
    if let Some(go) = get_obj(rt, t, "get_gameObject") {
        let base_name = get_obj(rt, prefab, "get_gameObject").and_then(|g| obj_name(rt, g)).unwrap_or_else(|| d.base.clone());
        let _ = invoke_inst(rt, go, "set_name", &mut [rt.new_string(&format!("{base_name} {}", marker(d)))]);
    }
    let h = (rt.api.il2cpp_gchandle_new)(t, false);
    let mut r = lock(&REG);
    if let Some(old) = r.templates.iter().position(|x| x.0 == d.index) {
        let (_, _, oh) = r.templates.remove(old);
        (rt.api.il2cpp_gchandle_free)(oh);
    }
    r.templates.push((d.index, prefab as usize, h));
    drop(r);
    info!("content: template {}/{} built from {} (SteedType {})", d.pack, d.key, d.base, d.mod_type);
    Ok(t)
}

/// The template of `d` where it may be used now.
pub unsafe fn template_of(rt: &Runtime, d: &SteedDef) -> Option<Ptr> {
    if !usable(part(rt), d) {
        return None;
    }
    template(rt, d).map_err(|e| warn!("content: template {}: {e}", id_of(d))).ok()
}

/// Destroys the templates (the active set changed). Steeds made from them stay.
unsafe fn drop_templates(rt: &Runtime) {
    let old = std::mem::take(&mut lock(&REG).templates);
    for (_, _, h) in old {
        let t = handle_target(rt, h);
        if !t.is_null() {
            if let Some(go) = get_obj(rt, t, "get_gameObject") {
                crate::overlay::destroy(rt, go);
            }
        }
        (rt.api.il2cpp_gchandle_free)(h);
    }
}

/// Turns a live base steed (just created by the game's loader) into the def's steed.
unsafe fn convert_live(rt: &Runtime, steed: Ptr, d: &SteedDef) -> Result<(), String> {
    let prefab = base_prefab(rt, d)?;
    apply_def(rt, steed, prefab, d, true);
    lock(&REG).converted += 1;
    Ok(())
}

// ------------------------------------------------------------------ hooks

thread_local! {
    /// Inside `CampaignSaveData.ApplyAppearance`.
    static IN_APPLY: Cell<bool> = const { Cell::new(false) };
    /// Def index + 1 to hand out (0: none) for player 1's and player 2's `GetSteedByType(base)`
    /// inside ApplyAppearance, which asks for both types first and then for both steeds, in order.
    static PENDING: Cell<[usize; 2]> = const { Cell::new([0; 2]) };
}

/// `CampaignSaveData.SteedStatus` (position, player, land, hasBeenRidden): 16 bytes, returned
/// through a hidden pointer like any 16-byte struct on x64.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SteedStatus {
    position: i32,
    player: i32,
    land: i32,
    ridden: u8,
    _pad: [u8; 3],
}

type GetSteedFn = unsafe extern "C-unwind" fn(Ptr, i32, *const c_void) -> Ptr;
type PlayerSteedFn = unsafe extern "C-unwind" fn(Ptr, i32, *const c_void) -> i32;
type StatusFn = unsafe extern "C-unwind" fn(Ptr, i32, *const c_void) -> SteedStatus;
type SetStatusFn = unsafe extern "C-unwind" fn(Ptr, i32, i32, i32, i32, *const c_void);
type UnlockedFn = unsafe extern "C-unwind" fn(Ptr, i32, *const c_void) -> u8;
type SetUsedFn = unsafe extern "C-unwind" fn(Ptr, i32, u8, *const c_void);
type CodeFn = unsafe extern "C-unwind" fn(i32, *const c_void) -> i16;
type PathFn = unsafe extern "C-unwind" fn(i32, *const c_void) -> Ptr;
type RetrieveFn = unsafe extern "C-unwind" fn(Ptr, *const c_void) -> Ptr;
type ApplyDataFn = unsafe extern "C-unwind" fn(Ptr, Ptr, *const c_void);
type CreateFn = unsafe extern "C-unwind" fn(Ptr, *const c_void) -> Ptr;
type VoidFn = unsafe extern "C-unwind" fn(Ptr, *const c_void);
type ApplyAppFn = unsafe extern "C-unwind" fn(Ptr, Ptr, Ptr, Ptr, Ptr, Ptr, Ptr, Ptr, Ptr, Ptr, Ptr, *const c_void);

static T_GETSTEED: AtomicUsize = AtomicUsize::new(0);
static T_PLAYERSTEED: AtomicUsize = AtomicUsize::new(0);
static T_STATUS: AtomicUsize = AtomicUsize::new(0);
static T_SETSTATUS: AtomicUsize = AtomicUsize::new(0);
static T_UNLOCKED: AtomicUsize = AtomicUsize::new(0);
static T_SETUSED: AtomicUsize = AtomicUsize::new(0);
static T_CODE: AtomicUsize = AtomicUsize::new(0);
static T_PATH: AtomicUsize = AtomicUsize::new(0);
static T_RETRIEVE: AtomicUsize = AtomicUsize::new(0);
static T_APPLYDATA: AtomicUsize = AtomicUsize::new(0);
static T_CREATE: AtomicUsize = AtomicUsize::new(0);
static T_APPLYAPP: AtomicUsize = AtomicUsize::new(0);
static T_LOCALMODEL: AtomicUsize = AtomicUsize::new(0);

/// Base type for a campaign-array index, counted when it changed.
fn mapped(ty: i32) -> i32 {
    let b = to_base(ty);
    if b != ty {
        lock(&REG).mapped += 1;
    }
    b
}

/// `BiomeSpecificAssets.GetSteedByType(type)`: a mod type gives its template, or the
/// base steed where it may not be used; inside ApplyAppearance an armed sidecar redirect gives the template for the
/// base type.
unsafe extern "C-unwind" fn h_getsteed(this: Ptr, ty: i32, mi: *const c_void) -> Ptr {
    let pick = catch_unwind(AssertUnwindSafe(|| {
        let pending = PENDING.with(|p| {
            let [a, b] = p.get();
            p.set([b, 0]);
            a
        });
        let d = match def_of_type(ty) {
            Some(d) => d,
            None if pending > 0 && IN_APPLY.with(|c| c.get()) => lock(&REG).active().iter().find(|d| d.skipped.is_none() && d.index == pending - 1 && d.base_type == ty).cloned()?,
            None => return None,
        };
        let sh = crate::shared()?;
        let rt = &sh.rt;
        if !usable(part(rt), &d) {
            return Some(Err(d.base_type));
        }
        match template(rt, &d) {
            Ok(t) => {
                if pending > 0 {
                    lock(&REG).redirected += 1;
                    info!("content: the campaign's steed is {}/{}: template handed to ApplyAppearance", d.pack, d.key);
                }
                Some(Ok(t))
            }
            Err(e) => {
                warn!("content: template {}/{}: {e}; the base steed is used", d.pack, d.key);
                Some(Err(d.base_type))
            }
        }
    }))
    .ok()
    .flatten();
    match pick {
        Some(Ok(t)) => t,
        Some(Err(base)) => tramp!(T_GETSTEED, GetSteedFn)(this, base, mi),
        None => tramp!(T_GETSTEED, GetSteedFn)(this, ty, mi),
    }
}

/// What a player rode at the last save, from the sidecar entry's def and the campaign's record.
/// The campaign has one record per steed type, so of two players on steeds of one base the last to
/// mount holds it; the game gives the other the default horse when it loads the save
/// (`CheckForSteedlessRuler`). `others`: the (sidecar base, campaign type) of the other players.
pub fn saved_steed(base: i32, campaign: i32, default: bool, others: &[(i32, i32)]) -> bool {
    campaign == base || (default && others.iter().any(|o| *o == (base, base)))
}

/// `CampaignSaveData.GetPlayerSteedType(player)`: inside ApplyAppearance a sidecar entry for this
/// campaign and player arms the template redirect when it fits the campaign ([`saved_steed`]), and
/// the answer is then its base. Anywhere else the game's own answer.
unsafe extern "C-unwind" fn h_playersteed(this: Ptr, player: i32, mi: *const c_void) -> i32 {
    let r = tramp!(T_PLAYERSTEED, PlayerSteedFn)(this, player, mi);
    if !IN_APPLY.with(|c| c.get()) || !(0..=1).contains(&player) {
        return r;
    }
    let plan = catch_unwind(AssertUnwindSafe(|| {
        let sh = crate::shared()?;
        let rt = &sh.rt;
        // A joiner's campaign is the host's: what its players ride comes from the host.
        if !matches!(part(rt), Part::Solo | Part::Host) {
            return None;
        }
        // `this` is the campaign being dressed: its id comes from the core registry, which
        // places it by `currentCampaign`, so only the current campaign may be asked (another
        // one would be taken for a new campaign in the current slot and minted over it).
        let cur = rt.call_static(ACS, "", "CampaignSaveData", "get_current", &mut []).ok().unwrap_or(std::ptr::null_mut());
        if !cur.is_null() && cur != this {
            info!("content: ApplyAppearance on a campaign that is not the current one; sidecar not consulted");
            return None;
        }
        let now = crate::sidecar::campaign_now(rt, this)?;
        let entries = ensure_sidecar(rt, &now);
        let id = entries.iter().find(|e| e.0 == player).map(|e| e.1.clone())?;
        let Some(d) = def_of_id(&id) else {
            info!("content: sidecar says campaign {} player {player} rode {id}, which is not loaded; the base steed stays", now.key);
            return None;
        };
        let default = ["P1Default", "P2Default"].iter().any(|n| steed_type_by_name(rt, n) == Some(r));
        let others: Vec<(i32, i32)> = entries.iter().filter(|e| e.0 != player).filter_map(|e| Some((e.0, def_of_id(&e.1)?.base_type))).collect();
        Some((d, id, now.key, default, others))
    }))
    .ok()
    .flatten();
    let Some((d, id, key, default, others)) = plan else { return r };
    // The game's own method, outside any catch.
    let others: Vec<(i32, i32)> = others.into_iter().map(|(p, b)| (b, tramp!(T_PLAYERSTEED, PlayerSteedFn)(this, p, mi))).collect();
    if !saved_steed(d.base_type, r, default, &others) {
        info!("content: sidecar says campaign {key} player {player} rode {id}, but the campaign holds steed type {r}, not its base {}; left vanilla", d.base_type);
        return r;
    }
    if r != d.base_type {
        info!("content: campaign {key} player {player} rode {id}: its base's record is held by the other player, who rode one of the same base");
    }
    PENDING.with(|p| {
        let mut v = p.get();
        v[player as usize] = d.index + 1;
        p.set(v);
    });
    d.base_type
}

unsafe extern "C-unwind" fn h_applyapp(this: Ptr, p1: Ptr, p2: Ptr, a: Ptr, b: Ptr, c: Ptr, d: Ptr, e: Ptr, f: Ptr, g: Ptr, h: Ptr, mi: *const c_void) {
    struct Scope(bool);
    impl Drop for Scope {
        fn drop(&mut self) {
            IN_APPLY.with(|c| c.set(self.0));
            PENDING.with(|p| p.set([0; 2]));
        }
    }
    let _s = Scope(IN_APPLY.with(|c| c.replace(true)));
    tramp!(T_APPLYAPP, ApplyAppFn)(this, p1, p2, a, b, c, d, e, f, g, h, mi);
    // ApplyAppearance writes the campaign's (base) type into each new steed right after
    // Instantiate (live run: the redirected grey warhorse came back as SteedType 7, and the next
    // save dropped its sidecar entry). A ridden steed made from a template carries the marker
    // in its name: give it its mod type back.
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Some(sh) = crate::shared() else { return };
        let rt = &sh.rt;
        for p in [p1, p2] {
            if p.is_null() {
                continue;
            }
            let Some(st) = field_ptr(rt, p, "_steed") else { continue };
            restamp(rt, st);
        }
    }));
}

/// A steed whose GameObject name carries a loaded mod marker gets the mod's `SteedType` back.
unsafe fn restamp(rt: &Runtime, steed: Ptr) -> Option<i32> {
    let name = get_obj(rt, steed, "get_gameObject").and_then(|g| obj_name(rt, g))?;
    let d = parse_marker(&name).and_then(def_of_id)?;
    let a = field_addr(rt, steed, "steedType")?;
    let was = *(a as *const i32);
    if was != d.mod_type {
        *(a as *mut i32) = d.mod_type;
        info!("content: '{name}' type {was} -> {} (ApplyAppearance wrote its base's)", d.mod_type);
    }
    Some(d.mod_type)
}

// Campaign arrays are indexed by SteedType, and the getters have no bound check: a mod type
// reads and writes its base's record (ECOSYSTEM 2.6: saves only hold vanilla values).
unsafe extern "C-unwind" fn h_status(this: Ptr, ty: i32, mi: *const c_void) -> SteedStatus {
    tramp!(T_STATUS, StatusFn)(this, mapped(ty), mi)
}

unsafe extern "C-unwind" fn h_setstatus(this: Ptr, ty: i32, pos: i32, player: i32, land: i32, mi: *const c_void) {
    tramp!(T_SETSTATUS, SetStatusFn)(this, mapped(ty), pos, player, land, mi)
}

unsafe extern "C-unwind" fn h_unlocked(this: Ptr, ty: i32, mi: *const c_void) -> u8 {
    tramp!(T_UNLOCKED, UnlockedFn)(this, mapped(ty), mi)
}

unsafe extern "C-unwind" fn h_setused(this: Ptr, ty: i32, used: u8, mi: *const c_void) {
    tramp!(T_SETUSED, SetUsedFn)(this, mapped(ty), used, mi)
}

thread_local! {
    /// Inside `Player.Ride`: (rider's global slot, the steed's current net id or -1).
    static RIDE: Cell<Option<(i32, i16)>> = const { Cell::new(None) };
}

/// Set around `Player.Ride` (nplayer.rs `h_ride`) on the game that registers steeds, so a mod steed
/// keeps the net id it has and a new one gets its rider's. Restored on drop, also when the game
/// throws out of Ride.
pub struct RideScope(Option<(i32, i16)>);

impl RideScope {
    pub unsafe fn enter(rt: &Runtime, slot: i32, steed: Ptr) -> Option<RideScope> {
        if !packs_live() || steed.is_null() {
            return None;
        }
        if IN_APPLY.with(|c| c.get()) {
            // ApplyAppearance wrote the base type into it. Ride registers it by type: two players'
            // steeds of one base would share the base's id, and the game then puts both players on
            // the steed found under it.
            restamp(rt, steed);
        }
        if def_of_type(field_i32(rt, steed, "steedType")?).is_none() {
            return None;
        }
        let have = crate::nplayer::net_id_of(rt, steed).unwrap_or(-1);
        Some(RideScope(RIDE.with(|c| c.replace(Some((slot, have))))))
    }
}

impl Drop for RideScope {
    fn drop(&mut self) {
        RIDE.with(|c| c.set(self.0));
    }
}

/// `Player.UpdateLocalPlayerModel()`: the host sends a player's look (a new ruler, crown or coat)
/// with the id of the steed it rides, found by type. For a pack steed that must be the id the
/// steed has: a joined game makes a second steed for an id it does not know.
unsafe extern "C-unwind" fn h_localmodel(this: Ptr, mi: *const c_void) {
    let _ride = catch_unwind(AssertUnwindSafe(|| {
        let rt = &crate::shared()?.rt;
        RideScope::enter(rt, crate::nplayer::rider_slot(rt, this), field_ptr(rt, this, "_steed")?)
    }))
    .ok()
    .flatten();
    tramp!(T_LOCALMODEL, VoidFn)(this, mi)
}

/// The net id for a steed of `d`: the one it has; its rider's slot id; else the first free one of
/// the steed's twelve (`taken` is asked once per id).
pub fn pick_net_id(d: &SteedDef, ride: Option<(i32, i16)>, taken: impl Fn(i16) -> bool) -> i16 {
    let block = net_id(d, 0) as i16..net_id(d, SLOTS) as i16;
    if let Some((_, have)) = ride {
        if block.contains(&have) {
            return have;
        }
    }
    let own = ride.filter(|r| (0..SLOTS).contains(&r.0)).map(|r| net_id(d, r.0) as i16);
    own.into_iter().chain(block.clone()).find(|i| !taken(*i)).unwrap_or(block.start)
}

/// `NetworkPostbox.SteedTypeToCode(type)`: a mod steed's net id from its own block of the 100-699
/// range, one per player slot ([`pick_net_id`]). Where its pack may not be used: the base's id.
unsafe extern "C-unwind" fn h_code(ty: i32, mi: *const c_void) -> i16 {
    if let Some(d) = def_of_type(ty) {
        let id = catch_unwind(AssertUnwindSafe(|| {
            let sh = crate::shared()?;
            usable(part(&sh.rt), &d).then(|| pick_net_id(&d, RIDE.with(|c| c.get()), |i| id_taken(i) == Some(true)))
        }))
        .ok()
        .flatten();
        let Some(id) = id else { return tramp!(T_CODE, CodeFn)(d.base_type, mi) };
        if !std::mem::replace(&mut lock(&REG).net_logged, true) {
            info!("content: {} uses net id {id}", id_of(&d));
        }
        return id;
    }
    tramp!(T_CODE, CodeFn)(to_base(ty), mi)
}

/// Whether a net id is registered (`NetworkPostbox.GetObjectFromID(id, Dynamic)`, the table the
/// fixed steed ids live in, as N-player's 700-899 block).
fn id_taken(id: i16) -> Option<bool> {
    unsafe {
        let sh = crate::shared()?;
        let rt = &sh.rt;
        let pb = rt.call_static(ACS, "", "NetworkPostbox", "get_Instance", &mut []).ok().filter(|p| !p.is_null())?;
        let mut sid = id;
        let mut ty: i32 = 1;
        let r = invoke_inst(rt, pb, "GetObjectFromID", &mut [&mut sid as *mut i16 as *mut c_void, &mut ty as *mut i32 as *mut c_void]).ok()?;
        Some(crate::overlay::alive(rt, r))
    }
}

/// `SteedX.GetPrefabPath(type)`: a mod type gives its base's path.
unsafe extern "C-unwind" fn h_path(ty: i32, mi: *const c_void) -> Ptr {
    tramp!(T_PATH, PathFn)(to_base(ty), mi)
}

/// `Steed.RetrieveData()`: the saved `SteedData` holds the base type (the GameObject name keeps
/// the marker).
unsafe extern "C-unwind" fn h_retrieve(this: Ptr, mi: *const c_void) -> Ptr {
    let r = tramp!(T_RETRIEVE, RetrieveFn)(this, mi);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Some(sh) = crate::shared() else { return };
        let Some(a) = field_addr(&sh.rt, r, "steedType") else { return };
        let ty = *(a as *const i32);
        *(a as *mut i32) = mapped(ty);
    }));
    r
}

/// `Steed.ApplyData(data)`: a steed carrying a mod marker gets its mod type back.
unsafe extern "C-unwind" fn h_applydata(this: Ptr, data: Ptr, mi: *const c_void) {
    tramp!(T_APPLYDATA, ApplyDataFn)(this, data, mi);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Some(sh) = crate::shared() else { return };
        let rt = &sh.rt;
        let Some(name) = get_obj(rt, this, "get_gameObject").and_then(|g| obj_name(rt, g)) else { return };
        let Some(d) = parse_marker(&name).and_then(def_of_id) else { return };
        if !usable(part(rt), &d) {
            return;
        }
        if let Some(a) = field_addr(rt, this, "steedType") {
            *(a as *mut i32) = d.mod_type;
        }
    }));
}

/// `IslandSaveData.TryCreateOrFind(objectData)`: an object saved with a mod marker in its name is
/// created as its base (the game's own path), then turned into the mod steed.
unsafe extern "C-unwind" fn h_create(od: Ptr, mi: *const c_void) -> Ptr {
    let r = tramp!(T_CREATE, CreateFn)(od, mi);
    if r.is_null() || od.is_null() {
        return r;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Some(sh) = crate::shared() else { return };
        let rt = &sh.rt;
        let Some(name) = field_ptr(rt, od, "name").and_then(|s| rt.read_string(s)) else { return };
        let Some(id) = parse_marker(&name) else { return };
        let Some(d) = def_of_id(id) else {
            info!("content: '{name}' loads as its base steed ({id} is not loaded)");
            return;
        };
        if !usable(part(rt), &d) {
            info!("content: '{name}' loads as its base steed ({id} may not be used in this session)");
            return;
        }
        let Some(steed) = get_obj(rt, r, "get_gameObject").and_then(|go| steed_of(rt, go)) else { return };
        match convert_live(rt, steed, &d) {
            Ok(()) => info!("content: '{name}' loaded as {}/{} (SteedType {})", d.pack, d.key, d.mod_type),
            Err(e) => warn!("content: '{name}': {e}; it stays the base steed"),
        }
    }));
    r
}

unsafe fn install_hooks(rt: &Runtime) -> usize {
    let mut n = 0;
    let mut hook = |class: &str, method: &str, argc: i32, h: usize, slot: &'static AtomicUsize| {
        let ptr = rt.class(ACS, "", class).and_then(|k| rt.method(k, method, argc)).and_then(|m| rt.method_pointer(m)).filter(|p| rt.in_module(*p));
        match ptr {
            Some(p) => match crate::detour::hook(p, ID, h, slot) {
                Ok(_) => {
                    info!("content: hooked {class}.{method} at GameAssembly+0x{:X}", p - rt.base);
                    n += 1;
                }
                Err(e) => error!("content: cannot hook {class}.{method}: {e}"),
            },
            None => error!("content: {class}.{method}/{argc} not found"),
        }
    };
    hook("BiomeSpecificAssets", "GetSteedByType", 1, h_getsteed as *const () as usize, &T_GETSTEED);
    hook("CampaignSaveData", "GetPlayerSteedType", 1, h_playersteed as *const () as usize, &T_PLAYERSTEED);
    hook("CampaignSaveData", "ApplyAppearance", 10, h_applyapp as *const () as usize, &T_APPLYAPP);
    hook("CampaignSaveData", "GetSteedStatus", 1, h_status as *const () as usize, &T_STATUS);
    hook("CampaignSaveData", "SetSteedStatus", 4, h_setstatus as *const () as usize, &T_SETSTATUS);
    hook("CampaignSaveData", "GetSteedUnlocked", 1, h_unlocked as *const () as usize, &T_UNLOCKED);
    hook("CampaignSaveData", "SetSteedUsed", 2, h_setused as *const () as usize, &T_SETUSED);
    hook("NetworkPostbox", "SteedTypeToCode", 1, h_code as *const () as usize, &T_CODE);
    hook("SteedX", "GetPrefabPath", 1, h_path as *const () as usize, &T_PATH);
    hook("Steed", "RetrieveData", 0, h_retrieve as *const () as usize, &T_RETRIEVE);
    hook("Steed", "ApplyData", 1, h_applydata as *const () as usize, &T_APPLYDATA);
    hook("IslandSaveData", "TryCreateOrFind", 1, h_create as *const () as usize, &T_CREATE);
    hook("Player", "UpdateLocalPlayerModel", 0, h_localmodel as *const () as usize, &T_LOCALMODEL);
    hook("BuffUnitsSteedAbility", "OnRiderActionStateChanged", 2, crate::gun::h_rider as *const () as usize, &crate::gun::T_RIDER);
    hook("NetworkSoftSimulator", "SendStop", 0, crate::gun::h_sendstop as *const () as usize, &crate::gun::T_SENDSTOP);
    hook("NetworkSoftSimulator", "SendVelocity", 2, crate::gun::h_sendvelocity as *const () as usize, &crate::gun::T_SENDVELOCITY);
    n
}

// ------------------------------------------------------------------ sidecar (game side)

unsafe fn current_campaign(rt: &Runtime) -> Option<crate::sidecar::CampaignNow> {
    let cs = rt.call_static(ACS, "", "CampaignSaveData", "get_current", &mut []).ok().filter(|p| !p.is_null())?;
    crate::sidecar::campaign_now(rt, cs)
}

unsafe fn save_folder(rt: &Runtime) -> Option<PathBuf> {
    let s = rt.call_static(CORE, "UnityEngine", "Application", "get_persistentDataPath", &mut []).ok()?;
    rt.read_string(s).map(PathBuf::from)
}

/// The old slot-keyed file (before campaign ids); only read to move its entries over.
unsafe fn legacy_path(rt: &Runtime) -> Option<PathBuf> {
    Some(save_folder(rt)?.join("kmp").join("content").join("ridden.toml"))
}

/// The ridden entries of this campaign (cached per key). The first time a campaign slot's id is
/// seen, the legacy slot-keyed entries of that slot move to the id file.
unsafe fn ensure_sidecar(rt: &Runtime, now: &crate::sidecar::CampaignNow) -> Vec<(i32, String)> {
    if let Some((k, e)) = lock(&REG).side.as_ref() {
        if *k == now.key {
            return e.clone();
        }
    }
    let root = crate::log::home_dir();
    if now.challenge.is_none() {
        if let Some(legacy) = legacy_path(rt) {
            match adopt_legacy_ridden_in(&root, &legacy, &now.key, now.index) {
                Ok(moved) if !moved.is_empty() => info!("content: moved {} ridden entr(ies) of slot {} from {} to campaign {}", moved.len(), now.index, legacy.display(), now.key),
                Ok(_) => {}
                Err(e) => warn!("content: legacy ridden sidecar: {e}"),
            }
        }
    }
    let entries = match crate::sidecar::load(ID, &now.key) {
        Ok(Some(j)) => ridden_from_json(&j),
        Ok(None) => vec![],
        Err(e) => {
            warn!("content: sidecar {}: {e}", now.key);
            vec![]
        }
    };
    lock(&REG).side = Some((now.key.clone(), entries.clone()));
    entries
}

/// Newest modification time of the game's own save files (`Release/`).
unsafe fn last_game_save(rt: &Runtime) -> Option<std::time::SystemTime> {
    let dir = save_folder(rt)?.join("Release");
    std::fs::read_dir(dir).ok()?.filter_map(|e| e.ok()?.metadata().ok()?.modified().ok()).max()
}

/// Once a second, alone or as host: what the campaign's players ride (player 0, and player 1 while
/// slot 1 is in; P3+ have no campaign record). A change becomes pending and is written to the
/// sidecar once the game's own save files are newer than the change, so the sidecar always
/// describes the game's last save.
unsafe fn tick_sidecar(rt: &Runtime) {
    let now = crate::win::tick_ms();
    {
        let mut r = lock(&REG);
        if now < r.next_poll || !r.defs.iter().any(|d| d.skipped.is_none()) {
            return;
        }
        r.next_poll = now + 1000;
    }
    if !matches!(part(rt), Part::Solo | Part::Host) {
        return;
    }
    let Some(now) = current_campaign(rt) else { return };
    let seen: Vec<(i32, Option<String>)> = crate::nplayer::seen_monarchs(rt)
        .into_iter()
        .filter(|m| m.slot <= 1)
        .filter_map(|m| Some((m.slot as i32, field_i32(rt, field_ptr(rt, m.monarch as Ptr, "_steed")?, "steedType")?)))
        .map(|(s, ty)| (s, def_of_type(ty).map(|d| id_of(&d))))
        .collect();
    if !seen.iter().any(|s| s.0 == 0) {
        return;
    }
    let saved = ensure_sidecar(rt, &now);
    let c = now.key.clone();
    let pending = {
        let mut r = lock(&REG);
        let want = ridden_now(&saved, r.side_pending.as_ref().filter(|p| p.0 == c).map(|p| p.1.as_slice()), &seen);
        // A change pending for another campaign (switched or deleted before the game saved) is
        // dropped: that campaign's last save never held it.
        let same = matches!(&r.side_pending, Some((pc, pw, _)) if *pc == c && *pw == want);
        if !same {
            r.side_pending = (saved != want).then(|| (c, want, std::time::SystemTime::now()));
        }
        r.side_pending.clone()
    };
    let Some((pc, entries, since)) = pending else { return };
    if !last_game_save(rt).is_some_and(|t| t > since) {
        return;
    }
    if crate::sidecar::key_deleted(&pc) {
        lock(&REG).side_pending = None;
        return;
    }
    let res = if entries.is_empty() { crate::sidecar::delete(ID, &pc).map(|_| crate::sidecar::path(ID, &pc).unwrap_or_default()) } else { crate::sidecar::save(ID, &pc, &ridden_json(&entries)) };
    match res {
        Ok(path) => {
            info!("content: sidecar {}: campaign {pc} (slot {}) ridden {entries:?} (after the game's save)", path.display(), now.slot);
            let mut r = lock(&REG);
            r.side = Some((pc, entries));
            r.side_pending = None;
        }
        Err(e) => warn!("content: sidecar {pc}: {e}"),
    }
}

fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    let dir = path.parent().ok_or("no parent folder")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

// ------------------------------------------------------------------ packs command

fn cmd_packs(_: &Json) -> Json {
    let Some(s) = crate::shared() else { return fail("failed", "runtime not up") };
    let rt = &s.rt;
    unsafe {
        let part = part(rt);
        let co_op = crate::steeds::status_json(rt);
        let now = if matches!(part, Part::Solo | Part::Host) { current_campaign(rt) } else { None };
        let side = now.as_ref().and_then(|n| crate::sidecar::path(ID, &n.key).ok()).map(|p| p.display().to_string());
        let legacy = legacy_path(rt).filter(|p| p.exists()).map(|p| p.display().to_string());
        let r = lock(&REG);
        let packs: Vec<Json> = r
            .packs
            .iter()
            .map(|p| {
                Json::obj()
                    .with("id", p.id.as_str())
                    .with("version", p.version.as_str())
                    .with("dir", p.dir.as_str())
                    .with("error", p.error.clone())
                    .with("multiplayer", p.multiplayer.as_str())
                    .with("hash", p.hash.as_ref().map(crate::packfiles::hex))
                    .with("bytes", p.bytes)
            })
            .collect();
        let session: Vec<Json> = r.session.iter().map(session_json).collect();
        let steeds: Vec<Json> = r
            .active()
            .iter()
            .map(|d| {
                let live = d.skipped.is_none();
                Json::obj()
                    .with("id", format!("{}/{}", d.pack, d.key))
                    .with("name", d.name.as_str())
                    .with("base", d.base.as_str())
                    .with("base_type", d.base_type)
                    .with("steed_type", live.then_some(d.mod_type))
                    .with("net_id_slot0", live.then(|| net_id(d, 0)))
                    .with("colours", d.colours.iter().map(|(f, _, c)| Json::obj().with("field", *f).with("value", hex(*c))).collect::<Vec<_>>())
                    .with("coat_of_arms", d.coat_of_arms)
                    .with("stats", d.muls.iter().map(|(f, m)| Json::obj().with("field", *f).with("mul", *m)).collect::<Vec<_>>())
                    .with("skipped", d.skipped.clone())
                    .with("weapon_layer", d.layer.clone())
                    .with("note", d.note.clone())
                    .with("usable_now", live && usable(part, d))
                    .with("template_built", live && r.templates.iter().any(|t| t.0 == d.index))
            })
            .collect();
        let ridden = |e: &[(i32, String)]| e.iter().map(|(p, id)| Json::obj().with("player", *p).with("id", id.as_str())).collect::<Vec<_>>();
        let pending = r.side_pending.as_ref().map(|(c, w, _)| Json::obj().with("campaign", c.as_str()).with("ridden", ridden(w)));
        Json::obj()
            .with("dirs", r.dirs.iter().map(|d| Json::from(d.as_str())).collect::<Vec<_>>())
            .with("packs", packs)
            .with("steeds", steeds)
            .with("session_packs", session)
            .with("co_op", co_op)
            .with("single_player", part == Part::Solo)
            .with("part", format!("{part:?}").to_lowercase())
            .with("hooks_live", packs_live())
            .with("sidecar", side)
            .with("campaign", now.as_ref().map(|n| Json::obj().with("key", n.key.as_str()).with("slot", n.slot.as_str())))
            .with("legacy_sidecar", legacy)
            .with(
                "sidecar_saved",
                r.side.as_ref().map(|(k, e)| Json::obj().with("campaign", k.as_str()).with("ridden", ridden(e))),
            )
            .with("sidecar_pending", pending)
            .with("converted", r.converted)
            .with("redirected", r.redirected)
            .with("mapped", r.mapped)
    }
}

pub fn session_json(p: &SessionPack) -> Json {
    Json::obj()
        .with("id", p.id.as_str())
        .with("version", p.version.as_str())
        .with("hash", crate::packfiles::hex(&p.hash))
        .with("source", p.source)
        .with("bytes", p.bytes)
        .with("ms", p.ms)
        .with("dir", p.dir.as_str())
        .with(
            "steeds",
            p.defs.iter().map(|d| Json::obj().with("id", format!("{}/{}", d.pack, d.key)).with("steed_type", d.skipped.is_none().then_some(d.mod_type)).with("skipped", d.skipped.clone())).collect::<Vec<_>>(),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    const GREY: &str = "[entry]\nkey = \"grey_warhorse\"\ntype = \"steed\"\nname = \"Grey warhorse\"\n[base]\nprefab = \"P1Warhorse\"\n[look]\nbody = \"P1Warhorse\"\ncoat_color = \"#979cab\"\nmane_color = \"#a11717\"\nrecolor_to_coat_of_arms = false\n[stats]\nrun_speed = 1.1\nwalk_speed = 1\n[power]\npower_weight = 3\n";

    #[test]
    fn parses_a_recoloured_steed() {
        let d = parse_steed("steeds-extra", "grey_warhorse", GREY).unwrap().unwrap();
        assert_eq!(d.base, "P1Warhorse");
        assert_eq!(d.skipped, None);
        assert_eq!(d.colours.len(), 2);
        assert_eq!((d.colours[0].0, d.colours[0].1), ("maneColor", "set_recolorA"));
        assert_eq!(hex(d.colours[1].2), "#979cab");
        assert_eq!(d.coat_of_arms, Some(false));
        assert_eq!(d.muls, vec![("walkSpeed", 1.0), ("runSpeed", 1.1)]);
    }

    #[test]
    fn unbuilt_features_are_skipped_not_failed() {
        let gun = GREY.replace("[power]", "[ability]\nkind = \"mounted_gun\"\nweapon = \"chain_gun\"\nprojectile = \"b\"\nfire_rate = 10\nrange_px = 192\noverheat_after_s = 4.0\ncool_s = 2.5\n[power]");
        assert!(parse_steed("p", "grey_warhorse", &gun).unwrap().unwrap().skipped.unwrap().contains("needs [look] weapon_layer"));
        // With a weapon layer it loads (its files and its gun are checked by load_packs_full).
        let shown = gun.replace("[stats]", "weapon_layer = \"src/w.toml\"\n[stats]");
        let d = parse_steed("p", "grey_warhorse", &shown).unwrap().unwrap();
        assert_eq!((d.skipped, d.layer.as_deref()), (None, Some("src/w.toml")));
        assert_eq!(d.gun.unwrap().projectile, "b");
        assert!(parse_steed("p", "grey_warhorse", &gun.replace("cool_s = 2.5\n", "")).unwrap_err().contains("cool_s"));
        let remap = GREY.replacen("prefab = \"P1Warhorse\"", "prefab = \"Lizard\"", 1);
        assert!(parse_steed("p", "grey_warhorse", &remap).unwrap().unwrap().skipped.unwrap().contains("frame remap"));
        let probe = GREY.replacen("prefab = \"P1Warhorse\"", "prefab = \"probe:spit_ability\"", 1);
        assert!(parse_steed("p", "grey_warhorse", &probe).unwrap().unwrap().skipped.is_some());
    }

    #[test]
    fn bad_entries_fail() {
        assert!(parse_steed("p", "other", GREY).is_err());
        assert!(parse_steed("p", "grey_warhorse", &GREY.replace("#979cab", "grey")).is_err());
        assert!(parse_steed("p", "grey_warhorse", &GREY.replace("run_speed = 1.1", "run_speed = 0.0")).is_err());
        assert_eq!(parse_steed("p", "b", "[entry]\nkey = \"b\"\ntype = \"projectile\"\n").unwrap(), None);
    }

    #[test]
    fn ids_follow_the_sorted_pack_key_list() {
        let mk = |pack: &str, key: &str| {
            let mut d = parse_steed(pack, "grey_warhorse", GREY).unwrap().unwrap();
            d.key = key.into();
            d
        };
        let mut skipped = mk("a", "skip");
        skipped.skipped = Some("x".into());
        let mut v = vec![mk("b", "z"), skipped, mk("a", "y"), mk("a", "x")];
        assign_ids(&mut v);
        let got: Vec<(String, i32, i32)> = v.iter().map(|d| (format!("{}/{}", d.pack, d.key), d.mod_type, if d.skipped.is_none() { net_id(d, 2) } else { -1 })).collect();
        let want: Vec<(String, i32, i32)> = vec![("a/skip".into(), -1, -1), ("a/x".into(), 100, 102), ("a/y".into(), 101, 114), ("b/z".into(), 102, 126)];
        assert_eq!(got, want);
    }

    #[test]
    fn a_hosts_own_packs_do_not_move_the_shared_ids() {
        let mk = |pack: &str, shared: bool| {
            let mut d = parse_steed(pack, "grey_warhorse", GREY).unwrap().unwrap();
            d.shared = shared;
            d
        };
        let mut host = vec![mk("a-host-only", false), mk("z-shared", true), mk("b-shared", true)];
        let mut joiner = vec![mk("z-shared", true), mk("b-shared", true)];
        assign_ids(&mut host);
        assign_ids(&mut joiner);
        let ids = |v: &[SteedDef]| v.iter().filter(|d| d.shared).map(|d| (d.pack.clone(), d.mod_type, d.index)).collect::<Vec<_>>();
        assert_eq!(ids(&host), ids(&joiner));
        assert_eq!(host.iter().find(|d| !d.shared).unwrap().mod_type, MOD_TYPE_BASE + 2);
        assert!(usable(Part::Host, &joiner[0]) && usable(Part::Client, &joiner[0]) && !usable(Part::Foreign, &joiner[0]));
        assert!(usable(Part::Solo, host.last().unwrap()) && !usable(Part::Host, host.last().unwrap()));
    }

    #[test]
    fn a_steed_keeps_its_net_id_and_a_new_one_gets_its_riders() {
        let mut d = parse_steed("p", "grey_warhorse", GREY).unwrap().unwrap();
        (d.mod_type, d.index) = (101, 1);
        let free = |_: i16| false;
        assert_eq!(pick_net_id(&d, None, free), 112);
        assert_eq!(pick_net_id(&d, Some((3, -1)), free), 115, "a new steed: its rider's slot");
        assert_eq!(pick_net_id(&d, Some((3, 117)), |_| true), 117, "a steed that has one keeps it");
        assert_eq!(pick_net_id(&d, Some((3, 924)), free), 115, "an id outside its block is not its own");
        assert_eq!(pick_net_id(&d, Some((3, -1)), |i| i == 115 || i == 112), 113, "the slot's id is taken: the first free one");
        assert_eq!(pick_net_id(&d, Some((40, -1)), free), 112);
    }

    #[test]
    fn a_player_who_leaves_before_the_save_keeps_their_entry() {
        let e = |p: i32, s: &str| (p, s.to_string());
        let on = |p: i32, s: &str| (p, Some(s.to_string()));
        let both = ridden_now(&[], None, &[on(0, "p/grey"), on(1, "p/gun")]);
        assert_eq!(both, vec![e(0, "p/grey"), e(1, "p/gun")]);
        assert_eq!(ridden_now(&[], Some(&both), &[on(0, "p/grey")]), both, "player 2 left");
        assert_eq!(ridden_now(&[], Some(&both), &[on(0, "p/grey"), (1, None)]), vec![e(0, "p/grey")], "player 2 changed to a vanilla steed");
        assert_eq!(ridden_now(&both, None, &[(0, None)]), vec![e(1, "p/gun")], "nothing waiting: over the last save");
    }

    #[test]
    fn two_players_on_one_base_both_get_their_steed_back() {
        assert!(saved_steed(7, 7, false, &[]), "the campaign agrees");
        assert!(!saved_steed(7, 34, false, &[(7, 7)]), "it rides something else now");
        assert!(!saved_steed(7, 8, true, &[]), "the default horse alone proves nothing");
        assert!(saved_steed(7, 8, true, &[(7, 7)]), "the other player holds the shared record");
        assert!(!saved_steed(7, 8, true, &[(7, 9)]) && !saved_steed(7, 8, true, &[(6, 6)]));
    }

    #[test]
    fn markers_round_trip() {
        let d = parse_steed("steeds-extra", "grey_warhorse", GREY).unwrap().unwrap();
        let name = format!("Warhorse P1 {}(Clone)", marker(&d));
        assert_eq!(parse_marker(&name), Some("steeds-extra/grey_warhorse"));
        assert_eq!(parse_marker("Warhorse P1(Clone)"), None);
        assert_eq!(parse_marker("x [kmp:] y"), None);
        assert_eq!(parse_marker("x [kmp:a/] y"), None);
    }

    #[test]
    fn sidecar_round_trip_and_updates() {
        let e = sidecar_set(&[], 2, 0, Some("steeds-extra/grey_warhorse"));
        let e = sidecar_set(&e, 0, 1, Some("p/k"));
        let text = sidecar_text(&e);
        assert_eq!(sidecar_parse(&text), vec![(0, 1, "p/k".to_string()), (2, 0, "steeds-extra/grey_warhorse".to_string())]);
        assert_eq!(sidecar_set(&e, 2, 0, None), vec![(0, 1, "p/k".to_string())]);
    }

    #[test]
    fn ridden_file_round_trip() {
        let e = ridden_set(&[], 1, Some("p/k"));
        let e = ridden_set(&e, 0, Some("steeds-extra/grey_warhorse"));
        let j = Json::parse(&ridden_json(&e).dump()).unwrap();
        assert_eq!(ridden_from_json(&j), vec![(0, "steeds-extra/grey_warhorse".to_string()), (1, "p/k".to_string())]);
        assert_eq!(ridden_set(&e, 1, None), vec![(0, "steeds-extra/grey_warhorse".to_string())]);
        assert!(ridden_from_json(&Json::obj()).is_empty());
        assert!(ridden_from_json(&Json::obj().with("ridden", Json::obj().with("px", "a").with("p2", 3))).is_empty(), "bad keys and values are skipped");
    }

    fn tmp(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("kmp-content-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        p
    }

    #[test]
    fn legacy_slot_entries_follow_deletes_restarts_and_delete_everything() {
        let e = vec![(0, 0, "a/0".to_string()), (1, 0, "a/1".to_string()), (2, 0, "a/2".to_string()), (3, 1, "a/3".to_string())];
        assert_eq!(legacy_after(&e, LegacySlotChange::Deleted(1)), vec![(0, 0, "a/0".to_string()), (1, 0, "a/2".to_string()), (2, 1, "a/3".to_string())], "slot 1 goes, later slots move down");
        assert_eq!(legacy_after(&e, LegacySlotChange::Replaced(2)), vec![(0, 0, "a/0".to_string()), (1, 0, "a/1".to_string()), (3, 1, "a/3".to_string())], "a new campaign in slot 2 takes nothing");
        assert!(legacy_after(&e, LegacySlotChange::Wiped).is_empty());
        assert_eq!(legacy_after(&e, LegacySlotChange::Present(vec![0, 1, 2])), e[..3].to_vec(), "slot 3 is empty in the loaded save: its entry is stale");
        let root = tmp("legacy-change");
        let file = root.join("kmp").join("content").join("ridden.toml");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, sidecar_text(&e)).unwrap();
        legacy_slot_change(&root, LegacySlotChange::Deleted(0));
        assert_eq!(sidecar_parse(&std::fs::read_to_string(&file).unwrap()), vec![(0, 0, "a/1".to_string()), (1, 0, "a/2".to_string()), (2, 1, "a/3".to_string())]);
        // After the shift the steed of the old slot 2 is adopted by the campaign now in slot 1.
        let moved = adopt_legacy_ridden_in(&root, &file, "kmoved", 1).unwrap();
        assert_eq!(moved, vec![(0, "a/2".to_string())]);
        legacy_slot_change(&root, LegacySlotChange::Wiped);
        assert!(!file.exists(), "delete everything removes the old file");
        legacy_slot_change(&root, LegacySlotChange::Wiped); // no file: no-op
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn legacy_slot_entries_move_to_the_campaign_id_once() {
        let root = tmp("legacy");
        let legacy = root.join("save").join("kmp").join("content").join("ridden.toml");
        std::fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        std::fs::write(&legacy, sidecar_text(&[(2, 0, "steeds-extra/grey_warhorse".into()), (3, 0, "p/k".into())])).unwrap();
        let moved = adopt_legacy_ridden_in(&root, &legacy, "kaaaa", 2).unwrap();
        assert_eq!(moved, vec![(0, "steeds-extra/grey_warhorse".to_string())]);
        let j = crate::sidecar::load_in(&root, ID, "kaaaa").unwrap().unwrap();
        assert_eq!(ridden_from_json(&j), moved);
        assert_eq!(sidecar_parse(&std::fs::read_to_string(&legacy).unwrap()), vec![(3, 0, "p/k".to_string())], "the other slot stays in the old file");
        // A second campaign seen in slot 2 later (the first one moved away) takes nothing.
        assert!(adopt_legacy_ridden_in(&root, &legacy, "kbbbb", 2).unwrap().is_empty());
        // The id file exists: never overwritten from the old file.
        std::fs::write(&legacy, sidecar_text(&[(2, 0, "x/y".into()), (3, 0, "p/k".into())])).unwrap();
        assert!(adopt_legacy_ridden_in(&root, &legacy, "kaaaa", 2).unwrap().is_empty());
        assert_eq!(ridden_from_json(&crate::sidecar::load_in(&root, ID, "kaaaa").unwrap().unwrap()), vec![(0, "steeds-extra/grey_warhorse".to_string())]);
        // The last slot taken removes the old file.
        std::fs::write(&legacy, sidecar_text(&[(3, 0, "p/k".into())])).unwrap();
        assert_eq!(adopt_legacy_ridden_in(&root, &legacy, "kcccc", 3).unwrap().len(), 1);
        assert!(!legacy.exists());
        // A deleted campaign's file goes with it (the core's delete covers the content folder).
        let gone = crate::sidecar::delete_campaign_files_in(&root, "kaaaa");
        assert_eq!(gone.len(), 1);
        assert!(crate::sidecar::load_in(&root, ID, "kcccc").unwrap().is_some(), "another campaign's file stays");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn hex_colours() {
        assert_eq!(parse_hex("#a11717").map(hex).as_deref(), Some("#a11717"));
        assert_eq!(parse_hex("a11717z"), None);
        assert_eq!(hex([0.0, 0.0, 0.0, 0.0]), "#00000000");
    }

    #[test]
    fn steed_status_is_the_games_16_bytes() {
        assert_eq!(std::mem::size_of::<SteedStatus>(), 16);
    }

    #[test]
    fn the_example_pack_loads() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packs");
        let (packs, defs) = load_packs(&[root]);
        assert!(packs.iter().any(|p| p.id == "steeds-extra" && p.error.is_none()), "{packs:?}");
        // The chain gun's sheet is rendered locally by tools/art (gitignored): with it the chain
        // gun loads and sorts first; without it, it is skipped.
        // A missing or stale local sheet skips the chain gun with a sheet reason (both cases are
        // covered in the_chaingun_loads_once_its_sheet_exists); it never fails the pack.
        let gun = defs.iter().find(|d| d.key == "chaingun").expect("chaingun");
        let p = packs.iter().find(|p| p.id == "steeds-extra").unwrap();
        assert_eq!((p.multiplayer.as_str(), p.version.as_str()), ("client_required", "0.1.0"));
        assert!(p.hash.is_some() && p.bytes > 0);
        let gun_live = gun.skipped.is_none();
        if let Some(why) = &gun.skipped {
            assert!(why.contains("sprites/chaingun_weapon.png"), "{why}");
        }
        let grey = defs.iter().find(|d| d.key == "grey_warhorse").expect("grey_warhorse");
        assert_eq!((grey.mod_type, grey.skipped.clone()), (MOD_TYPE_BASE + gun_live as i32, None));
    }

    /// A pack turned off in `[packs]` is listed with the reason and gives no entries and no bundle.
    #[test]
    fn a_pack_turned_off_loads_nothing() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packs");
        let (packs, defs, bundles) = load_packs_with(&[root], |id| id != "steeds-extra");
        let p = packs.iter().find(|p| p.id == "steeds-extra").expect("listed");
        assert_eq!((p.error.as_deref(), p.hash), (Some(PACK_OFF), None));
        assert!(defs.iter().all(|d| d.pack != "steeds-extra") && !bundles.contains_key("steeds-extra"));
    }

    /// A copy of the example pack: without its sheet the chain gun is skipped and the grey
    /// warhorse is SteedType 100; with a sheet of the right size the chain gun loads (look only until its bullet sheets exist)
    /// and takes 100 (sorted pack/key list), the grey warhorse 101.
    #[test]
    fn the_chaingun_loads_once_its_sheet_exists() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packs/steeds-extra");
        let tmp = std::env::temp_dir().join(format!("kmp-layer-test-{}", std::process::id()));
        let pack = tmp.join("steeds-extra");
        let _ = std::fs::remove_dir_all(&tmp);
        for sub in ["content", "src"] {
            std::fs::create_dir_all(pack.join(sub)).unwrap();
            for e in std::fs::read_dir(src.join(sub)).unwrap() {
                let e = e.unwrap();
                std::fs::copy(e.path(), pack.join(sub).join(e.file_name())).unwrap();
            }
        }
        std::fs::copy(src.join("mod.toml"), pack.join("mod.toml")).unwrap();
        let (_, defs) = load_packs(&[tmp.clone()]);
        let gun = defs.iter().find(|d| d.key == "chaingun").unwrap();
        assert!(gun.skipped.as_deref().unwrap_or("").contains("sprites/chaingun_weapon.png is missing"), "{:?}", gun.skipped);
        assert_eq!(defs.iter().find(|d| d.key == "grey_warhorse").unwrap().mod_type, MOD_TYPE_BASE);
        let spec = crate::layer::parse_spec("chaingun_weapon", &std::fs::read_to_string(pack.join("src/chaingun_weapon.toml")).unwrap()).unwrap();
        let (w, h) = spec.sheet_size();
        std::fs::create_dir_all(pack.join("sprites")).unwrap();
        std::fs::write(pack.join("sprites/chaingun_weapon.png"), crate::png::tests_support::blank_png(w as u32, h as u32)).unwrap();
        let (_, defs) = load_packs(&[tmp.clone()]);
        let gun = defs.iter().find(|d| d.key == "chaingun").unwrap();
        assert_eq!((gun.skipped.clone(), gun.mod_type), (None, MOD_TYPE_BASE));
        assert!(gun.note.as_deref().unwrap().contains("look only") && gun.note.as_deref().unwrap().contains("chaingun_bullet.png"), "{:?}", gun.note);
        for (asset, w, h) in [("chaingun_bullet", 19, 6), ("chaingun_impact", 28, 10)] {
            std::fs::write(pack.join(format!("sprites/{asset}.png")), crate::png::tests_support::blank_png(w, h)).unwrap();
        }
        let (_, full) = load_packs(&[tmp.clone()]);
        let armed = full.iter().find(|d| d.key == "chaingun").unwrap();
        assert_eq!((armed.note.clone(), armed.bullet.as_ref().map(|b| b.hit_damage)), (None, Some(1)));
        // A looped impact would pile up objects: the steed stays look only.
        let spark = pack.join("src/chaingun_impact.toml");
        let once = std::fs::read_to_string(&spark).unwrap();
        std::fs::write(&spark, once.replace("loop = false", "loop = true")).unwrap();
        let (_, looped) = load_packs(&[tmp.clone()]);
        assert!(looped.iter().find(|d| d.key == "chaingun").unwrap().note.as_deref().unwrap().contains("must play once"));
        std::fs::write(&spark, once).unwrap();
        assert_eq!(defs.iter().find(|d| d.key == "grey_warhorse").unwrap().mod_type, MOD_TYPE_BASE + 1);
        // Wrong size: skipped with the reason.
        std::fs::write(pack.join("sprites/chaingun_weapon.png"), crate::png::tests_support::blank_png(w as u32 + 1, h as u32)).unwrap();
        let (_, defs) = load_packs(&[tmp.clone()]);
        assert!(defs.iter().find(|d| d.key == "chaingun").unwrap().skipped.as_deref().unwrap().contains("its spec needs"));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn manifests_are_checked() {
        use crate::packfiles::tests::f;
        let entry = f("content/a.toml", b"[entry]\nkey = \"a\"\ntype = \"projectile\"\n[base]\nprefab = \"arrow\"\n[look]\nsprite = \"src/a.toml\"\n");
        let man = |s: &str| vec![f("mod.toml", s.as_bytes()), entry.clone()];
        let good = "id = \"p\"\nversion = \"1.2.3\"\nkind = \"data\"\nmultiplayer = \"client_required\"\n";
        assert_eq!(read_pack_files(&man(good), "p").unwrap().1, "client_required");
        assert!(read_pack_files(&man(good), "q").is_err(), "id differs from the folder");
        assert!(read_pack_files(&man(&good.replace("data", "code")), "p").is_err());
        assert!(read_pack_files(&man(&good.replace("client_required", "client_only")), "p").is_err());
        assert!(read_pack_files(&man(&good.replace("1.2.3", "1.2")), "p").is_err());
    }
}
