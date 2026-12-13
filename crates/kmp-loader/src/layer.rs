//! Weapon layer (content mod; SPRITE-STUDIO §2.5 and §8.1, PACKS §4.1), and the sheets of the
//! gun's bullet and impact (gun.rs), which share its spec reader and sprite builder.
//!
//! A pack steed with `[look] weapon_layer` gets our own sprite sheet drawn on its rider anchor:
//! the sheet is `<pack>/sprites/<asset id>.png` (exported by `tools/art`, never committed), laid
//! out as `gen_steed_sheet.py` does (one row per `[sequence.*]` in file order, one cell per key,
//! 1 px gutters). Each cell becomes a 32 ppu, point-filtered sprite with the spec's pivot.
//!
//! At runtime (every player's ridden steed) a child GameObject with a
//! `SpriteRenderer` sits under the steed's `Rider Offset Anchor` (`Steed.riderAnchor`), so the
//! body clips move it as they move the rider. It takes the steed's plain lit material
//! (`Pow-Diffuse`, used by its hoof puff: biome light and ambient like the body, and no recolour
//! keys, so our greys and golds are never recoloured: decision 24), the rider's sorting layer, and
//! an order just above the rider's top layer (`front_rider`) or just above the body
//! (`behind_rider`). The game turns a steed by a negative x scale on its root (seen live), which
//! mirrors our child for free; a rider `flipX` is copied too in case a steed uses that.
//!
//! The `mounted_gun` ability (gun.rs) owns the state of every player's layer whose gun is at work
//! (`drive`): the layer shows the key of the gun's phase on the gun's clock (game time, so a paused
//! game holds the frame). Otherwise a layer plays `rest`; the local monarch's also plays a
//! sequence a ctl command asks for (`content.layer`), on its own clock at the spec's `tick_hz`.

use crate::content::{fail, field_i32, field_ptr, get_obj, obj_name, ridden_steed};
use crate::coop::{invoke_inst, lock};
use crate::il2cpp::{Ptr, Runtime};
use crate::json::Json;
use std::ffi::c_void;
use std::sync::Mutex;

const CORE: &str = "UnityEngine.CoreModule.dll";
pub const PPU: f32 = 32.0;

// ------------------------------------------------------------------ spec (pure)

#[derive(Clone, Debug, PartialEq)]
pub struct Seq {
    pub name: String,
    pub looped: bool,
    pub tick_hz: u32,
    pub length: u32,
    pub keys: Vec<u32>,
    /// The emit point fired on each key ("" = none).
    pub emit: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LayerSpec {
    pub id: String,
    pub canvas: (i32, i32),
    pub pivot: (i32, i32),
    pub mount: String,
    /// `front_rider` (default) or `behind_rider`.
    pub sorting: String,
    pub seqs: Vec<Seq>,
    /// `[emit.*]` points in layer px from the canvas bottom-left (part origin + `at`).
    pub emits: Vec<(String, (i32, i32))>,
}

/// Reads a weapon layer spec (`src/<id>.toml`).
pub fn parse_spec(expect_id: &str, text: &str) -> Result<LayerSpec, String> {
    parse_sheet(expect_id, text, "weapon_layer")
}

/// Reads a sheet spec of the given `[asset] kind` (`weapon_layer`, `projectile`, `effect`).
/// Sequences keep their file order (the sheet's row order).
pub fn parse_sheet(expect_id: &str, text: &str, kind: &str) -> Result<LayerSpec, String> {
    use crate::config::Value;
    let (m, errs) = crate::config::parse(text);
    if let Some(e) = errs.first() {
        return Err(e.clone());
    }
    let s = |k: &str| match m.get(k) {
        Some(Value::Str(v)) => Some(v.clone()),
        _ => None,
    };
    let pair = |k: &str| match m.get(k) {
        Some(Value::Ints(v)) if v.len() == 2 => Some((v[0] as i32, v[1] as i32)),
        _ => None,
    };
    let id = s("asset.id").ok_or("[asset] id missing")?;
    if id != expect_id {
        return Err(format!("asset id '{id}' differs from the file name '{expect_id}'"));
    }
    if s("asset.kind").as_deref() != Some(kind) {
        return Err(format!("[asset] kind must be {kind}"));
    }
    if !matches!(m.get("asset.ppu"), Some(Value::Int(32))) {
        return Err("[asset] ppu must be 32".into());
    }
    let canvas = pair("asset.canvas").filter(|c| c.0 > 0 && c.1 > 0 && c.0 <= 256 && c.1 <= 256).ok_or("[asset] canvas must be [w, h], 1..256")?;
    let pivot = pair("asset.pivot").filter(|p| p.0 >= 0 && p.1 >= 0 && p.0 < canvas.0 && p.1 < canvas.1).ok_or("[asset] pivot must be [x, y] inside the canvas")?;
    let mount = s("asset.mount").unwrap_or_else(|| "rider_offset_anchor".into());
    if mount != "rider_offset_anchor" {
        return Err(format!("[asset] mount '{mount}' is not drawn yet (rider_offset_anchor only)"));
    }
    let sorting = s("runtime.sorting").unwrap_or_else(|| "front_rider".into());
    if sorting != "front_rider" && sorting != "behind_rider" {
        return Err("[runtime] sorting must be front_rider or behind_rider".into());
    }
    let mut names: Vec<String> = Vec::new();
    for line in text.lines() {
        let l = line.split('#').next().unwrap_or("").trim();
        if let Some(n) = l.strip_prefix("[sequence.").and_then(|r| r.strip_suffix(']')) {
            if !names.iter().any(|x| x == n) {
                names.push(n.trim().to_string());
            }
        }
    }
    if names.is_empty() {
        return Err("no [sequence.*]".into());
    }
    let mut seqs = Vec::new();
    for n in names {
        let p = format!("sequence.{n}");
        let looped = matches!(m.get(&format!("{p}.loop")), Some(Value::Bool(true)));
        let tick_hz = match m.get(&format!("{p}.tick_hz")) {
            Some(Value::Int(v)) if [4, 6, 8, 10, 12, 15, 30, 60].contains(v) => *v as u32,
            _ => return Err(format!("[{p}] tick_hz must be a game frame rate")),
        };
        let length = match m.get(&format!("{p}.length_ticks")) {
            Some(Value::Int(v)) if *v > 0 => *v as u32,
            _ => return Err(format!("[{p}] length_ticks must be positive")),
        };
        let keys: Vec<u32> = match m.get(&format!("{p}.keys")) {
            Some(Value::Ints(v)) if !v.is_empty() => v.iter().map(|k| *k as u32).collect(),
            _ => return Err(format!("[{p}] keys missing")),
        };
        if keys[0] != 0 || keys.windows(2).any(|w| w[1] <= w[0]) || *keys.last().unwrap() >= length {
            return Err(format!("[{p}] keys must start at 0, increase and stay before length_ticks"));
        }
        let emit = match m.get(&format!("{p}.emit")) {
            Some(Value::List(v)) if v.len() == keys.len() => v.clone(),
            None => vec![String::new(); keys.len()],
            _ => return Err(format!("[{p}] emit needs one name per key")),
        };
        seqs.push(Seq { name: n, looped, tick_hz, length, keys, emit });
    }
    if kind == "weapon_layer" && !seqs.iter().any(|q| q.name == "rest") {
        return Err("no [sequence.rest]".into());
    }
    let mut emits: Vec<(String, (i32, i32))> = Vec::new();
    for name in seqs.iter().flat_map(|q| q.emit.iter()).filter(|n| !n.is_empty()) {
        if emits.iter().any(|e| e.0 == *name) {
            continue;
        }
        let at = pair(&format!("emit.{name}.at")).ok_or_else(|| format!("[emit.{name}] at missing"))?;
        let part = s(&format!("emit.{name}.part")).ok_or_else(|| format!("[emit.{name}] part missing"))?;
        let origin = match m.get(&format!("parts.{part}.rect")) {
            Some(Value::Ints(v)) if v.len() == 4 => (v[0] as i32, v[1] as i32),
            _ => return Err(format!("[emit.{name}] part '{part}' has no [parts.{part}] rect")),
        };
        emits.push((name.clone(), (origin.0 + at.0, origin.1 + at.1)));
    }
    Ok(LayerSpec { id, canvas, pivot, mount, sorting, seqs, emits })
}

impl LayerSpec {
    pub fn cols(&self) -> i32 {
        self.seqs.iter().map(|s| s.keys.len() as i32).max().unwrap_or(1)
    }
    /// Sheet size in px (gen_steed_sheet.py: `cols x (w + 1) + 1` by `rows x (h + 1) + 1`).
    pub fn sheet_size(&self) -> (i32, i32) {
        (self.cols() * (self.canvas.0 + 1) + 1, self.seqs.len() as i32 * (self.canvas.1 + 1) + 1)
    }
    /// Cell of (row, key): x and y of its top-left in the image (rows top first), w, h.
    pub fn cell(&self, row: usize, key: usize) -> [i32; 4] {
        [1 + key as i32 * (self.canvas.0 + 1), 1 + row as i32 * (self.canvas.1 + 1), self.canvas.0, self.canvas.1]
    }
    pub fn seq_index(&self, name: &str) -> Option<usize> {
        self.seqs.iter().position(|s| s.name == name)
    }
    pub fn seq(&self, name: &str) -> Option<&Seq> {
        self.seqs.iter().find(|s| s.name == name)
    }
}

impl Seq {
    /// One pass of the sequence in ms.
    pub fn length_ms(&self) -> f64 {
        self.length as f64 * 1000.0 / self.tick_hz as f64
    }

    /// The emit points whose keys start in `[from_ms, to_ms)`, in order: each shot is counted
    /// once whatever the frame rate, also when a slow frame skips a key.
    pub fn emits_between(&self, from_ms: f64, to_ms: f64) -> Vec<&str> {
        let len = self.length_ms();
        let mut out = Vec::new();
        if to_ms <= from_ms || len <= 0.0 {
            return out;
        }
        let mut pass = if self.looped { (from_ms / len).floor() as u64 } else { 0 };
        while pass as f64 * len < to_ms {
            for (k, e) in self.keys.iter().zip(&self.emit) {
                let t = pass as f64 * len + *k as f64 * 1000.0 / self.tick_hz as f64;
                if !e.is_empty() && t >= from_ms && t < to_ms {
                    out.push(e.as_str());
                }
            }
            if !self.looped {
                break;
            }
            pass += 1;
        }
        out
    }
}

/// The key shown `ms` after a sequence started: loops wrap, one-shots hold their last key
/// (`done` = true once a one-shot has run its length).
pub fn key_at(q: &Seq, ms: u64) -> (usize, bool) {
    let tick = ms * q.tick_hz as u64 / 1000;
    let (t, done) = if q.looped { (tick % q.length as u64, false) } else { (tick.min(q.length as u64 - 1), tick >= q.length as u64) };
    let k = q.keys.iter().rposition(|k| *k as u64 <= t).unwrap_or(0);
    (k, done)
}

/// Where a one-shot hands over when it ends (the chain gun's machine, SPRITE-STUDIO §2.5).
pub fn next_state(name: &str) -> &'static str {
    match name {
        "spin_up" => "fire",
        _ => "rest",
    }
}

// ------------------------------------------------------------------ loaded layers

/// A layer loaded with its pack: spec and decoded sheet, by `pack/key`.
pub struct Loaded {
    pub id: String,
    pub spec: LayerSpec,
    pub img: crate::png::Image,
}

struct State {
    layers: Vec<Loaded>,
    /// (`pack/key`, GC handles of the cell sprites per row per key), built on first use.
    sprites: Vec<(String, Vec<Vec<usize>>)>,
    /// One per ridden steed with a layer, every player's.
    on: Vec<Attached>,
    /// What the local monarch's layer plays (`content.layer`); the others' rest without a gun.
    state: String,
    started: u64,
    /// The layers gun.rs drives now: (steed, sequence, ms into it). They win over `state`.
    driven: Vec<(usize, &'static str, u64)>,
    /// Frozen on this key by `content.layer {key}`.
    hold: Option<usize>,
    /// Runtime nudge in game px (ctl only, for tuning; the spec's pivot is the real placement).
    nudge: (i32, i32),
    errors: u64,
    last_error: Option<String>,
    attached: u64,
}

/// Our layer on one ridden steed.
struct Attached {
    /// The steed, and our GameObject and renderer on it (GC handles for ours).
    steed: usize,
    go: usize,
    sr: usize,
    id: String,
    local: bool,
    shown: (usize, usize),
    last_refresh: u64,
}

const NOT_SHOWN: (usize, usize) = (usize::MAX, usize::MAX);

static ST: Mutex<State> = Mutex::new(State { layers: Vec::new(), sprites: Vec::new(), on: Vec::new(), state: String::new(), started: 0, driven: Vec::new(), hold: None, nudge: (0, 0), errors: 0, last_error: None, attached: 0 });

/// Loads a steed entry's layer: spec from `src/`, sheet from `sprites/`, size checked.
pub fn load(pack_dir: &std::path::Path, id: &str, spec_ref: &str) -> Result<Loaded, String> {
    load_sheet(pack_dir, id, spec_ref, "weapon_layer")
}

/// The same for any sheet kind ([`parse_sheet`]).
pub fn load_sheet(pack_dir: &std::path::Path, id: &str, spec_ref: &str, kind: &str) -> Result<Loaded, String> {
    let rel = spec_ref.strip_prefix("src/").filter(|r| r.ends_with(".toml") && !r.contains("..") && !r.contains('/') && !r.contains('\\')).ok_or_else(|| format!("{kind} '{spec_ref}' must be src/<asset>.toml"))?;
    let asset = rel.trim_end_matches(".toml");
    let text = std::fs::read_to_string(pack_dir.join("src").join(rel)).map_err(|e| format!("{spec_ref}: {e}"))?;
    let spec = parse_sheet(asset, &text, kind).map_err(|e| format!("{spec_ref}: {e}"))?;
    let png = pack_dir.join("sprites").join(format!("{asset}.png"));
    // A sheet is a few dozen cells (PACKS §5): refuse a huge file before reading it.
    if std::fs::metadata(&png).map(|m| m.len() > MAX_SHEET_BYTES).unwrap_or(false) {
        return Err(format!("sprites/{asset}.png is larger than {} MB", MAX_SHEET_BYTES >> 20));
    }
    let bytes = std::fs::read(&png).map_err(|_| format!("sprites/{asset}.png is missing (render it with tools/art/gen_art.py)"))?;
    let img = crate::png::decode(&bytes).map_err(|e| format!("sprites/{asset}.png: {e}"))?;
    let (w, h) = spec.sheet_size();
    if (img.w as i32, img.h as i32) != (w, h) {
        return Err(format!("sprites/{asset}.png is {}x{}, its spec needs {w}x{h}", img.w, img.h));
    }
    if img.px.iter().any(|p| p[3] != 0 && p[3] != 255) {
        return Err(format!("sprites/{asset}.png has partial alpha"));
    }
    Ok(Loaded { id: id.to_string(), spec, img })
}

const MAX_SHEET_BYTES: u64 = 16 << 20;

/// The layers of the active pack set. Everything made from the old ones goes.
pub unsafe fn set_layers(rt: &Runtime, v: Vec<Loaded>) {
    let mut st = lock(&ST);
    for a in std::mem::take(&mut st.on) {
        detach(rt, a);
    }
    for (_, rows) in std::mem::take(&mut st.sprites) {
        for h in rows.into_iter().flatten() {
            crate::overlay::destroy(rt, target(rt, h));
            (rt.api.il2cpp_gchandle_free)(h);
        }
    }
    st.layers = v;
}

pub fn has_layers() -> bool {
    !lock(&ST).layers.is_empty()
}

unsafe fn detach(rt: &Runtime, a: Attached) {
    crate::overlay::destroy(rt, target(rt, a.go));
    (rt.api.il2cpp_gchandle_free)(a.go);
    (rt.api.il2cpp_gchandle_free)(a.sr);
}

/// Every gun at work: its steed, its phase and how far into it the gun is. A layer that is not
/// in the list any more rests.
pub fn drive(guns: Vec<(usize, &'static str, u64)>) {
    let mut st = lock(&ST);
    let mine = st.on.iter().find(|a| a.local).map(|a| a.steed);
    let driven = |v: &[(usize, &'static str, u64)]| mine.is_some_and(|m| v.iter().any(|d| d.0 == m));
    let (was, is) = (driven(&st.driven), driven(&guns));
    if was && !is {
        st.state = "rest".into();
        st.started = crate::win::tick_ms();
    }
    if is {
        st.hold = None;
    }
    st.driven = guns;
}

/// World position of a layer point (px from the canvas bottom-left) on a ridden steed's layer,
/// and the way it faces (+1 right, -1 left). `None` while it has no layer.
pub unsafe fn world_point(rt: &Runtime, steed: Ptr, spec: &LayerSpec, at: (i32, i32)) -> Option<([f32; 3], f32)> {
    let (go, sr) = {
        let st = lock(&ST);
        let a = st.on.iter().find(|a| a.steed == steed as usize)?;
        (target(rt, a.go), target(rt, a.sr))
    };
    if go.is_null() || sr.is_null() {
        return None;
    }
    let t = get_obj(rt, go, "get_transform")?;
    let flip = get::<u8>(rt, sr, "get_flipX").unwrap_or(0) != 0;
    let pos = get::<[f32; 3]>(rt, t, "get_position")?;
    let scale = get::<[f32; 3]>(rt, t, "get_lossyScale")?;
    let dir = if (scale[0] < 0.0) != flip { -1.0 } else { 1.0 };
    let (dx, dy) = ((at.0 - spec.pivot.0) as f32 / PPU, (at.1 - spec.pivot.1) as f32 / PPU);
    Some(([pos[0] + dir * dx, pos[1] + dy, pos[2]], dir))
}

// ------------------------------------------------------------------ il2cpp helpers

pub(crate) unsafe fn target(rt: &Runtime, h: usize) -> Ptr {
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

pub(crate) unsafe fn get<T: Copy>(rt: &Runtime, obj: Ptr, m: &str) -> Option<T> {
    rt.unbox::<T>(invoke_inst(rt, obj, m, &mut []).ok()?)
}

pub(crate) unsafe fn set_i32(rt: &Runtime, obj: Ptr, m: &str, mut v: i32) {
    let _ = invoke_inst(rt, obj, m, &mut [&mut v as *mut i32 as *mut c_void]);
}

pub(crate) unsafe fn set_bool(rt: &Runtime, obj: Ptr, m: &str, v: bool) {
    let mut b = v as u8;
    let _ = invoke_inst(rt, obj, m, &mut [&mut b as *mut u8 as *mut c_void]);
}

unsafe fn renderers_under(rt: &Runtime, go: Ptr) -> Vec<Ptr> {
    let mut v = Vec::new();
    let Some(t) = rt.class(CORE, "UnityEngine", "SpriteRenderer").and_then(|k| rt.type_object(k)) else { return v };
    let mut inactive = 0u8;
    if let Ok(arr) = invoke_inst(rt, go, "GetComponentsInChildren", &mut [t, &mut inactive as *mut u8 as *mut c_void]) {
        if !arr.is_null() {
            let n = (rt.api.il2cpp_array_length)(arr) as usize;
            for i in 0..n.min(96) {
                let r = *((arr as usize + 0x20 + i * 8) as *const Ptr);
                if !r.is_null() {
                    v.push(r);
                }
            }
        }
    }
    v
}

unsafe fn shown(rt: &Runtime, r: Ptr) -> bool {
    get::<u8>(rt, r, "get_enabled").unwrap_or(0) != 0 && get_obj(rt, r, "get_sprite").is_some()
}

/// One texture for the whole sheet (RGBA32, point, clamp, no mipmaps), one sprite per cell.
pub(crate) unsafe fn build_sprites(rt: &Runtime, l: &Loaded) -> Result<Vec<Vec<usize>>, String> {
    let (w, h) = (l.img.w as i32, l.img.h as i32);
    let tk = rt.class(CORE, "UnityEngine", "Texture2D").ok_or("Texture2D class")?;
    let ctor = rt.methods_named(tk, ".ctor", 4).into_iter().find(|m| rt.param_type_name(*m, 2) == "UnityEngine.TextureFormat").ok_or("Texture2D(int,int,TextureFormat,bool)")?;
    let tex = (rt.api.il2cpp_object_new)(tk);
    let (mut a, mut b, mut fmt, mut mip) = (w, h, 4i32, 0u8);
    rt.invoke(ctor, tex, &mut [&mut a as *mut i32 as *mut c_void, &mut b as *mut i32 as *mut c_void, &mut fmt as *mut i32 as *mut c_void, &mut mip as *mut u8 as *mut c_void])?;
    set_i32(rt, tex, "set_filterMode", 0);
    set_i32(rt, tex, "set_wrapMode", 1);
    set_i32(rt, tex, "set_hideFlags", 32);
    let _ = invoke_inst(rt, tex, "set_name", &mut [rt.new_string(&format!("kmp {}", l.spec.id))]);
    let set_px = rt.methods_named(tk, "SetPixel", 3).into_iter().next().ok_or("SetPixel")?;
    for row in 0..h {
        for col in 0..w {
            let p = l.img.px[(row * w + col) as usize];
            if p[3] == 0 {
                // A new texture is not cleared: write the clear texels too.
                let mut c = [0.0f32; 4];
                let (mut x, mut y) = (col, h - 1 - row);
                rt.invoke(set_px, tex, &mut [&mut x as *mut i32 as *mut c_void, &mut y as *mut i32 as *mut c_void, c.as_mut_ptr() as *mut c_void])?;
                continue;
            }
            let mut c = [p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0, 1.0];
            let (mut x, mut y) = (col, h - 1 - row);
            rt.invoke(set_px, tex, &mut [&mut x as *mut i32 as *mut c_void, &mut y as *mut i32 as *mut c_void, c.as_mut_ptr() as *mut c_void])?;
        }
    }
    invoke_inst(rt, tex, "Apply", &mut [])?;
    let sk = rt.class(CORE, "UnityEngine", "Sprite").ok_or("Sprite class")?;
    let create = rt.methods_named(sk, "Create", 6).into_iter().next().ok_or("Sprite.Create/6")?;
    let s = &l.spec;
    let mut out = Vec::new();
    for (ri, q) in s.seqs.iter().enumerate() {
        let mut row = Vec::new();
        for ki in 0..q.keys.len() {
            let c = s.cell(ri, ki);
            // Unity rects count from the texture's bottom.
            let mut rect = [c[0] as f32, (h - c[1] - c[3]) as f32, c[2] as f32, c[3] as f32];
            let mut pivot = [s.pivot.0 as f32 / c[2] as f32, s.pivot.1 as f32 / c[3] as f32];
            let (mut ppu, mut extrude, mut mesh) = (PPU, 0u32, 0i32);
            let sp = rt.invoke(create, std::ptr::null_mut(), &mut [tex, rect.as_mut_ptr() as *mut c_void, pivot.as_mut_ptr() as *mut c_void, &mut ppu as *mut f32 as *mut c_void, &mut extrude as *mut u32 as *mut c_void, &mut mesh as *mut i32 as *mut c_void])?;
            if sp.is_null() {
                return Err("Sprite.Create returned null".into());
            }
            set_i32(rt, sp, "set_hideFlags", 32);
            let _ = invoke_inst(rt, sp, "set_name", &mut [rt.new_string(&format!("{}_{}_{}", s.id, q.name, ki))]);
            row.push((rt.api.il2cpp_gchandle_new)(sp, false));
        }
        out.push(row);
    }
    info!("content: {} sheet {w}x{h} built ({} sprites, 32 ppu, point, no mipmaps)", s.id, out.iter().map(|r| r.len()).sum::<usize>());
    Ok(out)
}

pub(crate) unsafe fn new_child(rt: &Runtime, name: &str, parent: Ptr, layer: i32) -> Result<(Ptr, Ptr), String> {
    let k = crate::nplayer::unity_class(rt, "GameObject").ok_or("GameObject class")?;
    let ctor = rt.methods_named(k, ".ctor", 1).into_iter().find(|m| rt.param_type_name(*m, 0) == "System.String").ok_or("GameObject(string)")?;
    let go = (rt.api.il2cpp_object_new)(k);
    if go.is_null() {
        return Err("object_new GameObject".into());
    }
    rt.invoke(ctor, go, &mut [rt.new_string(name)])?;
    set_i32(rt, go, "set_layer", layer);
    let t = get_obj(rt, go, "get_transform").ok_or("transform")?;
    let mut keep: u8 = 0;
    invoke_inst(rt, t, "SetParent", &mut [parent, &mut keep as *mut u8 as *mut c_void])?;
    let mut z = [0.0f32; 3];
    let _ = invoke_inst(rt, t, "set_localPosition", &mut [z.as_mut_ptr() as *mut c_void]);
    let add = rt.methods_named(k, "AddComponent", 1).into_iter().find(|m| !(rt.api.il2cpp_method_is_generic)(*m)).ok_or("AddComponent(Type)")?;
    let srk = rt.class(CORE, "UnityEngine", "SpriteRenderer").ok_or("SpriteRenderer class")?;
    let ty = rt.type_object(srk).ok_or("SpriteRenderer type")?;
    let sr = rt.invoke(add, go, &mut [ty])?;
    if sr.is_null() {
        return Err("AddComponent returned null".into());
    }
    Ok((go, sr))
}

/// The rider renderers under the anchor (ours excluded): the shown ones, with the top one.
unsafe fn rider_renderers(rt: &Runtime, anchor_go: Ptr, ours: Ptr) -> Vec<Ptr> {
    renderers_under(rt, anchor_go).into_iter().filter(|r| *r != ours && shown(rt, *r)).collect()
}

/// Material, sorting and facing from the rider; position in whole game px.
unsafe fn dress(rt: &Runtime, nudge: (i32, i32), steed: Ptr, anchor_go: Ptr, go: Ptr, sr: Ptr, spec: &LayerSpec) {
    let riders = rider_renderers(rt, anchor_go, sr);
    let order = |r: &Ptr| get::<i32>(rt, *r, "get_sortingOrder").unwrap_or(0);
    let top = riders.iter().copied().max_by_key(order);
    let body = get_obj(rt, steed, "get_gameObject").and_then(|g| crate::nplayer::component(rt, g, CORE, "UnityEngine", "SpriteRenderer", false).ok());
    // Material: the steed's own plain lit sprite material (`Pow-Diffuse`, the hoof puff's): lit by
    // the biome like the body and rider, with no recolour keys (the rider and its items use
    // `Pow-Recolor` / `Pow-Emissive-Recolor`, which would tint our greys and golds).
    let diffuse = get_obj(rt, steed, "get_gameObject").and_then(|g| renderers_under(rt, g).into_iter().filter_map(|r| get_obj(rt, r, "get_sharedMaterial")).find(|m| obj_name(rt, *m).is_some_and(|n| n.starts_with("Pow-Diffuse"))));
    if let Some(m) = diffuse {
        let _ = invoke_inst(rt, sr, "set_sharedMaterial", &mut [m]);
    }
    if let Some(r) = top {
        set_i32(rt, sr, "set_sortingLayerID", get::<i32>(rt, r, "get_sortingLayerID").unwrap_or(0));
        let ord = if spec.sorting == "behind_rider" { body.map(|b| order(&b)).unwrap_or(0) + 1 } else { order(&r) + 1 };
        set_i32(rt, sr, "set_sortingOrder", ord);
    }
    let flip = top.and_then(|r| get::<u8>(rt, r, "get_flipX")).unwrap_or(0) != 0;
    set_bool(rt, sr, "set_flipX", flip);
    // Depth: the steed's sprites all share sorting layer and order and the PowerSprite2 shader
    // tests depth, so the game layers them by z (seen live: body 1.001, rider 1.000, crown 0.999,
    // hammer behind at 1.011). A sorting order alone left our layer hidden behind the rider.
    // front_rider: just in front of the nearest rider layer; behind_rider: between body and rider.
    let wz = |r: Ptr| get_obj(rt, r, "get_transform").and_then(|t| get::<[f32; 3]>(rt, t, "get_position")).map(|p| p[2]);
    let rider_z = riders.iter().filter_map(|r| wz(*r)).fold(f32::INFINITY, f32::min);
    let body_z = body.and_then(wz);
    let want_z = if !rider_z.is_finite() {
        None
    } else if spec.sorting == "behind_rider" {
        body_z.map(|b| (b + rider_z) / 2.0)
    } else {
        Some(rider_z - Z_STEP)
    };
    if let Some(t) = get_obj(rt, go, "get_transform") {
        let parent_z = get_obj(rt, t, "get_parent").and_then(|pt| get::<[f32; 3]>(rt, pt, "get_position")).map(|p| p[2]).unwrap_or(0.0);
        let dx = nudge.0 as f32 / PPU;
        let lz = want_z.map(|z| z - parent_z).unwrap_or(-Z_STEP);
        let mut p = [if flip { -dx } else { dx }, nudge.1 as f32 / PPU, lz];
        let _ = invoke_inst(rt, t, "set_localPosition", &mut [p.as_mut_ptr() as *mut c_void]);
    }
}

/// Our depth step against the rider's layers (the game's own steps are 0.001).
const Z_STEP: f32 = 0.001;

/// Every pumped frame: keep a layer on every ridden steed that has one and show its key.
/// `ridden`: every player's steed here, with whether it is the local monarch's.
pub unsafe fn tick(rt: &Runtime, ridden: &[(Ptr, bool)]) {
    let mut g = lock(&ST);
    let st = &mut *g;
    if st.layers.is_empty() {
        return;
    }
    let now = crate::win::tick_ms();
    let want: Vec<(Ptr, bool, String)> = ridden.iter().filter_map(|&(s, local)| Some((s, local, crate::content::layer_id_of_type(field_i32(rt, s, "steedType")?)?))).filter(|w| st.layers.iter().any(|l| l.id == w.2)).collect();
    // Drop the layers of steeds nobody rides any more (or that changed type).
    let mut i = 0;
    while i < st.on.len() {
        let a = &st.on[i];
        if want.iter().any(|w| w.0 as usize == a.steed && w.2 == a.id) && !target(rt, a.go).is_null() {
            i += 1;
        } else {
            let a = st.on.remove(i);
            detach(rt, a);
        }
    }
    for (steed, local, id) in want {
        if let Err(e) = tick_one(rt, st, now, steed, local, &id) {
            st.errors += 1;
            if st.last_error.as_deref() != Some(e.as_str()) {
                warn!("content: weapon layer {id}: {e}");
            }
            st.last_error = Some(e);
        }
    }
}

unsafe fn tick_one(rt: &Runtime, st: &mut State, now: u64, steed: Ptr, local: bool, id: &str) -> Result<(), String> {
    let Some(li) = st.layers.iter().position(|l| l.id == id) else { return Ok(()) };
    if !st.sprites.iter().any(|s| s.0 == id) {
        let v = build_sprites(rt, &st.layers[li])?;
        st.sprites.push((id.to_string(), v));
    }
    let spec = st.layers[li].spec.clone();
    let Some(anchor) = field_ptr(rt, steed, "riderAnchor") else { return Ok(()) };
    let Some(anchor_go) = get_obj(rt, anchor, "get_gameObject") else { return Ok(()) };
    let ai = match st.on.iter().position(|a| a.steed == steed as usize) {
        Some(i) => i,
        None => {
            let layer = get_obj(rt, steed, "get_gameObject").and_then(|g| get::<i32>(rt, g, "get_layer")).unwrap_or(0);
            let (go, sr) = new_child(rt, &format!("kmp weapon layer {}", spec.id), anchor, layer)?;
            st.on.push(Attached { steed: steed as usize, go: (rt.api.il2cpp_gchandle_new)(go, false), sr: (rt.api.il2cpp_gchandle_new)(sr, false), id: id.to_string(), local, shown: NOT_SHOWN, last_refresh: 0 });
            st.attached += 1;
            info!("content: weapon layer {} attached to a ridden steed's rider anchor (local {local})", spec.id);
            st.on.len() - 1
        }
    };
    let nudge = st.nudge;
    let a = &mut st.on[ai];
    a.local = local;
    let (go, sr) = (target(rt, a.go), target(rt, a.sr));
    if go.is_null() || sr.is_null() {
        return Ok(());
    }
    // Material, sorting and offset: on attach, then four times a second (a biome swap or a new
    // rider visual changes them; the facing comes free with the root's scale).
    if a.last_refresh == 0 || now.saturating_sub(a.last_refresh) >= 250 {
        dress(rt, nudge, steed, anchor_go, go, sr, &spec);
        a.last_refresh = now.max(1);
    }
    let gun = st.driven.iter().find(|d| d.0 == steed as usize).and_then(|&(_, n, ms)| spec.seq_index(n).map(|row| (row, key_at(&spec.seqs[row], ms).0)));
    let (row, key) = if let Some(at) = gun {
        // The gun moves on from a one-shot itself; until then its last key stands.
        at
    } else if local {
        if st.state.is_empty() || spec.seq_index(&st.state).is_none() {
            st.state = "rest".into();
            st.started = now;
        }
        let Some(row) = spec.seq_index(&st.state) else { return Ok(()) };
        let q = &spec.seqs[row];
        let (key, done) = key_at(q, now.saturating_sub(st.started));
        if let Some(h) = st.hold {
            (row, h.min(q.keys.len() - 1))
        } else if done {
            st.state = next_state(&q.name).into();
            st.started = now;
            return Ok(());
        } else {
            (row, key)
        }
    } else {
        let Some(row) = spec.seq_index("rest") else { return Ok(()) };
        (row, key_at(&spec.seqs[row], now).0)
    };
    if a.shown != (row, key) {
        let h = st.sprites.iter().find(|s| s.0 == id).and_then(|s| s.1.get(row)).and_then(|r| r.get(key)).copied().unwrap_or(0);
        let sp = target(rt, h);
        if !sp.is_null() {
            let _ = invoke_inst(rt, sr, "set_sprite", &mut [sp]);
            a.shown = (row, key);
        }
    }
    Ok(())
}

// ------------------------------------------------------------------ ctl

/// `{state?, key?, nudge?: [dx, dy]}`: play a sequence (or hold one key), and report.
pub fn cmd_layer(req: &Json) -> Json {
    let Some(s) = crate::shared() else { return fail("failed", "runtime not up") };
    let rt = &s.rt;
    let mut st = lock(&ST);
    if st.layers.is_empty() {
        return fail("failed", "no weapon layer loaded");
    }
    // Checked before anything changes, so a refused request changes nothing.
    let key = match req.get("key") {
        None => None,
        Some(Json::Null) => Some(None),
        Some(Json::Num(k)) if *k >= 0.0 && k.fract() == 0.0 => Some(Some(*k as usize)),
        Some(_) => return fail("bad_args", "key must be a whole number >= 0, or null to release"),
    };
    if let Some(name) = req.str("state") {
        let ok = st.layers.iter().any(|l| l.spec.seq_index(name).is_some());
        if !ok {
            return fail("bad_args", format!("no sequence '{name}'"));
        }
        st.state = name.to_string();
        st.started = crate::win::tick_ms();
        st.hold = None;
    }
    if let Some(k) = key {
        st.hold = k;
    }
    if let Some(Json::Arr(a)) = req.get("nudge") {
        if a.len() == 2 {
            let n = |v: &Json| if let Json::Num(x) = v { *x as i32 } else { 0 };
            st.nudge = (n(&a[0]), n(&a[1]));
        }
    }
    for a in st.on.iter_mut() {
        a.shown = NOT_SHOWN;
        a.last_refresh = 0;
    }
    let mine = st.on.iter().find(|a| a.local).map(|a| a.steed);
    let driven = st.driven.iter().find(|d| Some(d.0) == mine).map(|d| d.1);
    let mut j = Json::obj()
        .with("layers", st.layers.iter().map(|l| Json::obj().with("id", l.id.as_str()).with("asset", l.spec.id.as_str()).with("sheet", format!("{}x{}", l.img.w, l.img.h)).with("sequences", l.spec.seqs.iter().map(|q| Json::from(format!("{} {}k {}t@{}Hz{}", q.name, q.keys.len(), q.length, q.tick_hz, if q.looped { " loop" } else { "" }))).collect::<Vec<_>>())).collect::<Vec<_>>())
        .with("state", driven.map(String::from).unwrap_or_else(|| st.state.clone()))
        .with("driven_by_gun", driven.is_some())
        .with("hold", st.hold.map(|k| k as i64))
        .with("nudge", vec![Json::from(st.nudge.0 as i64), Json::from(st.nudge.1 as i64)])
        .with("attached", st.attached)
        .with("errors", st.errors)
        .with("last_error", st.last_error.clone());
    unsafe {
        let one = |a: &Attached| {
            let sr = target(rt, a.sr);
            Json::obj().with("id", a.id.as_str()).with("local", a.local).with("renderer", (!sr.is_null()).then(|| renderer_json(rt, sr)))
        };
        j.set("on", st.on.iter().map(one).collect::<Vec<_>>());
    }
    j
}

unsafe fn renderer_json(rt: &Runtime, r: Ptr) -> Json {
    let mut j = Json::obj()
        .with("go", get_obj(rt, r, "get_gameObject").and_then(|g| obj_name(rt, g)))
        .with("enabled", get::<u8>(rt, r, "get_enabled").map(|v| v != 0))
        .with("sprite", get_obj(rt, r, "get_sprite").and_then(|s| obj_name(rt, s)))
        .with("flip_x", get::<u8>(rt, r, "get_flipX").map(|v| v != 0))
        .with("sorting", format!("{:?}/{:?}", get::<i32>(rt, r, "get_sortingLayerID"), get::<i32>(rt, r, "get_sortingOrder")));
    if let Some(m) = get_obj(rt, r, "get_sharedMaterial") {
        j.set("material", obj_name(rt, m));
        j.set("queue", get::<i32>(rt, m, "get_renderQueue"));
        j.set("shader", get_obj(rt, m, "get_shader").and_then(|s| obj_name(rt, s)));
    }
    if let Some(t) = get_obj(rt, r, "get_transform") {
        if let Some(p) = get::<[f32; 3]>(rt, t, "get_position") {
            j.set("pos_px", vec![Json::from((p[0] * PPU * 100.0).round() / 100.0), Json::from((p[1] * PPU * 100.0).round() / 100.0)]);
            j.set("z", (p[2] * 1000.0).round() / 1000.0);
        }
        if let Some(p) = get::<[f32; 3]>(rt, t, "get_localPosition") {
            j.set("local_px", vec![Json::from((p[0] * PPU * 100.0).round() / 100.0), Json::from((p[1] * PPU * 100.0).round() / 100.0)]);
        }
        if let Some(sc) = get::<[f32; 3]>(rt, t, "get_lossyScale") {
            j.set("lossy_scale_x", sc[0]);
        }
    }
    j
}

/// Read-only: the ridden steed's renderers (body, rider layers, ours) with sorting, material,
/// facing and position in game px; the rider anchor's position.
pub fn cmd_layer_probe(_: &Json) -> Json {
    let Some(s) = crate::shared() else { return fail("failed", "runtime not up") };
    let rt = &s.rt;
    unsafe {
        let Some(steed) = ridden_steed(rt) else { return fail("failed", "no ridden steed") };
        let Some(go) = get_obj(rt, steed, "get_gameObject") else { return fail("failed", "steed object") };
        let mut j = Json::obj().with("steed", obj_name(rt, go)).with("steed_type", field_i32(rt, steed, "steedType"));
        if let Some(t) = get_obj(rt, go, "get_transform") {
            if let Some(p) = get::<[f32; 3]>(rt, t, "get_position") {
                j.set("steed_pos_px", vec![Json::from((p[0] * PPU * 100.0).round() / 100.0), Json::from((p[1] * PPU * 100.0).round() / 100.0)]);
            }
            j.set("steed_lossy_scale_x", get::<[f32; 3]>(rt, t, "get_lossyScale").map(|s| s[0]));
        }
        if let Some(a) = field_ptr(rt, steed, "riderAnchor") {
            if let Some(p) = get::<[f32; 3]>(rt, a, "get_localPosition") {
                j.set("anchor_local_px", vec![Json::from((p[0] * PPU * 100.0).round() / 100.0), Json::from((p[1] * PPU * 100.0).round() / 100.0)]);
            }
        }
        let list: Vec<Json> = renderers_under(rt, go).into_iter().map(|r| renderer_json(rt, r)).collect();
        j.set("renderers", list);
        j
    }
}

/// `{names: [..]}` raw texel colours of loaded sprites by name, or `{prefix}`: matching names.
pub fn cmd_sprite_colors(req: &Json) -> Json {
    let Some(s) = crate::shared() else { return fail("failed", "runtime not up") };
    let rt = &s.rt;
    let names: Vec<String> = match req.get("names") {
        Some(Json::Arr(a)) => a.iter().filter_map(|v| if let Json::Str(s) = v { Some(s.clone()) } else { None }).collect(),
        _ => Vec::new(),
    };
    let prefix = req.str("prefix").map(|s| s.to_string());
    if names.is_empty() && prefix.is_none() {
        return fail("bad_args", "give names [..] or prefix");
    }
    unsafe {
        let r = (|| -> Option<Json> {
            let sk = rt.class(CORE, "UnityEngine", "Sprite")?;
            let t = rt.type_object(sk)?;
            let rk = crate::nplayer::unity_class(rt, "Resources")?;
            let m = rt.methods_named(rk, "FindObjectsOfTypeAll", 1).into_iter().find(|m| !(rt.api.il2cpp_method_is_generic)(*m))?;
            let arr = rt.invoke(m, std::ptr::null_mut(), &mut [t]).ok().filter(|a| !a.is_null())?;
            let n = (rt.api.il2cpp_array_length)(arr) as usize;
            let mut found: Vec<Json> = Vec::new();
            let mut listed: Vec<String> = Vec::new();
            for i in 0..n {
                let sp = *((arr as usize + 0x20 + i * 8) as *const Ptr);
                if sp.is_null() {
                    continue;
                }
                let Some(name) = obj_name(rt, sp) else { continue };
                if let Some(p) = &prefix {
                    if name.starts_with(p.as_str()) && listed.len() < 300 && !listed.contains(&name) {
                        listed.push(name.clone());
                    }
                }
                if names.contains(&name) && !found.iter().any(|f| f.str("name") == Some(name.as_str())) {
                    let c = crate::content::sprite_colors(rt, sp).unwrap_or_else(|e| Json::obj().with("error", e));
                    found.push(Json::obj().with("name", name.as_str()).with("texels", c));
                }
            }
            listed.sort();
            Some(Json::obj().with("scanned", n as u64).with("sprites", found).with("names", listed.into_iter().map(Json::from).collect::<Vec<_>>()))
        })();
        r.unwrap_or_else(|| fail("failed", "sprite scan failed"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPEC: &str = include_str!("../../../packs/steeds-extra/src/chaingun_weapon.toml");

    #[test]
    fn reads_the_example_spec_in_file_order() {
        let s = parse_spec("chaingun_weapon", SPEC).unwrap();
        let names: Vec<&str> = s.seqs.iter().map(|q| q.name.as_str()).collect();
        assert_eq!(names, ["rest", "spin_up", "fire", "spin_down", "overheat"]);
        assert_eq!(s.cols(), 4);
        let (w, h) = s.sheet_size();
        assert_eq!((w, h), (4 * (s.canvas.0 + 1) + 1, 5 * (s.canvas.1 + 1) + 1));
        assert_eq!(s.cell(0, 0), [1, 1, s.canvas.0, s.canvas.1]);
        assert_eq!(s.cell(2, 3), [1 + 3 * (s.canvas.0 + 1), 1 + 2 * (s.canvas.1 + 1), s.canvas.0, s.canvas.1]);
        assert!(parse_spec("other", SPEC).is_err());
        assert!(parse_sheet("chaingun_weapon", SPEC, "projectile").is_err());
        // Emit points: the barrels' rect origin (14, 20) plus `at`.
        assert_eq!(s.emits, [("muzzle_l".to_string(), (26, 25)), ("muzzle_r".to_string(), (26, 21)), ("vent".to_string(), (6, 26))]);
    }

    #[test]
    fn shots_are_counted_once_at_any_frame_rate() {
        let s = parse_spec("chaingun_weapon", SPEC).unwrap();
        let q = s.seq("fire").unwrap();
        assert_eq!(q.length_ms(), 200.0);
        assert_eq!(q.emits_between(0.0, 1.0), ["muzzle_l"]);
        assert_eq!(q.emits_between(1.0, 100.0), Vec::<&str>::new());
        assert_eq!(q.emits_between(100.0, 201.0), ["muzzle_r", "muzzle_l"]);
        // 4 s of fire is 40 rounds (fire_rate 10) at 144 fps, 60 fps and a stuttering 7 fps.
        for step in [1000.0 / 144.0, 1000.0 / 60.0, 1000.0 / 7.0] {
            let (mut t, mut n) = (0.0f64, 0);
            while t < 4000.0 {
                let to = (t + step).min(4000.0);
                n += q.emits_between(t, to).len();
                t = to;
            }
            assert_eq!(n, 40, "step {step}");
        }
        assert!(s.seq("spin_up").unwrap().emits_between(0.0, 9999.0).is_empty());
    }

    #[test]
    fn bullet_and_impact_specs_read() {
        let b = parse_sheet("chaingun_bullet", include_str!("../../../packs/steeds-extra/src/chaingun_bullet.toml"), "projectile").unwrap();
        assert_eq!((b.canvas, b.pivot, b.sheet_size()), ((8, 4), (4, 2), (19, 6)));
        let i = parse_sheet("chaingun_impact", include_str!("../../../packs/steeds-extra/src/chaingun_impact.toml"), "effect").unwrap();
        assert!(!i.seqs[0].looped && i.emits.is_empty());
    }

    #[test]
    fn keys_follow_the_game_clock() {
        let fire = Seq { name: "fire".into(), looped: true, tick_hz: 30, length: 6, keys: vec![0, 1, 3, 4], emit: vec!["l".into(), "".into(), "r".into(), "".into()] };
        let at = |ms| key_at(&fire, ms).0;
        assert_eq!([at(0), at(34), at(67), at(100), at(134), at(167), at(200)], [0, 1, 1, 2, 3, 3, 0]);
        let up = Seq { name: "spin_up".into(), looped: false, tick_hz: 15, length: 8, keys: vec![0, 2, 4, 6], emit: vec![String::new(); 4] };
        assert_eq!(key_at(&up, 450), (3, false));
        assert_eq!(key_at(&up, 534), (3, true));
        assert_eq!(next_state("spin_up"), "fire");
        assert_eq!(next_state("spin_down"), "rest");
    }

    #[test]
    fn refuses_bad_specs() {
        let bad_hz = SPEC.replacen("tick_hz = 12", "tick_hz = 13", 1);
        assert!(parse_spec("chaingun_weapon", &bad_hz).unwrap_err().contains("frame rate"));
        let bad_pivot = SPEC.replacen("pivot = [", "pivot = [999, 0] # ", 1);
        assert!(parse_spec("chaingun_weapon", &bad_pivot).is_err());
        let no_rest = SPEC.replace("[sequence.rest]", "[sequence.idle]");
        assert!(parse_spec("chaingun_weapon", &no_rest).unwrap_err().contains("rest"));
    }
}
