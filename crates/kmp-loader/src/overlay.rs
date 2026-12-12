//! Core overlay primitive (ECOSYSTEM 2b): screen-fixed sprites drawn the way the game draws its
//! own coin purse. Reused by later mods (off-screen player markers, the mod manager).
//!
//! - **Where:** plain GameObjects with a `SpriteRenderer`, children of the game's
//!   `InterfaceCamera` (the camera that draws the coin purse into its point-filtered render
//!   target). Layer, material and sorting layer are copied from the purse's front renderer, so
//!   the game's render pipeline draws them in the purse's pass, under the purse's light.
//! - **Pixel scale:** one game pixel `g` (world units) is the purse sprite's 1 / pixels-per-unit
//!   (times its scale). Every position is the screen corner plus whole game pixels, and every
//!   sprite is drawn at one texel per game pixel (game sprites at their own pixels-per-unit,
//!   our glyphs created at 1 / `g`). Point filtering, no mipmaps.
//! - **Content:** `icon` shows a `Sprite` the caller owns (normally one of the game's own,
//!   read at runtime). `text` shows digits in our 3x5 pixel digits with a one-pixel outline, in
//!   the game's own text colours (`InterfaceOverlay.textGlow` / `textDark`, alpha forced to 1);
//!   the game's HUD has no Arabic digits and its font glyph API is stripped (docs/design/ART.md).
//! - **Ownership:** every item belongs to a mod id; `remove`, `retain`, `remove_all` and
//!   `set_visible` act on one mod's items only.
//!
//! The game's objects are only read. Our objects die with the scene; the next call rebuilds
//! them. Main thread only.

use crate::coop::{self, field_addr, invoke_inst, lock, ACS};
use crate::il2cpp::{Ptr, Runtime};
use crate::json::Json;
use std::ffi::c_void;
use std::sync::Mutex;

const CORE: &str = "UnityEngine.CoreModule.dll";

/// Screen corner an item is placed from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Anchor {
    pub fn parse(s: &str) -> Option<Anchor> {
        Some(match s.trim().to_ascii_lowercase().replace('_', "-").as_str() {
            "top-left" => Anchor::TopLeft,
            "top-right" => Anchor::TopRight,
            "bottom-left" => Anchor::BottomLeft,
            "bottom-right" => Anchor::BottomRight,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Anchor::TopLeft => "top-left",
            Anchor::TopRight => "top-right",
            Anchor::BottomLeft => "bottom-left",
            Anchor::BottomRight => "bottom-right",
        }
    }
    pub fn right(self) -> bool {
        matches!(self, Anchor::TopRight | Anchor::BottomRight)
    }
    pub fn top(self) -> bool {
        matches!(self, Anchor::TopLeft | Anchor::TopRight)
    }
}

// ------------------------------------------------------------------ pixel digits (our own art)

/// Fill pixels of 0-9, 3 wide and 5 high, top row first.
const DIGITS: [[&str; 5]; 10] = [
    ["###", "#.#", "#.#", "#.#", "###"],
    [".#.", "##.", ".#.", ".#.", "###"],
    ["###", "..#", "###", "#..", "###"],
    ["###", "..#", ".##", "..#", "###"],
    ["#.#", "#.#", "###", "..#", "..#"],
    ["###", "#..", "###", "..#", "###"],
    ["###", "#..", "###", "#.#", "###"],
    ["###", "..#", "..#", ".#.", ".#."],
    ["###", "#.#", "###", "#.#", "###"],
    ["###", "#.#", "###", "..#", "###"],
];
/// A glyph cell: the 3x5 fill with a one-pixel outline on every side.
pub const GLYPH_W: i32 = 5;
pub const GLYPH_H: i32 = 7;
/// Glyph to glyph: outlines of neighbours share one column.
pub const ADVANCE: i32 = 4;

/// Width in game pixels of `text` drawn with [`text`] (digits only; other characters skipped).
pub fn text_width(text: &str) -> i32 {
    let n = text.chars().filter(|c| c.is_ascii_digit()).count() as i32;
    if n == 0 {
        0
    } else {
        (n - 1) * ADVANCE + GLYPH_W
    }
}

/// Glyph cell of digit `d`: 0 = clear, 1 = outline, 2 = fill; row 0 is the top row.
pub fn glyph_cells(d: usize) -> [[u8; GLYPH_W as usize]; GLYPH_H as usize] {
    let mut c = [[0u8; GLYPH_W as usize]; GLYPH_H as usize];
    for (y, row) in DIGITS[d].iter().enumerate() {
        for (x, ch) in row.bytes().enumerate() {
            if ch == b'#' {
                for dy in 0..3 {
                    for dx in 0..3 {
                        let (cy, cx) = (y + dy, x + dx);
                        if c[cy][cx] == 0 {
                            c[cy][cx] = 1;
                        }
                    }
                }
            }
        }
    }
    for (y, row) in DIGITS[d].iter().enumerate() {
        for (x, ch) in row.bytes().enumerate() {
            if ch == b'#' {
                c[y + 1][x + 1] = 2;
            }
        }
    }
    c
}

// ------------------------------------------------------------------ state

#[derive(Clone, Debug, PartialEq)]
enum Content {
    /// GC handle of the caller's Sprite (the caller keeps it alive) and the sprite pointer.
    Icon(usize),
    /// Like `Icon`, drawn under every other overlay item.
    Back(usize),
    Text(String),
}

struct Item {
    owner: &'static str,
    key: String,
    content: Content,
    anchor: Anchor,
    x: i32,
    y: i32,
    /// Our GameObject (GC handle), 0 = not built.
    go: usize,
    w: i32,
    h: i32,
}

/// Facts read from the game when the overlay root is (re)built.
#[derive(Clone, Copy, Default)]
struct Ctx {
    cam: usize,
    /// Our root GameObject (GC handle).
    root: usize,
    /// One game pixel in camera-local units: `scale` interface pixels.
    g: f32,
    /// Screen pixels per game pixel: the world's (main camera screen texture to window), which
    /// is what the unit sprites we show are drawn at in the world.
    scale: i32,
    /// Screen pixels per texel of the purse itself (the game's own interface scale).
    purse_scale: f32,
    /// Visible size in camera-local units.
    wu: f32,
    hu: f32,
    px_w: i32,
    px_h: i32,
    ortho: f32,
    z: f32,
    layer: i32,
    sort_layer: i32,
    sort_order: i32,
    /// Purse front renderer's shared material (GC handle).
    material: usize,
}

struct Overlay {
    ctx: Option<Ctx>,
    items: Vec<Item>,
    /// (owner, owner root GameObject GC handle, visible)
    owners: Vec<(&'static str, usize, bool)>,
    /// Digit sprites 0-9 (GC handles) and the texture, built for `glyph_g`.
    glyphs: Vec<usize>,
    glyph_tex: usize,
    glyph_g: f32,
    colors: Option<([f32; 4], [f32; 4])>,
    last_error: Option<String>,
}

static O: Mutex<Overlay> = Mutex::new(Overlay { ctx: None, items: Vec::new(), owners: Vec::new(), glyphs: Vec::new(), glyph_tex: 0, glyph_g: 0.0, colors: None, last_error: None });

unsafe fn target(rt: &Runtime, h: usize) -> Ptr {
    if h == 0 {
        std::ptr::null_mut()
    } else {
        (rt.api.il2cpp_gchandle_get_target)(h)
    }
}

/// A Unity object whose native side is gone has a null `m_CachedPtr`.
pub unsafe fn alive(rt: &Runtime, obj: Ptr) -> bool {
    !obj.is_null() && field_addr(rt, obj, "m_CachedPtr").is_some_and(|a| *(a as *const usize) != 0)
}

unsafe fn alive_h(rt: &Runtime, h: usize) -> bool {
    alive(rt, target(rt, h))
}

fn free(rt: &Runtime, h: usize) {
    if h != 0 {
        unsafe { (rt.api.il2cpp_gchandle_free)(h) };
    }
}

pub(crate) unsafe fn destroy(rt: &Runtime, obj: Ptr) {
    if !alive(rt, obj) {
        return;
    }
    if let Some(m) = crate::nplayer::unity_class(rt, "Object").and_then(|k| rt.method(k, "Destroy", 1)) {
        let _ = rt.invoke(m, std::ptr::null_mut(), &mut [obj]);
    }
}

unsafe fn get<T: Copy>(rt: &Runtime, obj: Ptr, m: &str) -> Option<T> {
    rt.unbox::<T>(invoke_inst(rt, obj, m, &mut []).ok()?)
}

unsafe fn get_obj(rt: &Runtime, obj: Ptr, m: &str) -> Option<Ptr> {
    invoke_inst(rt, obj, m, &mut []).ok().filter(|p| !p.is_null())
}

unsafe fn set_i32(rt: &Runtime, obj: Ptr, m: &str, mut v: i32) {
    let _ = invoke_inst(rt, obj, m, &mut [&mut v as *mut i32 as *mut c_void]);
}

unsafe fn set_vec3(rt: &Runtime, tr: Ptr, m: &str, mut v: [f32; 3]) {
    let _ = invoke_inst(rt, tr, m, &mut [v.as_mut_ptr() as *mut c_void]);
}

unsafe fn set_active(rt: &Runtime, go: Ptr, on: bool) {
    let mut b = on as u8;
    let _ = invoke_inst(rt, go, "SetActive", &mut [&mut b as *mut u8 as *mut c_void]);
}

unsafe fn new_go(rt: &Runtime, name: &str, parent: Ptr, layer: i32) -> Result<Ptr, String> {
    let k = crate::nplayer::unity_class(rt, "GameObject").ok_or("GameObject class")?;
    let ctor = rt.methods_named(k, ".ctor", 1).into_iter().find(|m| rt.param_type_name(*m, 0) == "System.String").ok_or("GameObject(string)")?;
    let go = (rt.api.il2cpp_object_new)(k);
    if go.is_null() {
        return Err("object_new GameObject".into());
    }
    rt.invoke(ctor, go, &mut [rt.new_string(name)])?;
    set_i32(rt, go, "set_layer", layer);
    if !parent.is_null() {
        let t = get_obj(rt, go, "get_transform").ok_or("transform")?;
        let mut keep: u8 = 0;
        invoke_inst(rt, t, "SetParent", &mut [parent, &mut keep as *mut u8 as *mut c_void])?;
        set_vec3(rt, t, "set_localPosition", [0.0; 3]);
    }
    Ok(go)
}

unsafe fn add_renderer(rt: &Runtime, go: Ptr, c: &Ctx, sprite: Ptr, above_purse: i32) -> Result<Ptr, String> {
    let gk = crate::nplayer::unity_class(rt, "GameObject").ok_or("GameObject class")?;
    let add = rt.methods_named(gk, "AddComponent", 1).into_iter().find(|m| !(rt.api.il2cpp_method_is_generic)(*m)).ok_or("AddComponent(Type)")?;
    let srk = rt.class(CORE, "UnityEngine", "SpriteRenderer").ok_or("SpriteRenderer class")?;
    let t = rt.type_object(srk).ok_or("SpriteRenderer type")?;
    let sr = rt.invoke(add, go, &mut [t])?;
    if sr.is_null() {
        return Err("AddComponent returned null".into());
    }
    invoke_inst(rt, sr, "set_sprite", &mut [sprite])?;
    let mat = target(rt, c.material);
    if alive(rt, mat) {
        let _ = invoke_inst(rt, sr, "set_sharedMaterial", &mut [mat]);
    }
    set_i32(rt, sr, "set_sortingLayerID", c.sort_layer);
    set_i32(rt, sr, "set_sortingOrder", c.sort_order + above_purse);
    Ok(sr)
}

// ------------------------------------------------------------------ reading the game's interface

unsafe fn interface_camera(rt: &Runtime) -> Option<(Ptr, Ptr)> {
    let cm = coop::singleton(rt, "CameraMarshaller")?;
    let ic = get_obj(rt, cm, "GetInterfaceCam")?;
    let cam = rt.get_field::<Ptr>(ic, "InterfaceCam").filter(|p| alive(rt, *p))?;
    Some((ic, cam))
}

/// The coin purse's front renderer: a template for layer, material and sorting.
unsafe fn purse_front(rt: &Runtime, ic: Ptr) -> Option<Ptr> {
    let h = rt.get_field::<Ptr>(ic, "_currrencyBagHandler").filter(|p| !p.is_null())?;
    for f in ["_currentPlayerBags", "_regularBags"] {
        let Some(arr) = rt.get_field::<Ptr>(h, f).filter(|p| !p.is_null()) else { continue };
        let n = (rt.api.il2cpp_array_length)(arr) as usize;
        for i in 0..n.min(8) {
            let bag = *((arr as usize + 0x20 + i * 8) as *const Ptr);
            if let Some(front) = rt.get_field::<Ptr>(bag, "_front").filter(|p| alive(rt, *p)) {
                return Some(front);
            }
        }
    }
    None
}

/// The world's game pixel in screen pixels: the main camera's pixels per world unit (its
/// pixel height over twice its orthographic size) over the game's 32 sprite pixels per unit,
/// rounded. (scale, exact ratio).
unsafe fn world_scale(rt: &Runtime) -> Option<(i32, f32)> {
    let cm = coop::singleton(rt, "CameraMarshaller")?;
    let mut id = 0i32;
    let mc = invoke_inst(rt, cm, "GetCamera", &mut [&mut id as *mut i32 as *mut c_void]).ok().filter(|p| !p.is_null())?;
    let cam = get_obj(rt, mc, "get__camera").filter(|c| alive(rt, *c))?;
    let ortho = get::<f32>(rt, cam, "get_orthographicSize").filter(|o| *o > 0.0)?;
    let h = get::<i32>(rt, cam, "get_pixelHeight").filter(|h| *h > 0)?;
    let s = h as f32 / (2.0 * ortho) / SPRITE_PPU;
    Some(((s.round() as i32).max(1), s))
}

/// The game's sprite pixels per unit (units, buildings and the purse all use 32).
const SPRITE_PPU: f32 = 32.0;

unsafe fn bounds(rt: &Runtime, sprite: Ptr) -> Option<[f32; 6]> {
    get::<[f32; 6]>(rt, sprite, "get_bounds")
}

/// Size in game pixels (texels) of a sprite's mesh bounds.
pub unsafe fn sprite_px(rt: &Runtime, sprite: Ptr) -> Option<(i32, i32)> {
    if !alive(rt, sprite) {
        return None;
    }
    let b = bounds(rt, sprite)?;
    let ppu = get::<f32>(rt, sprite, "get_pixelsPerUnit")?;
    Some(((b[3] * 2.0 * ppu).round() as i32, (b[4] * 2.0 * ppu).round() as i32))
}

unsafe fn build_ctx(rt: &Runtime) -> Result<Ctx, String> {
    let (ic, cam) = interface_camera(rt).ok_or("no InterfaceCamera")?;
    let front = purse_front(rt, ic).ok_or("no coin purse renderer")?;
    let ortho = get::<f32>(rt, cam, "get_orthographicSize").ok_or("orthographicSize")?;
    let px_w = get::<i32>(rt, cam, "get_pixelWidth").ok_or("pixelWidth")?;
    let px_h = get::<i32>(rt, cam, "get_pixelHeight").ok_or("pixelHeight")?;
    if px_h <= 0 || ortho <= 0.0 {
        return Err(format!("camera not set up (ortho {ortho}, {px_w}x{px_h})"));
    }
    let sprite = get_obj(rt, front, "get_sprite").ok_or("purse sprite")?;
    let ppu = get::<f32>(rt, sprite, "get_pixelsPerUnit").ok_or("purse ppu")?;
    let ftr = get_obj(rt, front, "get_transform").ok_or("purse transform")?;
    let scale = get::<[f32; 3]>(rt, ftr, "get_lossyScale").unwrap_or([1.0; 3]);
    let cam_tr = get_obj(rt, cam, "get_transform").ok_or("camera transform")?;
    let cam_scale = get::<[f32; 3]>(rt, cam_tr, "get_lossyScale").unwrap_or([1.0; 3]);
    let hu = 2.0 * ortho / cam_scale[1].abs().max(1e-6);
    // The purse's own texel on screen (interface scale), and the world's game pixel on screen.
    let purse_scale = (scale[1].abs() / ppu / cam_scale[1].abs().max(1e-6)) / (hu / px_h as f32);
    let world = world_scale(rt).map(|w| w.0);
    let px_scale = world.unwrap_or(purse_scale.round() as i32).max(1);
    // One game pixel in camera-local units.
    let g = px_scale as f32 * hu / px_h as f32;
    let fpos = get::<[f32; 3]>(rt, ftr, "get_position").unwrap_or([0.0; 3]);
    let mut p = fpos;
    let local = invoke_inst(rt, cam_tr, "InverseTransformPoint", &mut [p.as_mut_ptr() as *mut c_void]).ok().and_then(|b| rt.unbox::<[f32; 3]>(b));
    let near = get::<f32>(rt, cam, "get_nearClipPlane").unwrap_or(0.3);
    let z = local.map(|l| l[2]).filter(|z| *z > near).unwrap_or(near + 1.0);
    let fgo = get_obj(rt, front, "get_gameObject").ok_or("purse gameObject")?;
    let layer = get::<i32>(rt, fgo, "get_layer").unwrap_or(0);
    let sort_layer = get::<i32>(rt, front, "get_sortingLayerID").unwrap_or(0);
    let sort_order = get::<i32>(rt, front, "get_sortingOrder").unwrap_or(0);
    let material = get_obj(rt, front, "get_sharedMaterial").map(|m| (rt.api.il2cpp_gchandle_new)(m, false)).unwrap_or(0);
    let root = new_go(rt, "kmp overlay", cam_tr, layer)?;
    let rtr = get_obj(rt, root, "get_transform").ok_or("root transform")?;
    set_vec3(rt, rtr, "set_localPosition", [0.0, 0.0, z]);
    set_vec3(rt, rtr, "set_localScale", [1.0 / cam_scale[0].abs().max(1e-6), 1.0 / cam_scale[1].abs().max(1e-6), 1.0]);
    let wu = hu * px_w as f32 / px_h as f32;
    let c = Ctx {
        cam: (rt.api.il2cpp_gchandle_new)(cam, false),
        root: (rt.api.il2cpp_gchandle_new)(root, false),
        g,
        scale: px_scale,
        purse_scale,
        wu,
        hu,
        px_w,
        px_h,
        ortho,
        z,
        layer,
        sort_layer,
        sort_order,
        material,
    };
    info!("overlay: root under the InterfaceCamera: {px_w}x{px_h} px, ortho {ortho}; game pixel = {px_scale} screen px (world {world:?}, purse {purse_scale:.3}), {g} units; z {z}, layer {layer}, sorting {sort_layer}/{sort_order}");
    Ok(c)
}

/// Builds or checks the root. True when items can be drawn now.
pub unsafe fn ready(rt: &Runtime) -> bool {
    let mut o = lock(&O);
    if let Some(c) = o.ctx {
        let cam = target(rt, c.cam);
        let same = alive(rt, cam) && alive_h(rt, c.root) && get::<i32>(rt, cam, "get_pixelWidth") == Some(c.px_w) && get::<i32>(rt, cam, "get_pixelHeight") == Some(c.px_h) && get::<f32>(rt, cam, "get_orthographicSize") == Some(c.ortho)
            && world_scale(rt).map_or(true, |w| w.0 == c.scale);
        if same {
            return true;
        }
        // Scene change or a new window size: drop everything we built and lay out again.
        destroy(rt, target(rt, c.root));
        for h in [c.cam, c.root, c.material] {
            free(rt, h);
        }
        for it in o.items.iter_mut() {
            free(rt, it.go);
            it.go = 0;
        }
        for (_, h, _) in o.owners.drain(..).collect::<Vec<_>>() {
            free(rt, h);
        }
        o.ctx = None;
    }
    match build_ctx(rt) {
        Ok(c) => {
            o.ctx = Some(c);
            o.last_error = None;
            true
        }
        Err(e) => {
            if o.last_error.as_deref() != Some(e.as_str()) {
                info!("overlay: not ready: {e}");
            }
            o.last_error = Some(e);
            false
        }
    }
}

/// The screen in game pixels (width, height), once the overlay is ready.
pub fn screen_px(_rt: &Runtime) -> Option<(i32, i32)> {
    let c = lock(&O).ctx?;
    Some(((c.wu / c.g).round() as i32, (c.hu / c.g).round() as i32))
}

/// The game's coin purses on screen, in game pixels from the top-left: `[x0, y0, x1, y1]` per
/// purse front (every player's bag, shown or not, so a layout does not jump when one opens).
pub unsafe fn purse_rects(rt: &Runtime) -> Vec<[i32; 4]> {
    let Some(c) = lock(&O).ctx else { return Vec::new() };
    let cam = (rt.api.il2cpp_gchandle_get_target)(c.cam as _);
    let Some((ic, _)) = interface_camera(rt) else { return Vec::new() };
    let Some(cam_tr) = get_obj(rt, cam, "get_transform") else { return Vec::new() };
    let Some(h) = rt.get_field::<Ptr>(ic, "_currrencyBagHandler").filter(|p| !p.is_null()) else { return Vec::new() };
    let mut out = Vec::new();
    for f in ["_currentPlayerBags", "_regularBags"] {
        let Some(arr) = rt.get_field::<Ptr>(h, f).filter(|p| !p.is_null()) else { continue };
        let n = (rt.api.il2cpp_array_length)(arr) as usize;
        for i in 0..n.min(8) {
            let bag = *((arr as usize + 0x20 + i * 8) as *const Ptr);
            if bag.is_null() {
                continue;
            }
            let Some(front) = rt.get_field::<Ptr>(bag, "_front").filter(|p| alive(rt, *p)) else { continue };
            let Some(sprite) = get_obj(rt, front, "get_sprite").filter(|p| alive(rt, *p)) else { continue };
            let Some(b) = bounds(rt, sprite) else { continue };
            let Some(tr) = get_obj(rt, front, "get_transform") else { continue };
            let Some(pos) = get::<[f32; 3]>(rt, tr, "get_position") else { continue };
            let sc = get::<[f32; 3]>(rt, tr, "get_lossyScale").unwrap_or([1.0; 3]);
            let mut corners = Vec::new();
            for (dx, dy) in [(-1.0f32, -1.0f32), (1.0, 1.0)] {
                let mut w = [pos[0] + (b[0] + dx * b[3]) * sc[0], pos[1] + (b[1] + dy * b[4]) * sc[1], pos[2]];
                let l = invoke_inst(rt, cam_tr, "InverseTransformPoint", &mut [w.as_mut_ptr() as *mut c_void]).ok().and_then(|r| rt.unbox::<[f32; 3]>(r));
                let Some(l) = l else { break };
                corners.push((((l[0] + c.wu / 2.0) / c.g).round() as i32, ((c.hu / 2.0 - l[1]) / c.g).round() as i32));
            }
            if let [(ax, ay), (bx, by)] = corners[..] {
                out.push([ax.min(bx), ay.min(by), ax.max(bx), ay.max(by)]);
            }
        }
    }
    out
}

/// None when the game is in a playable state; else why not (loading screen, menu, no game).
pub unsafe fn not_playable_reason(rt: &Runtime) -> Option<String> {
    if let Some(l) = coop::singleton(rt, "Loader") {
        if get::<u8>(rt, l, "get_isActive") == Some(1) {
            return Some("loading screen".into());
        }
    }
    let Some(m) = coop::singleton(rt, "Managers") else { return Some("no Managers".into()) };
    let Some(game) = rt.get_field::<Ptr>(m, "game").filter(|p| !p.is_null()) else { return Some("no Game".into()) };
    match get::<u8>(rt, game, "get_InPlayableState") {
        Some(1) => None,
        Some(_) => Some(format!("game state {} (not playable: menu or transition)", get::<i32>(rt, game, "get_state").unwrap_or(-1))),
        None => Some("Game.InPlayableState unreadable".into()),
    }
}

// ------------------------------------------------------------------ icons cropped to their pixels

/// `b` (x, y, w, h with y counted from the bottom, as texture rows are) limited to its bottom
/// `max_h` rows, sides re-trimmed to the opaque texels left. `max_h` <= 0 or a box that already
/// fits: unchanged. `w` is the alpha grid's width.
pub fn cap_height(b: [i32; 4], max_h: i32, alpha: impl Fn(i32, i32) -> f32, w: i32) -> [i32; 4] {
    if max_h <= 0 || b[3] <= max_h {
        return b;
    }
    match opaque_box(w, max_h, |x, y| alpha(x, b[1] + y)) {
        Some(s) => [s[0], b[1] + s[1], s[2], s[3]],
        None => [b[0], b[1], b[2], max_h],
    }
}

/// Bounding box (x, y, w, h; y up from the bottom) of the texels with alpha >= 0.5 in a
/// `w` x `h` image read through `alpha(x, y)`. None when nothing is opaque.
pub fn opaque_box(w: i32, h: i32, alpha: impl Fn(i32, i32) -> f32) -> Option<[i32; 4]> {
    let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, -1, -1);
    for y in 0..h {
        for x in 0..w {
            if alpha(x, y) >= 0.5 {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
    }
    (x1 >= 0).then(|| [x0, y0, x1 - x0 + 1, y1 - y0 + 1])
}

/// Alpha of every texel of `rect` (x, y, w, h in texture texels) of `tex`.
unsafe fn read_alpha(rt: &Runtime, tex: Ptr, rect: [i32; 4]) -> Result<Vec<f32>, String> {
    Ok(read_rgba(rt, tex, rect)?.into_iter().map(|c| c[3]).collect())
}

/// Reads every texel of a `w` x `h` texture through `GetPixelBilinear` at texel centres (exact
/// texel values; rows bottom first). `(ox, oy)` is the first texel, `sw` x `sh` the texture.
unsafe fn sample_rgba(rt: &Runtime, src: Ptr, sw: i32, sh: i32, ox: i32, oy: i32, w: i32, h: i32) -> Result<Vec<[f32; 4]>, String> {
    let t2k = rt.class(CORE, "UnityEngine", "Texture2D").ok_or("Texture2D class")?;
    let bil = rt.methods_named(t2k, "GetPixelBilinear", 2).into_iter().next().ok_or("GetPixelBilinear")?;
    let mut out = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            let mut u = (ox + x) as f32 / sw as f32 + 0.5 / sw as f32;
            let mut v = (oy + y) as f32 / sh as f32 + 0.5 / sh as f32;
            let c = rt.invoke(bil, src, &mut [&mut u as *mut f32 as *mut c_void, &mut v as *mut f32 as *mut c_void])?;
            out.push(rt.unbox::<[f32; 4]>(c).unwrap_or([0.0; 4]));
        }
    }
    Ok(out)
}

/// Reads the whole of render texture `rtex` (`w` x `h`) back to the CPU (rows bottom first).
unsafe fn read_render_texture(rt: &Runtime, rtex: Ptr, w: i32, h: i32) -> Result<Vec<[f32; 4]>, String> {
    let t2k = rt.class(CORE, "UnityEngine", "Texture2D").ok_or("Texture2D class")?;
    let rtk = rt.class(CORE, "UnityEngine", "RenderTexture").ok_or("RenderTexture class")?;
    let prev = rt.call_static(CORE, "UnityEngine", "RenderTexture", "get_active", &mut []).unwrap_or(std::ptr::null_mut());
    let set_active = rt.method(rtk, "set_active", 1).ok_or("RenderTexture.set_active")?;
    rt.invoke(set_active, std::ptr::null_mut(), &mut [rtex])?;
    let ctor = rt.methods_named(t2k, ".ctor", 4).into_iter().find(|m| rt.param_type_name(*m, 2) == "UnityEngine.TextureFormat").ok_or("Texture2D ctor")?;
    let rd = (rt.api.il2cpp_object_new)(t2k);
    let (mut a, mut b, mut f, mut mip) = (w, h, 4i32, 0u8);
    let read = (|| -> Result<Vec<[f32; 4]>, String> {
        rt.invoke(ctor, rd, &mut [&mut a as *mut i32 as *mut c_void, &mut b as *mut i32 as *mut c_void, &mut f as *mut i32 as *mut c_void, &mut mip as *mut u8 as *mut c_void])?;
        let rp = rt.methods_named(t2k, "ReadPixels", 3).into_iter().next().ok_or("ReadPixels/3")?;
        let mut rect = [0.0f32, 0.0, w as f32, h as f32];
        let (mut dx, mut dy) = (0i32, 0i32);
        rt.invoke(rp, rd, &mut [rect.as_mut_ptr() as *mut c_void, &mut dx as *mut i32 as *mut c_void, &mut dy as *mut i32 as *mut c_void])?;
        invoke_inst(rt, rd, "Apply", &mut [])?;
        sample_rgba(rt, rd, w, h, 0, 0, w, h)
    })();
    let _ = rt.invoke(set_active, std::ptr::null_mut(), &mut [prev]);
    destroy(rt, rd);
    read
}

/// A new `w` x `h` ARGB32 render texture with point filtering.
unsafe fn new_render_texture(rt: &Runtime, w: i32, h: i32) -> Result<Ptr, String> {
    let rtk = rt.class(CORE, "UnityEngine", "RenderTexture").ok_or("RenderTexture class")?;
    let rctor = rt.methods_named(rtk, ".ctor", 4).into_iter().find(|m| rt.param_type_name(*m, 3) == "UnityEngine.RenderTextureFormat").ok_or("RenderTexture(int,int,int,RenderTextureFormat)")?;
    let rtex = (rt.api.il2cpp_object_new)(rtk);
    let (mut a, mut b, mut depth, mut fmt) = (w, h, 0i32, 0i32 /* ARGB32 */);
    rt.invoke(rctor, rtex, &mut [&mut a as *mut i32 as *mut c_void, &mut b as *mut i32 as *mut c_void, &mut depth as *mut i32 as *mut c_void, &mut fmt as *mut i32 as *mut c_void])?;
    set_i32(rt, rtex, "set_filterMode", 0);
    Ok(rtex)
}

/// Every texel (RGBA) of `rect` (x, y, w, h in texture texels) of `tex`, rows bottom first. The
/// game's atlases are not CPU-readable: the rect is copied on the GPU into a render texture and
/// read back once.
pub unsafe fn read_rgba(rt: &Runtime, tex: Ptr, rect: [i32; 4]) -> Result<Vec<[f32; 4]>, String> {
    let [sx, sy, w, h] = rect;
    if get::<u8>(rt, tex, "get_isReadable") == Some(1) {
        let (tw, th) = (get::<i32>(rt, tex, "get_width").unwrap_or(1), get::<i32>(rt, tex, "get_height").unwrap_or(1));
        return sample_rgba(rt, tex, tw, th, sx, sy, w, h);
    }
    let rtex = new_render_texture(rt, w, h)?;
    let gk = rt.class(CORE, "UnityEngine", "Graphics").ok_or("Graphics class")?;
    let copy = rt.methods_named(gk, "CopyTexture", 12).into_iter().find(|m| rt.method_name(*m) == "CopyTexture").ok_or("Graphics.CopyTexture/12")?;
    let mut z = [0i32; 8];
    let (mut csx, mut csy, mut cw, mut ch) = (sx, sy, w, h);
    let r = (|| -> Result<Vec<[f32; 4]>, String> {
        rt.invoke(copy, std::ptr::null_mut(), &mut [tex, &mut z[0] as *mut i32 as *mut c_void, &mut z[1] as *mut i32 as *mut c_void, &mut csx as *mut i32 as *mut c_void, &mut csy as *mut i32 as *mut c_void, &mut cw as *mut i32 as *mut c_void, &mut ch as *mut i32 as *mut c_void, rtex, &mut z[2] as *mut i32 as *mut c_void, &mut z[3] as *mut i32 as *mut c_void, &mut z[4] as *mut i32 as *mut c_void, &mut z[5] as *mut i32 as *mut c_void])?;
        read_render_texture(rt, rtex, w, h)
    })();
    destroy(rt, rtex);
    r
}

/// A sprite of the same texture cut down to its opaque texels (one-time GPU read). Returns the
/// new sprite (kept from unloading; the caller holds a handle) and the crop inside the sprite.
/// `max_h` > 0 keeps at most that many rows from the bottom of the drawn pixels (the feet), and
/// re-trims the sides to what is left; 0 keeps everything.
pub unsafe fn crop_to_pixels(rt: &Runtime, sprite: Ptr, max_h: i32) -> Result<(Ptr, [i32; 4]), String> {
    let tex = get_obj(rt, sprite, "get_texture").ok_or("sprite texture")?;
    if get::<i32>(rt, sprite, "get_packingRotation").unwrap_or(0) != 0 {
        return Err("rotated in its atlas".into());
    }
    let tr = get::<[f32; 4]>(rt, sprite, "get_textureRect").ok_or("textureRect")?;
    let r = [tr[0].round() as i32, tr[1].round() as i32, tr[2].round() as i32, tr[3].round() as i32];
    if r[2] <= 0 || r[3] <= 0 || r[2] > 256 || r[3] > 256 {
        return Err(format!("texture rect {r:?}"));
    }
    let a = read_alpha(rt, tex, r)?;
    let b = opaque_box(r[2], r[3], |x, y| a[(y * r[2] + x) as usize]).ok_or("no opaque texel read back")?;
    let b = cap_height(b, max_h, |x, y| a[(y * r[2] + x) as usize], r[2]);
    let ppu = get::<f32>(rt, sprite, "get_pixelsPerUnit").ok_or("ppu")?;
    let sk = rt.class(CORE, "UnityEngine", "Sprite").ok_or("Sprite class")?;
    let create = rt.methods_named(sk, "Create", 6).into_iter().next().ok_or("Sprite.Create/6")?;
    let mut rect = [(r[0] + b[0]) as f32, (r[1] + b[1]) as f32, b[2] as f32, b[3] as f32];
    let (mut pivot, mut p, mut extrude, mut mesh) = ([0.0f32, 0.0], ppu, 0u32, 0i32);
    let s = rt.invoke(create, std::ptr::null_mut(), &mut [tex, rect.as_mut_ptr() as *mut c_void, pivot.as_mut_ptr() as *mut c_void, &mut p as *mut f32 as *mut c_void, &mut extrude as *mut u32 as *mut c_void, &mut mesh as *mut i32 as *mut c_void])?;
    if s.is_null() {
        return Err("Sprite.Create returned null".into());
    }
    set_i32(rt, s, "set_hideFlags", 32);
    Ok((s, b))
}

// ------------------------------------------------------------------ digits

/// The game's two interface text colours (fill, outline), fully opaque: the digits' palette.
pub unsafe fn text_palette(rt: &Runtime) -> ([f32; 4], [f32; 4]) {
    text_colors(rt)
}

unsafe fn text_colors(rt: &Runtime) -> ([f32; 4], [f32; 4]) {
    let read = || -> Option<([f32; 4], [f32; 4])> {
        let m = coop::singleton(rt, "Managers")?;
        let game = rt.get_field::<Ptr>(m, "game").filter(|p| !p.is_null())?;
        let io = get_obj(rt, game, "get_interfaceOverlay")?;
        let mut glow = rt.get_field::<[f32; 4]>(io, "textGlow")?;
        let mut dark = rt.get_field::<[f32; 4]>(io, "textDark")?;
        glow[3] = 1.0;
        dark[3] = 1.0;
        Some((glow, dark))
    };
    // Fallback: a light and a dark tone of the game's interface (only if the overlay is missing).
    read().unwrap_or(([0.94, 0.90, 0.78, 1.0], [0.10, 0.08, 0.10, 1.0]))
}

/// The ten digit sprites at one texel per game pixel `g`.
unsafe fn ensure_glyphs(rt: &Runtime, o: &mut Overlay, g: f32) -> Result<(), String> {
    if o.glyphs.len() == 10 && o.glyph_g == g && o.glyphs.iter().all(|h| alive_h(rt, *h)) {
        return Ok(());
    }
    for h in o.glyphs.drain(..) {
        free(rt, h);
    }
    free(rt, o.glyph_tex);
    o.glyph_tex = 0;
    let (fill, line) = text_colors(rt);
    o.colors = Some((fill, line));
    let tk = rt.class(CORE, "UnityEngine", "Texture2D").ok_or("Texture2D class")?;
    let ctor = rt.methods_named(tk, ".ctor", 4).into_iter().find(|m| rt.param_type_name(*m, 2) == "UnityEngine.TextureFormat").ok_or("Texture2D(int,int,TextureFormat,bool)")?;
    let (w, h) = (GLYPH_W * 10, GLYPH_H);
    let tex = (rt.api.il2cpp_object_new)(tk);
    let (mut a, mut b, mut fmt, mut mip) = (w, h, 4i32 /* RGBA32 */, 0u8);
    rt.invoke(ctor, tex, &mut [&mut a as *mut i32 as *mut c_void, &mut b as *mut i32 as *mut c_void, &mut fmt as *mut i32 as *mut c_void, &mut mip as *mut u8 as *mut c_void])?;
    set_i32(rt, tex, "set_filterMode", 0); // Point
    set_i32(rt, tex, "set_wrapMode", 1); // Clamp
    set_i32(rt, tex, "set_hideFlags", 32); // DontUnloadUnusedAsset
    let set_px = rt.methods_named(tk, "SetPixel", 3).into_iter().next().ok_or("SetPixel")?;
    for d in 0..10usize {
        let cells = glyph_cells(d);
        for (row, line_cells) in cells.iter().enumerate() {
            for (col, v) in line_cells.iter().enumerate() {
                let mut c = match v {
                    2 => fill,
                    1 => line,
                    _ => [0.0; 4],
                };
                let (mut x, mut y) = (d as i32 * GLYPH_W + col as i32, GLYPH_H - 1 - row as i32);
                rt.invoke(set_px, tex, &mut [&mut x as *mut i32 as *mut c_void, &mut y as *mut i32 as *mut c_void, c.as_mut_ptr() as *mut c_void])?;
            }
        }
    }
    invoke_inst(rt, tex, "Apply", &mut [])?;
    o.glyph_tex = (rt.api.il2cpp_gchandle_new)(tex, false);
    let sk = rt.class(CORE, "UnityEngine", "Sprite").ok_or("Sprite class")?;
    let create = rt.methods_named(sk, "Create", 6).into_iter().next().ok_or("Sprite.Create/6")?;
    for d in 0..10 {
        let mut rect = [(d * GLYPH_W) as f32, 0.0, GLYPH_W as f32, GLYPH_H as f32];
        let mut pivot = [0.0f32, 0.0];
        let mut ppu = 1.0 / g;
        let mut extrude = 0u32;
        let mut mesh = 0i32; // FullRect
        let s = rt.invoke(create, std::ptr::null_mut(), &mut [tex, rect.as_mut_ptr() as *mut c_void, pivot.as_mut_ptr() as *mut c_void, &mut ppu as *mut f32 as *mut c_void, &mut extrude as *mut u32 as *mut c_void, &mut mesh as *mut i32 as *mut c_void])?;
        if s.is_null() {
            return Err("Sprite.Create returned null".into());
        }
        set_i32(rt, s, "set_hideFlags", 32);
        o.glyphs.push((rt.api.il2cpp_gchandle_new)(s, false));
    }
    o.glyph_g = g;
    info!("overlay: digit glyphs built ({w}x{h} texture, point, no mipmaps, {} ppu), fill {fill:?} outline {line:?}", 1.0 / g);
    Ok(())
}

// ------------------------------------------------------------------ items

unsafe fn owner_root(rt: &Runtime, o: &mut Overlay, owner: &'static str) -> Result<Ptr, String> {
    let c = o.ctx.ok_or("overlay not ready")?;
    if let Some(e) = o.owners.iter().find(|e| e.0 == owner) {
        let go = target(rt, e.1);
        if alive(rt, go) {
            return Ok(go);
        }
    }
    o.owners.retain(|e| e.0 != owner);
    let root = target(rt, c.root);
    let rtr = get_obj(rt, root, "get_transform").ok_or("root transform")?;
    let go = new_go(rt, &format!("kmp overlay {owner}"), rtr, c.layer)?;
    o.owners.push((owner, (rt.api.il2cpp_gchandle_new)(go, false), true));
    Ok(go)
}

/// Camera-local position of an item's lower-left corner.
fn place(c: &Ctx, anchor: Anchor, x: i32, y: i32, w: i32, h: i32) -> (f32, f32) {
    // Work in whole game pixels from the lower-left corner, then convert once.
    let (sw, sh) = ((c.wu / c.g).round() as i32, (c.hu / c.g).round() as i32);
    let left = if anchor.right() { sw - x - w } else { x };
    let bottom = if anchor.top() { sh - y - h } else { y };
    (-c.wu / 2.0 + left as f32 * c.g, -c.hu / 2.0 + bottom as f32 * c.g)
}

unsafe fn build_item(rt: &Runtime, o: &mut Overlay, idx: usize) -> Result<(), String> {
    let c = o.ctx.ok_or("overlay not ready")?;
    let parent = owner_root(rt, o, o.items[idx].owner)?;
    let ptr = get_obj(rt, parent, "get_transform").ok_or("owner transform")?;
    let it = &o.items[idx];
    let name = format!("{} {}", it.owner, it.key);
    let (content, anchor, x, y) = (it.content.clone(), it.anchor, it.x, it.y);
    let go = new_go(rt, &name, ptr, c.layer)?;
    let tr = get_obj(rt, go, "get_transform").ok_or("transform")?;
    let r = (|| -> Result<(i32, i32), String> {
        match &content {
            Content::Icon(h) | Content::Back(h) => {
                let sprite = target(rt, *h);
                let (w, hh) = sprite_px(rt, sprite).ok_or("icon sprite gone")?;
                let b = bounds(rt, sprite).ok_or("sprite bounds")?;
                let ppu = get::<f32>(rt, sprite, "get_pixelsPerUnit").ok_or("ppu")?;
                // One texel = one game pixel: scale = g * ppu (1 when the sprite has the
                // purse's pixels-per-unit).
                let s = (c.g * ppu).max(1e-6);
                let child = new_go(rt, "sprite", tr, c.layer)?;
                add_renderer(rt, child, &c, sprite, if matches!(content, Content::Back(_)) { 40 } else { 50 })?;
                let ctr = get_obj(rt, child, "get_transform").ok_or("transform")?;
                set_vec3(rt, ctr, "set_localScale", [s, s, 1.0]);
                // Put the mesh's lower-left corner on the item's origin.
                let min = [(b[0] - b[3]) * s, (b[1] - b[4]) * s];
                set_vec3(rt, ctr, "set_localPosition", [-min[0], -min[1], 0.0]);
                Ok((w, hh))
            }
            Content::Text(t) => {
                let glyphs = o.glyphs.clone();
                let mut cx = 0;
                for ch in t.chars().filter(|c| c.is_ascii_digit()) {
                    let d = ch as usize - '0' as usize;
                    let child = new_go(rt, &ch.to_string(), tr, c.layer)?;
                    add_renderer(rt, child, &c, target(rt, glyphs[d]), 50)?;
                    let ctr = get_obj(rt, child, "get_transform").ok_or("transform")?;
                    set_vec3(rt, ctr, "set_localPosition", [cx as f32 * c.g, 0.0, 0.0]);
                    cx += ADVANCE;
                }
                Ok((text_width(t), GLYPH_H))
            }
        }
    })();
    match r {
        Ok((w, h)) => {
            let (lx, ly) = place(&c, anchor, x, y, w, h);
            set_vec3(rt, tr, "set_localPosition", [lx, ly, 0.0]);
            let it = &mut o.items[idx];
            it.go = (rt.api.il2cpp_gchandle_new)(go, false);
            it.w = w;
            it.h = h;
            Ok(())
        }
        Err(e) => {
            destroy(rt, go);
            Err(e)
        }
    }
}

unsafe fn upsert(rt: &Runtime, owner: &'static str, key: &str, content: Content, anchor: Anchor, x: i32, y: i32) -> Result<(), String> {
    let mut o = lock(&O);
    let c = o.ctx.ok_or("overlay not ready (call overlay::ready first)")?;
    if let Content::Text(_) = content {
        ensure_glyphs(rt, &mut o, c.g)?;
    }
    let pos = o.items.iter().position(|i| i.owner == owner && i.key == key);
    if let Some(p) = pos {
        let it = &o.items[p];
        if it.content == content && it.anchor == anchor && it.x == x && it.y == y && alive_h(rt, it.go) {
            return Ok(());
        }
        let old = std::mem::replace(&mut o.items[p].go, 0);
        destroy(rt, target(rt, old));
        free(rt, old);
        let it = &mut o.items[p];
        it.content = content;
        it.anchor = anchor;
        it.x = x;
        it.y = y;
        build_item(rt, &mut o, p)
    } else {
        o.items.push(Item { owner, key: key.to_string(), content, anchor, x, y, go: 0, w: 0, h: 0 });
        let p = o.items.len() - 1;
        build_item(rt, &mut o, p)
    }
}

/// `overlay.icon`: shows `sprite` (kept alive by the caller) with its mesh's outer edge `x`, `y`
/// game pixels in from the `anchor` corner. Same key again = moved or replaced.
pub unsafe fn icon(rt: &Runtime, owner: &'static str, key: &str, sprite: Ptr, anchor: Anchor, x: i32, y: i32) {
    // The sprite pointer is the content identity: the caller's handle keeps it alive.
    let h = sprite as usize;
    if let Err(e) = upsert(rt, owner, key, Content::Icon(h_for(rt, h)), anchor, x, y) {
        note_err(owner, key, &e);
    }
}

/// `overlay.backdrop`: like [`icon`], but under every icon and digit of every mod.
pub unsafe fn backdrop(rt: &Runtime, owner: &'static str, key: &str, sprite: Ptr, anchor: Anchor, x: i32, y: i32) {
    if let Err(e) = upsert(rt, owner, key, Content::Back(h_for(rt, sprite as usize)), anchor, x, y) {
        note_err(owner, key, &e);
    }
}

/// Icons are stored by a weak lookup: a GC handle per distinct sprite, reused.
static H: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());

unsafe fn h_for(rt: &Runtime, sprite: usize) -> usize {
    let mut v = lock(&H);
    if let Some(e) = v.iter().find(|e| e.0 == sprite) {
        return e.1;
    }
    let h = (rt.api.il2cpp_gchandle_new)(sprite as Ptr, false);
    v.push((sprite, h));
    h
}

/// `overlay.text`: digits (other characters are skipped) in our pixel digits.
pub unsafe fn text(rt: &Runtime, owner: &'static str, key: &str, s: &str, anchor: Anchor, x: i32, y: i32) {
    if let Err(e) = upsert(rt, owner, key, Content::Text(s.to_string()), anchor, x, y) {
        note_err(owner, key, &e);
    }
}

fn note_err(owner: &str, key: &str, e: &str) {
    let mut o = lock(&O);
    let msg = format!("{owner} {key}: {e}");
    if o.last_error.as_deref() != Some(msg.as_str()) {
        warn!("overlay: {msg}");
    }
    o.last_error = Some(msg);
}

/// `overlay.remove`: one item of `owner`.
pub unsafe fn remove(rt: &Runtime, owner: &str, key: &str) {
    let mut o = lock(&O);
    let gone: Vec<usize> = o.items.iter().filter(|i| i.owner == owner && i.key == key).map(|i| i.go).collect();
    o.items.retain(|i| !(i.owner == owner && i.key == key));
    drop(o);
    for h in gone {
        destroy(rt, target(rt, h));
        free(rt, h);
    }
}

/// Removes every item of `owner` whose key is not in `keep`.
pub unsafe fn retain(rt: &Runtime, owner: &str, keep: &[String]) {
    let gone: Vec<String> = lock(&O).items.iter().filter(|i| i.owner == owner && !keep.contains(&i.key)).map(|i| i.key.clone()).collect();
    for k in gone {
        remove(rt, owner, &k);
    }
}

/// Removes every item of `owner` and its root.
pub unsafe fn remove_all(rt: &Runtime, owner: &str) {
    retain(rt, owner, &[]);
    let mut o = lock(&O);
    let roots: Vec<usize> = o.owners.iter().filter(|e| e.0 == owner).map(|e| e.1).collect();
    o.owners.retain(|e| e.0 != owner);
    drop(o);
    for h in roots {
        destroy(rt, target(rt, h));
        free(rt, h);
    }
}

/// Shows or hides all of `owner`'s items (their root's active flag).
pub unsafe fn set_visible(rt: &Runtime, owner: &str, on: bool) {
    let mut o = lock(&O);
    for e in o.owners.iter_mut().filter(|e| e.0 == owner) {
        if e.2 != on {
            let go = target(rt, e.1);
            if alive(rt, go) {
                set_active(rt, go, on);
            }
            e.2 = on;
        }
    }
}

// ------------------------------------------------------------------ pictures made at runtime

/// A sprite from our own pixels (`w` x `h`, rows top first, every pixel fully opaque or fully
/// clear): RGBA32 texture, point filtering, no mipmaps, the game's 32 pixels per unit, so
/// [`icon`] draws one texel per game pixel. The caller owns it (keep a GC handle, free it with
/// [`free_sprite`]).
pub unsafe fn sprite_from_pixels(rt: &Runtime, name: &str, w: i32, h: i32, px: &[[u8; 4]]) -> Result<Ptr, String> {
    let hard: Vec<[u8; 4]> = px.iter().map(|p| if p[3] >= 128 { [p[0], p[1], p[2], 255] } else { [0; 4] }).collect();
    sprite_from_soft_pixels(rt, name, w, h, &hard)
}

/// [`sprite_from_pixels`] with the alpha kept as it is (the villager counter's backdrop).
pub unsafe fn sprite_from_soft_pixels(rt: &Runtime, name: &str, w: i32, h: i32, px: &[[u8; 4]]) -> Result<Ptr, String> {
    if w <= 0 || h <= 0 || px.len() != (w * h) as usize {
        return Err(format!("bad picture {w}x{h} with {} pixels", px.len()));
    }
    let tk = rt.class(CORE, "UnityEngine", "Texture2D").ok_or("Texture2D class")?;
    let ctor = rt.methods_named(tk, ".ctor", 4).into_iter().find(|m| rt.param_type_name(*m, 2) == "UnityEngine.TextureFormat").ok_or("Texture2D(int,int,TextureFormat,bool)")?;
    let tex = (rt.api.il2cpp_object_new)(tk);
    let (mut a, mut b, mut fmt, mut mip) = (w, h, 4i32 /* RGBA32 */, 0u8);
    rt.invoke(ctor, tex, &mut [&mut a as *mut i32 as *mut c_void, &mut b as *mut i32 as *mut c_void, &mut fmt as *mut i32 as *mut c_void, &mut mip as *mut u8 as *mut c_void])?;
    set_i32(rt, tex, "set_filterMode", 0);
    set_i32(rt, tex, "set_wrapMode", 1);
    set_i32(rt, tex, "set_hideFlags", 32);
    if let Some(n) = Some(rt.new_string(name)) {
        let _ = invoke_inst(rt, tex, "set_name", &mut [n]);
    }
    let set_px = rt.methods_named(tk, "SetPixel", 3).into_iter().next().ok_or("SetPixel")?;
    for row in 0..h {
        for col in 0..w {
            let p = px[(row * w + col) as usize];
            let mut c = p.map(|v| v as f32 / 255.0);
            let (mut x, mut y) = (col, h - 1 - row);
            rt.invoke(set_px, tex, &mut [&mut x as *mut i32 as *mut c_void, &mut y as *mut i32 as *mut c_void, c.as_mut_ptr() as *mut c_void])?;
        }
    }
    invoke_inst(rt, tex, "Apply", &mut [])?;
    let sk = rt.class(CORE, "UnityEngine", "Sprite").ok_or("Sprite class")?;
    let create = rt.methods_named(sk, "Create", 6).into_iter().next().ok_or("Sprite.Create/6")?;
    let mut rect = [0.0f32, 0.0, w as f32, h as f32];
    let (mut pivot, mut ppu, mut extrude, mut mesh) = ([0.0f32, 0.0], SPRITE_PPU, 0u32, 0i32 /* FullRect */);
    let s = rt.invoke(create, std::ptr::null_mut(), &mut [tex, rect.as_mut_ptr() as *mut c_void, pivot.as_mut_ptr() as *mut c_void, &mut ppu as *mut f32 as *mut c_void, &mut extrude as *mut u32 as *mut c_void, &mut mesh as *mut i32 as *mut c_void])?;
    if s.is_null() {
        destroy(rt, tex);
        return Err("Sprite.Create returned null".into());
    }
    set_i32(rt, s, "set_hideFlags", 32);
    Ok(s)
}

/// Destroys a sprite made by [`sprite_from_pixels`] and its texture, and drops the overlay's
/// handle on it. Remove or replace the items showing it first.
pub unsafe fn free_sprite(rt: &Runtime, sprite: Ptr) {
    if sprite.is_null() {
        return;
    }
    let gone: Vec<usize> = {
        let mut v = lock(&H);
        let g = v.iter().filter(|e| e.0 == sprite as usize).map(|e| e.1).collect();
        v.retain(|e| e.0 != sprite as usize);
        g
    };
    let tex = if alive(rt, sprite) { get_obj(rt, sprite, "get_texture") } else { None };
    destroy(rt, sprite);
    if let Some(t) = tex {
        destroy(rt, t);
    }
    for h in gone {
        free(rt, h);
    }
}

/// The world camera's visible rectangle: centre and half extents in world units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldView {
    pub x: f32,
    pub y: f32,
    pub half_w: f32,
    pub half_h: f32,
}

/// The main world camera (`CameraMarshaller.GetCamera(0)`): where it looks now.
pub unsafe fn world_view(rt: &Runtime) -> Option<WorldView> {
    let cm = coop::singleton(rt, "CameraMarshaller")?;
    let mut id = 0i32;
    let mc = invoke_inst(rt, cm, "GetCamera", &mut [&mut id as *mut i32 as *mut c_void]).ok().filter(|p| !p.is_null())?;
    let cam = get_obj(rt, mc, "get__camera").filter(|c| alive(rt, *c))?;
    let ortho = get::<f32>(rt, cam, "get_orthographicSize").filter(|o| *o > 0.0)?;
    let aspect = get::<f32>(rt, cam, "get_aspect").filter(|a| *a > 0.0)?;
    let tr = get_obj(rt, cam, "get_transform")?;
    let p = get::<[f32; 3]>(rt, tr, "get_position")?;
    Some(WorldView { x: p[0], y: p[1], half_w: ortho * aspect, half_h: ortho })
}

/// What the game draws for some of its sprite renderers, read back once as pixels. The game's own
/// renderers are drawn as they are (sprite, material and property block, so the game's recolour
/// shader paints them; flips, colour), farther ones first, by a one-shot command buffer into a
/// `w` x `h` render texture at one texel per game pixel (32 per world unit), the way the game's
/// own pipeline (`KingdomRenderPipeline`) targets its textures. Nothing of the game's is changed.
/// `origin` is the world point that lands on pixel (`ox`, `oy`) from the lower left. Returns rows
/// top first, every pixel fully opaque or fully clear.
pub unsafe fn snapshot(rt: &Runtime, parts: &[Ptr], origin: [f32; 3], w: i32, h: i32, ox: i32, oy: i32) -> Result<Vec<[u8; 4]>, String> {
    snapshot_with(rt, parts, origin, w, h, ox, oy, 0, [0.0; 4])
}

/// [`snapshot`] with the shader pass (-1 = all) and a clear colour (bring-up checks).
pub unsafe fn snapshot_with(rt: &Runtime, parts: &[Ptr], origin: [f32; 3], w: i32, h: i32, ox: i32, oy: i32, pass: i32, clear_to: [f32; 4]) -> Result<Vec<[u8; 4]>, String> {
    if w <= 0 || h <= 0 || w > 256 || h > 256 {
        return Err("bad snapshot size".into());
    }
    let cbk = rt.class(CORE, "UnityEngine.Rendering", "CommandBuffer").ok_or("CommandBuffer class")?;
    let rtik = rt.class(CORE, "UnityEngine.Rendering", "RenderTargetIdentifier").ok_or("RenderTargetIdentifier class")?;
    let to_id = rt.methods_named(rtik, "op_Implicit", 1).into_iter().find(|m| rt.param_type_name(*m, 0) == "UnityEngine.Texture").ok_or("RenderTargetIdentifier.op_Implicit(Texture)")?;
    let set_rt = rt.methods_named(cbk, "SetRenderTarget", 1).into_iter().find(|m| rt.param_type_name(*m, 0) == "UnityEngine.Rendering.RenderTargetIdentifier").ok_or("CommandBuffer.SetRenderTarget(RenderTargetIdentifier)")?;
    let clear = rt.methods_named(cbk, "ClearRenderTarget", 3).into_iter().find(|m| rt.param_type_name(*m, 0) == "System.Boolean").ok_or("CommandBuffer.ClearRenderTarget(bool,bool,Color)")?;
    let viewport = rt.method(cbk, "SetViewport", 1).ok_or("CommandBuffer.SetViewport")?;
    let set_vp = rt.method(cbk, "SetViewProjectionMatrices", 2).ok_or("CommandBuffer.SetViewProjectionMatrices")?;
    let draw = rt.method(cbk, "DrawRenderer", 4).ok_or("CommandBuffer.DrawRenderer(Renderer, Material, int, int)")?;
    let gk = rt.class(CORE, "UnityEngine", "Graphics").ok_or("Graphics class")?;
    let exec = rt.method(gk, "ExecuteCommandBuffer", 1).ok_or("Graphics.ExecuteCommandBuffer")?;
    let mk = rt.class(CORE, "UnityEngine", "Matrix4x4").ok_or("Matrix4x4 class")?;
    let ortho = rt.method(mk, "Ortho", 6).ok_or("Matrix4x4.Ortho")?;
    // Draw order as the game's: sorting layer, sorting order, then farther (larger z) first.
    let mut list: Vec<(i32, i32, f32, Ptr, Ptr)> = Vec::new();
    for &r in parts {
        if !alive(rt, r) || get_obj(rt, r, "get_sprite").filter(|s| alive(rt, *s)).is_none() {
            continue;
        }
        let Some(mat) = get_obj(rt, r, "get_sharedMaterial").filter(|m| alive(rt, *m)) else { continue };
        let z = get_obj(rt, r, "get_transform").and_then(|t| get::<[f32; 3]>(rt, t, "get_position")).map_or(0.0, |p| p[2]);
        list.push((get::<i32>(rt, r, "get_sortingLayerID").unwrap_or(0), get::<i32>(rt, r, "get_sortingOrder").unwrap_or(0), z, r, mat));
    }
    list.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)).then(b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal)));
    let rtex = new_render_texture(rt, w, h)?;
    // The command buffer's render target outlives the execute: put the active one back after the
    // read, before our texture goes.
    let prev_active = rt.call_static(CORE, "UnityEngine", "RenderTexture", "get_active", &mut []).unwrap_or(std::ptr::null_mut());
    let set_active = rt.class(CORE, "UnityEngine", "RenderTexture").and_then(|k| rt.method(k, "set_active", 1));
    let cb = match rt.new_object(cbk) {
        Ok(cb) => cb,
        Err(e) => {
            destroy(rt, rtex);
            return Err(e);
        }
    };
    let r = (|| -> Result<Vec<[f32; 4]>, String> {
        let id = rt.invoke(to_id, std::ptr::null_mut(), &mut [rtex])?;
        if id.is_null() {
            return Err("RenderTargetIdentifier".into());
        }
        rt.invoke(set_rt, cb, &mut [(id as usize + 0x10) as *mut c_void])?;
        let mut rect = [0.0f32, 0.0, w as f32, h as f32];
        rt.invoke(viewport, cb, &mut [rect.as_mut_ptr() as *mut c_void])?;
        let (mut cd, mut cc, mut bg) = (1u8, 1u8, clear_to);
        rt.invoke(clear, cb, &mut [&mut cd as *mut u8 as *mut c_void, &mut cc as *mut u8 as *mut c_void, bg.as_mut_ptr() as *mut c_void])?;
        // View: world -> camera (camera looks down -z in view space), 10 units in front.
        let ppu = SPRITE_PPU;
        let cx = origin[0] + (w as f32 / 2.0 - ox as f32) / ppu;
        let cy = origin[1] + (h as f32 / 2.0 - oy as f32) / ppu;
        let cz = origin[2] - 10.0;
        // Column-major m00 m10 m20 m30, m01 ...
        let mut view: [f32; 16] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, -cx, -cy, cz, 1.0];
        let (hw, hh) = (w as f32 / 2.0 / ppu, h as f32 / 2.0 / ppu);
        // Depth range around the sprites: inside the clip range under either depth convention.
        let (mut l, mut rr, mut b, mut t, mut n, mut f) = (-hw, hw, -hh, hh, 0.01f32, 50.0f32);
        let pm = rt.invoke(ortho, std::ptr::null_mut(), &mut [&mut l as *mut f32 as *mut c_void, &mut rr as *mut f32 as *mut c_void, &mut b as *mut f32 as *mut c_void, &mut t as *mut f32 as *mut c_void, &mut n as *mut f32 as *mut c_void, &mut f as *mut f32 as *mut c_void])?;
        let mut proj = rt.unbox::<[f32; 16]>(pm).ok_or("Ortho result")?;
        rt.invoke(set_vp, cb, &mut [view.as_mut_ptr() as *mut c_void, proj.as_mut_ptr() as *mut c_void])?;
        for (_, _, _, r, mat) in &list {
            let (mut sub, mut ps) = (0i32, pass);
            rt.invoke(draw, cb, &mut [*r, *mat, &mut sub as *mut i32 as *mut c_void, &mut ps as *mut i32 as *mut c_void])?;
        }
        rt.invoke(exec, std::ptr::null_mut(), &mut [cb])?;
        read_render_texture(rt, rtex, w, h)
    })();
    let _ = invoke_inst(rt, cb, "Dispose", &mut []);
    if let Some(m) = set_active {
        let _ = rt.invoke(m, std::ptr::null_mut(), &mut [prev_active]);
    }
    destroy(rt, rtex);
    let px = r?;
    // Rows bottom first -> top first; alpha to 0 or 1 (pixel art: the edge texels are whole).
    let mut v = Vec::with_capacity((w * h) as usize);
    for row in (0..h).rev() {
        for col in 0..w {
            let c = px[(row * w + col) as usize];
            v.push(if c[3] >= 0.5 { [(c[0].clamp(0.0, 1.0) * 255.0).round() as u8, (c[1].clamp(0.0, 1.0) * 255.0).round() as u8, (c[2].clamp(0.0, 1.0) * 255.0).round() as u8, 255] } else { [0; 4] });
        }
    }
    Ok(v)
}

/// Whether a renderer draws mirrored (flipX against a negative x scale).
pub unsafe fn mirrored(rt: &Runtime, r: Ptr) -> bool {
    let flip = get::<u8>(rt, r, "get_flipX").unwrap_or(0) != 0;
    let neg = get_obj(rt, r, "get_transform").and_then(|t| get::<[f32; 3]>(rt, t, "get_lossyScale")).is_some_and(|s| s[0] < 0.0);
    flip != neg
}

// ------------------------------------------------------------------ JSON

pub unsafe fn sprite_json(rt: &Runtime, s: Ptr) -> Json {
    let mut j = Json::obj().with("name", get_obj(rt, s, "get_name").and_then(|n| rt.read_string(n)));
    j.set("ppu", get::<f32>(rt, s, "get_pixelsPerUnit"));
    if let Some(r) = get::<[f32; 4]>(rt, s, "get_rect") {
        j.set("rect", r.iter().map(|v| Json::from(*v)).collect::<Vec<_>>());
    }
    if let Some(b) = bounds(rt, s) {
        j.set("bounds_center_extents", b.iter().map(|v| Json::from((*v * 1000.0).round() / 1000.0)).collect::<Vec<_>>());
    }
    j.set("px", sprite_px(rt, s).map(|(w, h)| format!("{w}x{h}")));
    if let Some(t) = get_obj(rt, s, "get_texture") {
        j.set("texture", Json::obj().with("name", get_obj(rt, t, "get_name").and_then(|n| rt.read_string(n))).with("filter", get::<i32>(rt, t, "get_filterMode")).with("mips", get::<i32>(rt, t, "get_mipmapCount")).with("w", get::<i32>(rt, t, "get_width")).with("h", get::<i32>(rt, t, "get_height")));
    }
    j
}

pub unsafe fn state_json(rt: &Runtime, owner: Option<&str>) -> Json {
    let o = lock(&O);
    let items: Vec<Json> = o
        .items
        .iter()
        .filter(|i| owner.is_none_or(|w| w == i.owner))
        .map(|i| {
            Json::obj()
                .with("owner", i.owner)
                .with("key", i.key.clone())
                .with("kind", match &i.content {
                    Content::Icon(_) | Content::Back(_) => "icon".to_string(),
                    Content::Text(t) => format!("text {t}"),
                })
                .with("anchor", i.anchor.name())
                .with("x", i.x)
                .with("y", i.y)
                .with("w", i.w)
                .with("h", i.h)
                .with("built", alive_h(rt, i.go))
        })
        .collect();
    let mut j = Json::obj().with("items", items).with("last_error", o.last_error.clone());
    if let Some(c) = o.ctx {
        j.set(
            "ctx",
            Json::obj()
                .with("px_w", c.px_w)
                .with("px_h", c.px_h)
                .with("ortho", c.ortho)
                .with("game_px_units", c.g)
                .with("game_px_screen_px", c.scale)
                .with("purse_texel_screen_px", c.purse_scale)
                .with("screen_game_px", format!("{}x{}", (c.wu / c.g).round(), (c.hu / c.g).round()))
                .with("z", c.z)
                .with("layer", c.layer)
                .with("sorting", format!("{}/{}", c.sort_layer, c.sort_order)),
        );
    }
    j.set("owners", o.owners.iter().map(|e| Json::obj().with("owner", e.0).with("visible", e.2)).collect::<Vec<_>>());
    if let Some((f, l)) = o.colors {
        j.set("digit_colors", Json::obj().with("fill", f.iter().map(|v| Json::from(*v)).collect::<Vec<_>>()).with("outline", l.iter().map(|v| Json::from(*v)).collect::<Vec<_>>()));
    }
    j
}

/// Bring-up facts: the interface camera, its target, the purse renderer, the game state.
pub unsafe fn probe_json(rt: &Runtime) -> Json {
    let mut j = Json::obj().with("not_playable", not_playable_reason(rt));
    if let Some(m) = coop::singleton(rt, "Managers") {
        if let Some(game) = rt.get_field::<Ptr>(m, "game").filter(|p| !p.is_null()) {
            j.set("game_state", get::<i32>(rt, game, "get_state"));
        }
    }
    let Some((ic, cam)) = interface_camera(rt) else { return j.with("camera", "none") };
    let tr = get_obj(rt, cam, "get_transform");
    let mut cj = Json::obj()
        .with("ortho", get::<f32>(rt, cam, "get_orthographicSize"))
        .with("px", format!("{:?}x{:?}", get::<i32>(rt, cam, "get_pixelWidth"), get::<i32>(rt, cam, "get_pixelHeight")))
        .with("aspect", get::<f32>(rt, cam, "get_aspect"))
        .with("near", get::<f32>(rt, cam, "get_nearClipPlane"))
        .with("far", get::<f32>(rt, cam, "get_farClipPlane"))
        .with("mask", get::<i32>(rt, cam, "get_cullingMask"));
    if let Some(t) = tr {
        cj.set("pos", format!("{:?}", get::<[f32; 3]>(rt, t, "get_position")));
        cj.set("scale", format!("{:?}", get::<[f32; 3]>(rt, t, "get_lossyScale")));
    }
    if let Some(rtx) = get_obj(rt, cam, "get_targetTexture") {
        cj.set("target", format!("{:?}x{:?} filter {:?}", get::<i32>(rt, rtx, "get_width"), get::<i32>(rt, rtx, "get_height"), get::<i32>(rt, rtx, "get_filterMode")));
    }
    for (i, n) in ["bl", "br", "tl", "tr"].iter().enumerate() {
        let mut c = i as i32;
        if let Ok(b) = invoke_inst(rt, ic, "GetCameraBound", &mut [&mut c as *mut i32 as *mut c_void]) {
            cj.set(&format!("bound_{n}"), format!("{:?}", rt.unbox::<[f32; 3]>(b)));
        }
    }
    j.set("camera", cj);
    j.set("world_scale", world_scale(rt).map(|(s, x)| format!("{s} (exact {x})")));
    if let Some(main) = rt.call_static(CORE, "UnityEngine", "Camera", "get_main", &mut []).ok().filter(|p| !p.is_null()) {
        j.set("main_camera", Json::obj().with("ortho", get::<f32>(rt, main, "get_orthographicSize")).with("px", format!("{:?}x{:?}", get::<i32>(rt, main, "get_pixelWidth"), get::<i32>(rt, main, "get_pixelHeight"))).with("target", get_obj(rt, main, "get_targetTexture").map(|t| format!("{:?}x{:?}", get::<i32>(rt, t, "get_width"), get::<i32>(rt, t, "get_height")))));
    }
    if let Some(front) = purse_front(rt, ic) {
        let go = get_obj(rt, front, "get_gameObject");
        let mut fj = Json::obj()
            .with("layer", go.and_then(|g| get::<i32>(rt, g, "get_layer")))
            .with("active", go.and_then(|g| get::<u8>(rt, g, "get_activeInHierarchy")).map(|b| b != 0))
            .with("sorting", format!("{:?}/{:?}", get::<i32>(rt, front, "get_sortingLayerID"), get::<i32>(rt, front, "get_sortingOrder")))
            .with("material", get_obj(rt, front, "get_sharedMaterial").and_then(|m| get_obj(rt, m, "get_name")).and_then(|n| rt.read_string(n)));
        if let Some(t) = get_obj(rt, front, "get_transform") {
            fj.set("pos", format!("{:?}", get::<[f32; 3]>(rt, t, "get_position")));
            fj.set("scale", format!("{:?}", get::<[f32; 3]>(rt, t, "get_lossyScale")));
        }
        if let Some(s) = get_obj(rt, front, "get_sprite") {
            fj.set("sprite", sprite_json(rt, s));
        }
        j.set("purse_front", fj);
    } else {
        j.set("purse_front", "none");
    }
    let _ = ACS;
    j
}

/// Test-only `overlay` ctl: every item of every mod.
pub fn register_commands() {
    crate::ctl::register(crate::ctl::Command { name: "overlay", main_thread: true, handler: cmd_overlay, help: "core overlay: every item (owner mod, key, icon or text, corner, game-pixel position and size, built), the pixel scale and the purse renderer it copies" });
}

fn cmd_overlay(req: &Json) -> Json {
    let Some(s) = crate::shared() else { return Json::obj().with("ok", false).with("error", "runtime not up") };
    unsafe {
        let mut j = state_json(&s.rt, None);
        if req.get("probe").is_some() {
            j.set("probe", probe_json(&s.rt));
        }
        j
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchors_parse_and_name() {
        for a in [Anchor::TopLeft, Anchor::TopRight, Anchor::BottomLeft, Anchor::BottomRight] {
            assert_eq!(Anchor::parse(a.name()), Some(a));
        }
        assert_eq!(Anchor::parse("Top_Right"), Some(Anchor::TopRight));
        assert_eq!(Anchor::parse("middle"), None);
        assert!(Anchor::TopRight.right() && Anchor::TopRight.top());
        assert!(!Anchor::BottomLeft.right() && !Anchor::BottomLeft.top());
    }

    #[test]
    fn digits_are_3x5_with_a_closed_outline() {
        for d in 0..10 {
            let c = glyph_cells(d);
            let fill: usize = c.iter().flatten().filter(|v| **v == 2).count();
            assert!(fill >= 5, "digit {d}");
            // The border ring never holds fill, and every fill pixel has no clear 8-neighbour.
            for y in 0..GLYPH_H as usize {
                for x in 0..GLYPH_W as usize {
                    let edge = y == 0 || x == 0 || y == GLYPH_H as usize - 1 || x == GLYPH_W as usize - 1;
                    if edge {
                        assert_ne!(c[y][x], 2, "digit {d} fill on the border");
                    }
                    if c[y][x] == 2 {
                        for dy in -1i32..=1 {
                            for dx in -1i32..=1 {
                                let v = c[(y as i32 + dy) as usize][(x as i32 + dx) as usize];
                                assert_ne!(v, 0, "digit {d}: fill at {x},{y} touches clear");
                            }
                        }
                    }
                }
            }
        }
        // Distinct shapes.
        let all: Vec<_> = (0..10).map(glyph_cells).collect();
        for i in 0..10 {
            for k in i + 1..10 {
                assert_ne!(all[i], all[k], "{i} and {k} look the same");
            }
        }
    }

    #[test]
    fn opaque_box_finds_the_drawn_texels() {
        // 6x4, opaque at (1,1), (4,2) and a half-transparent texel that does not count.
        let img = |x: i32, y: i32| match (x, y) {
            (1, 1) | (4, 2) => 1.0,
            (5, 3) => 0.3,
            _ => 0.0,
        };
        assert_eq!(opaque_box(6, 4, img), Some([1, 1, 4, 2]));
        assert_eq!(opaque_box(6, 4, |_, _| 0.0), None);
        assert_eq!(opaque_box(3, 2, |_, _| 1.0), Some([0, 0, 3, 2]));
    }

    #[test]
    fn cap_height_keeps_the_feet_and_retrims_the_sides() {
        // A pikeman-like frame, rows counted from the bottom: body x 2..6 on rows 1..10, a pike
        // at x 8 on rows 1..30.
        let img = |x: i32, y: i32| if ((2..=6).contains(&x) && (1..=10).contains(&y)) || (x == 8 && (1..=30).contains(&y)) { 1.0 } else { 0.0 };
        let b = opaque_box(12, 32, img).unwrap();
        assert_eq!(b, [2, 1, 7, 30]);
        // Capped at 12 rows: bottom rows 1..12 stay, pike and body both still in.
        assert_eq!(cap_height(b, 12, img, 12), [2, 1, 7, 12]);
        // Feet only (the body ends at row 10; at 5 rows only rows 1..5).
        assert_eq!(cap_height(b, 5, img, 12), [2, 1, 7, 5]);
        // A frame that fits, or no cap: unchanged.
        assert_eq!(cap_height(b, 30, img, 12), b);
        assert_eq!(cap_height(b, 0, img, 12), b);
        // Only the pike above row 10: capping to rows 1..3 of a frame starting at row 11 trims to it.
        let high = |x: i32, y: i32| if x == 8 && (11..=30).contains(&y) || ((2..=6).contains(&x) && y == 30) { 1.0 } else { 0.0 };
        let hb = opaque_box(12, 32, high).unwrap();
        assert_eq!(cap_height(hb, 3, high, 12), [8, 11, 1, 3]);
    }

    #[test]
    fn text_width_counts_digits_and_shared_outlines() {
        assert_eq!(text_width(""), 0);
        assert_eq!(text_width("7"), 5);
        assert_eq!(text_width("12"), 9);
        assert_eq!(text_width("1x2"), 9);
        assert_eq!(text_width("9999"), 17);
    }

    #[test]
    fn placement_is_whole_game_pixels_from_the_corner() {
        let c = Ctx { g: 1.0 / 32.0, wu: 10.0, hu: 5.625, px_w: 960, px_h: 540, ..Ctx::default() };
        // 320 x 180 game pixels.
        let (x, y) = place(&c, Anchor::TopRight, 4, 4, 10, 7);
        assert_eq!(((x + 5.0) * 32.0).round() as i32, 320 - 4 - 10);
        assert_eq!(((y + 2.8125) * 32.0).round() as i32, 180 - 4 - 7);
        let (x, y) = place(&c, Anchor::BottomLeft, 4, 2, 10, 7);
        assert_eq!(((x + 5.0) * 32.0).round() as i32, 4);
        assert_eq!(((y + 2.8125) * 32.0).round() as i32, 2);
        for v in [x, y] {
            let px = (v + 5.0) * 32.0;
            assert!((px - px.round()).abs() < 1e-3);
        }
    }
}
