//! `offscreen`: off-screen player markers (docs/design/ideas/OFFSCREEN-PLAYERS.md).
//!
//! A client-side presentation mod. For every other monarch this game shows (players service
//! `seen`: puppets on clients, P2 and the Pk monarchs on the host) that is off screen, a small
//! pixel portrait hugs the left or right screen edge:
//! - **Portrait:** the head and crown of that player's monarch as the game draws it (their skin):
//!   the game's own rider and crown renderers are copied with their material and property block
//!   and rendered once into pixels (`overlay::snapshot`), then cropped. The nearest group uses the
//!   big crop, farther groups a smaller crop at the same pixel scale (never a scaled sprite).
//!   Portraits face inward.
//! - **Dim (`dim`):** `palette` maps every colour to a darker colour of the portrait's own palette,
//!   `dither` covers every other pixel (a 50% checkerboard on whole game pixels) with the
//!   portrait's darkest colour, `none` keeps the colours. Every pixel stays fully opaque or clear.
//! - **Layout:** per side sorted by distance from the local monarch; the nearest at the edge,
//!   farther groups a few whole pixels inward. Players close to each other merge into one group
//!   with a count (pixel digits above the portrait). The portrait sits at the height where that
//!   monarch's head is on screen.
//! - **Distance (`distance`):** pixel digits (world units) or a stepped arrow under the portrait,
//!   never both; nothing within `near` world units.
//!
//! Reads only: no hooks; our objects are overlay items and a one-shot snapshot rig.

use crate::coop::{field_addr, invoke_inst, lock};
use crate::il2cpp::{Ptr, Runtime};
use crate::json::Json;
use crate::overlay::{self, Anchor};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

pub const ID: &str = "offscreen";

// ------------------------------------------------------------------ config

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dim {
    Palette,
    Dither,
    None,
}

impl Dim {
    pub fn parse(s: &str) -> Option<Dim> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "palette" => Dim::Palette,
            "dither" => Dim::Dither,
            "none" | "off" => Dim::None,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Dim::Palette => "palette",
            Dim::Dither => "dither",
            Dim::None => "none",
        }
    }
}

/// What tells the distance: pixel digits or a stepped arrow (never both), or nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Distance {
    Digits,
    Arrow,
    Off,
}

impl Distance {
    pub fn parse(s: &str) -> Option<Distance> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "digits" | "text" | "on" | "true" => Distance::Digits,
            "arrow" => Distance::Arrow,
            "off" | "none" | "false" => Distance::Off,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Distance::Digits => "digits",
            Distance::Arrow => "arrow",
            Distance::Off => "off",
        }
    }
}

/// `[offscreen]` in kmp.toml.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OffscreenConfig {
    pub enabled: bool,
    pub distance: Distance,
    pub dim: Dim,
    /// No distance hint for players within this many world units of the local monarch.
    pub near: f32,
}

impl Default for OffscreenConfig {
    fn default() -> Self {
        OffscreenConfig { enabled: true, distance: Distance::Digits, dim: Dim::Palette, near: 24.0 }
    }
}

pub const DEFAULT_TEXT: &str = "\n[offscreen]\n\
# Off-screen player markers (co-op): a small portrait of each player off screen at the screen edge.\n\
enabled = true\n\
# Distance under the portrait: \"digits\" (world units), \"arrow\" (length steps with distance) or \"off\".\n\
distance = \"digits\"\n\
# Marker look: \"palette\" (darker colours of the portrait's own palette), \"dither\" (50% checkerboard) or \"none\".\n\
dim = \"palette\"\n\
# No distance hint within this many world units.\n\
near = 24\n";

impl OffscreenConfig {
    pub fn is_key(k: &str) -> bool {
        k.starts_with("offscreen.")
    }
    /// Applies one `offscreen.*` key; false = unknown key or wrong type.
    pub fn apply(&mut self, k: &str, v: &crate::config::Value) -> bool {
        use crate::config::Value;
        match (k, v) {
            ("offscreen.enabled", Value::Bool(b)) => self.enabled = *b,
            ("offscreen.distance", Value::Bool(b)) => self.distance = if *b { Distance::Digits } else { Distance::Off },
            ("offscreen.distance", Value::Str(s)) => match Distance::parse(s) {
                Some(d) => self.distance = d,
                None => return false,
            },
            ("offscreen.dim", Value::Str(s)) => match Dim::parse(s) {
                Some(d) => self.dim = d,
                None => return false,
            },
            ("offscreen.near", Value::Int(i)) if (0..=10_000).contains(i) => self.near = *i as f32,
            ("offscreen.near", Value::Float(f)) if (0.0..=10_000.0).contains(f) => self.near = *f as f32,
            _ => return false,
        }
        true
    }
}

// ------------------------------------------------------------------ pure: who shows where

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    pub fn name(self) -> &'static str {
        match self {
            Side::Left => "left",
            Side::Right => "right",
        }
    }
    fn anchor(self) -> Anchor {
        match self {
            Side::Left => Anchor::BottomLeft,
            Side::Right => Anchor::BottomRight,
        }
    }
}

/// One other monarch: slot, world x, and how far its drawing reaches left and right of x (world
/// units): it counts as off screen only once all of it is past the edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Other {
    pub slot: u8,
    pub x: f32,
    pub reach: f32,
}

/// Markers that merged into one: the nearest first.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub side: Side,
    /// 0 = at the edge (big portrait), 1.. inward (small portrait).
    pub tier: usize,
    pub slots: Vec<u8>,
    /// World units from the local monarch to the nearest member.
    pub dist: f32,
}

/// Stephen's rule (2026-12-12): a marker only shows while no part of that player is on screen.
/// A marker shows once a monarch's whole drawing is this far past the screen edge (world units)
/// and goes as soon as the drawing comes within [`EDGE_KEEP`] of the edge: the hysteresis band
/// lies wholly outside the screen, so a marker and any pixel of its monarch are never on screen
/// together (no flicker either). A gap with neither on screen is fine.
pub const EDGE_IN: f32 = 0.75;
/// A shown marker goes once the drawing is less than this far outside. The decision reads
/// positions in the pumped Update, before that frame's moves and camera follow, so it can be a
/// frame late: this margin covers a frame of closing speed (both monarchs galloping toward each
/// other, about 22 units/s, is 0.37 units at 60 fps and 0.73 at 30 fps; one galloping at 30 fps
/// is 0.37). Argued from the speeds, not seen frame by frame.
pub const EDGE_KEEP: f32 = 0.5;
/// Added to the measured reach: the reach comes from one animation frame (the one in the portrait
/// snapshot), and other walk or gallop frames may reach a little farther.
pub const REACH_PAD: f32 = 2.0 / 32.0;
/// Reach used before a monarch's portrait (and so its measured drawing) exists: half the snapshot
/// box, wider than any steed frame seen (64 px = 2 units).
pub const DEFAULT_REACH: f32 = 1.5;
/// Markers within this many world units of each other merge.
pub const MERGE: f32 = 6.0;
/// Groups per side; farther players join the last one.
pub const MAX_TIERS: usize = 3;

/// Off-screen test with hysteresis: `reach` = how far the drawing extends from `x` to either side,
/// `was` = shown last time.
pub fn off_screen(view_x: f32, half_w: f32, x: f32, reach: f32, was: bool) -> Option<Side> {
    let d = (x - view_x).abs() - half_w - reach.max(0.0);
    let out = if was { d > EDGE_KEEP } else { d > EDGE_IN };
    out.then_some(if x < view_x { Side::Left } else { Side::Right })
}

/// Groups per side from the others off screen. `shown` = slots shown last time (hysteresis).
pub fn plan(view_x: f32, half_w: f32, local_x: f32, others: &[Other], shown: &[u8]) -> Vec<Group> {
    let mut out = Vec::new();
    for side in [Side::Left, Side::Right] {
        let mut v: Vec<(f32, u8)> = others.iter().filter(|o| off_screen(view_x, half_w, o.x, o.reach, shown.contains(&o.slot)) == Some(side)).map(|o| ((o.x - local_x).abs(), o.slot)).collect();
        v.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal).then(a.1.cmp(&b.1)));
        let mut groups: Vec<Group> = Vec::new();
        let mut last_d = f32::NEG_INFINITY;
        for (d, slot) in v {
            let n = groups.len();
            match groups.last_mut() {
                Some(g) if d - last_d <= MERGE || n >= MAX_TIERS => g.slots.push(slot),
                _ => groups.push(Group { side, tier: n, slots: vec![slot], dist: d }),
            }
            last_d = d;
        }
        out.extend(groups);
    }
    out
}

/// Digits for a distance: whole units, rounded to 5 below 100 and to 10 from 100 (so the number
/// does not churn every frame), at most 9999.
pub fn distance_text(d: f32) -> String {
    let d = d.max(0.0);
    let q = if d < 100.0 { (d / 5.0).round() * 5.0 } else { (d / 10.0).round() * 10.0 };
    (q as i64).min(9999).to_string()
}

/// Arrow shaft length in whole game pixels: 2 at `near`, 2 more per `ARROW_STEP` units, at most 16.
pub const ARROW_STEP: f32 = 20.0;
pub fn arrow_len(d: f32, near: f32) -> i32 {
    (2 + 2 * ((d - near).max(0.0) / ARROW_STEP).floor() as i32).clamp(2, 16)
}

/// A pixel arrow pointing out of the screen (left = towards the left edge): a 1-pixel shaft of
/// `len` and a 3-pixel head, outlined like the digits. Cells top row first: 0 clear, 1 outline,
/// 2 fill. Returns (w, h, cells).
pub fn arrow_cells(len: i32, left: bool) -> (i32, i32, Vec<u8>) {
    // Fill: head column at x 1 (3 high), shaft from x 1 to len + 1 on the middle row; then mirror.
    let (fw, fh) = (len + 2, 3);
    let (w, h) = (fw + 2, fh + 2);
    let mut fill = vec![false; (fw * fh) as usize];
    let mut put = |x: i32, y: i32| fill[(y * fw + x) as usize] = true;
    put(1, 0);
    put(1, 2);
    put(0, 1);
    for x in 1..fw {
        put(x, 1);
    }
    let mut c = vec![0u8; (w * h) as usize];
    for y in 0..fh {
        for x in 0..fw {
            if fill[(y * fw + x) as usize] {
                for dy in 0..3 {
                    for dx in 0..3 {
                        let i = ((y + dy) * w + x + dx) as usize;
                        if c[i] == 0 {
                            c[i] = 1;
                        }
                    }
                }
            }
        }
    }
    for y in 0..fh {
        for x in 0..fw {
            if fill[(y * fw + x) as usize] {
                c[((y + 1) * w + x + 1) as usize] = 2;
            }
        }
    }
    if !left {
        for row in c.chunks_mut(w as usize) {
            row.reverse();
        }
    }
    (w, h, c)
}

// ------------------------------------------------------------------ pure: portraits

pub type Px = [u8; 4];

fn lum(c: Px) -> f32 {
    0.299 * c[0] as f32 + 0.587 * c[1] as f32 + 0.114 * c[2] as f32
}

fn palette_of(px: &[Px]) -> Vec<Px> {
    let mut p: Vec<Px> = Vec::new();
    for c in px.iter().filter(|c| c[3] == 255) {
        if !p.contains(c) {
            p.push(*c);
        }
    }
    p
}

/// Palette dim: every colour becomes the colour of the picture's own palette that is darker and
/// nearest to half its brightness; the darkest colour stays. No new colour is made.
pub fn palette_darken(px: &mut [Px]) {
    let pal = palette_of(px);
    let map: Vec<(Px, Px)> = pal
        .iter()
        .map(|&c| {
            let t = [c[0] as f32 * 0.5, c[1] as f32 * 0.5, c[2] as f32 * 0.5];
            let best = pal.iter().filter(|d| lum(**d) < lum(c) - 1.0).min_by(|a, b| {
                let da: f32 = (0..3).map(|i| (a[i] as f32 - t[i]).powi(2)).sum();
                let db: f32 = (0..3).map(|i| (b[i] as f32 - t[i]).powi(2)).sum();
                da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
            });
            (c, best.copied().unwrap_or(c))
        })
        .collect();
    for p in px.iter_mut().filter(|p| p[3] == 255) {
        if let Some((_, d)) = map.iter().find(|(c, _)| c == p) {
            *p = *d;
        }
    }
}

/// Dither dim: every other opaque pixel (checkerboard on the picture's own pixel grid) becomes the
/// picture's darkest colour.
pub fn dither(px: &mut [Px], w: i32) {
    let Some(dark) = palette_of(px).into_iter().min_by(|a, b| lum(*a).partial_cmp(&lum(*b)).unwrap_or(std::cmp::Ordering::Equal)) else { return };
    for (i, p) in px.iter_mut().enumerate() {
        let (x, y) = (i as i32 % w, i as i32 / w);
        if p[3] == 255 && (x + y) % 2 == 1 {
            *p = dark;
        }
    }
}

pub fn apply_dim(px: &mut [Px], w: i32, dim: Dim) {
    match dim {
        Dim::Palette => palette_darken(px),
        Dim::Dither => dither(px, w),
        Dim::None => {}
    }
}

pub fn mirror(px: &[Px], w: i32) -> Vec<Px> {
    let mut v = px.to_vec();
    for row in v.chunks_mut(w as usize) {
        row.reverse();
    }
    v
}

/// A head crop of a snapshot (`w` x `h`, rows top first): `cw` x `ch` from the topmost opaque row,
/// centred on the opaque columns of its top `ch / 2` rows, then trimmed to opaque pixels.
/// Returns (x0, y0, w, h) inside the snapshot.
pub fn head_crop(px: &[Px], w: i32, h: i32, cw: i32, ch: i32) -> Option<[i32; 4]> {
    let opaque = |x: i32, y: i32| px[(y * w + x) as usize][3] == 255;
    let top = (0..h).find(|y| (0..w).any(|x| opaque(x, *y)))?;
    let rows = (top..(top + (ch / 2).max(1)).min(h)).collect::<Vec<_>>();
    let cols: Vec<i32> = (0..w).filter(|x| rows.iter().any(|y| opaque(*x, *y))).collect();
    let centre = (cols.first()? + cols.last()?) as f32 / 2.0;
    let x0 = ((centre - (cw - 1) as f32 / 2.0).round() as i32).clamp(0, (w - cw).max(0));
    let (x1, y1) = ((x0 + cw).min(w), (top + ch).min(h));
    // Trim clear edges.
    let xs: Vec<i32> = (x0..x1).filter(|x| (top..y1).any(|y| opaque(*x, y))).collect();
    let ys: Vec<i32> = (top..y1).filter(|y| (x0..x1).any(|x| opaque(x, *y))).collect();
    let (ax, bx, ay, by) = (*xs.first()?, *xs.last()?, *ys.first()?, *ys.last()?);
    Some([ax, ay, bx - ax + 1, by - ay + 1])
}

/// A head crop anchored on the crown: `cw` x `ch` from the crown's top row (`crown` = x0, top
/// row, width, rows top first), centred on the crown, then trimmed to opaque pixels.
pub fn crown_crop(px: &[Px], w: i32, h: i32, crown: (i32, i32, i32), cw: i32, ch: i32) -> Option<[i32; 4]> {
    let opaque = |x: i32, y: i32| px[(y * w + x) as usize][3] == 255;
    let centre = crown.0 as f32 + (crown.2 - 1) as f32 / 2.0;
    let x0 = ((centre - (cw - 1) as f32 / 2.0).round() as i32).clamp(0, (w - cw).max(0));
    let top = crown.1.clamp(0, h - 1);
    let (x1, y1) = ((x0 + cw).min(w), (top + ch).min(h));
    let xs: Vec<i32> = (x0..x1).filter(|x| (top..y1).any(|y| opaque(*x, y))).collect();
    let ys: Vec<i32> = (top..y1).filter(|y| (x0..x1).any(|x| opaque(x, *y))).collect();
    let (ax, bx, ay, by) = (*xs.first()?, *xs.last()?, *ys.first()?, *ys.last()?);
    Some([ax, ay, bx - ax + 1, by - ay + 1])
}

pub fn crop(px: &[Px], w: i32, r: [i32; 4]) -> Vec<Px> {
    let mut v = Vec::with_capacity((r[2] * r[3]) as usize);
    for y in r[1]..r[1] + r[3] {
        for x in r[0]..r[0] + r[2] {
            v.push(px[(y * w + x) as usize]);
        }
    }
    v
}

/// How far the opaque pixels of a snapshot (`w` wide, feet on column `w / 2`) reach left or right
/// of the feet, in world units (the farther side; a whole pixel counts).
pub fn drawing_reach(px: &[Px], w: i32) -> f32 {
    let feet = w / 2;
    let far = px.iter().enumerate().filter(|(_, p)| p[3] == 255).map(|(i, _)| {
        let x = i as i32 % w;
        if x >= feet { x - feet + 1 } else { feet - x }
    }).max();
    far.map_or(DEFAULT_REACH, |f| f as f32 / 32.0)
}

/// Big (nearest) and small (farther) head crops, in game pixels.
pub const BIG: (i32, i32) = (14, 14);
pub const SMALL: (i32, i32) = (9, 9);

// ------------------------------------------------------------------ pure: pixel layout

/// Where one group's pieces go, in game pixels from its side's bottom corner.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub portrait: (i32, i32),
    pub count: Option<(i32, i32, String)>,
    pub dist: Option<(i32, i32, String)>,
    pub arrow: Option<(i32, i32, i32)>,
}

pub const MARGIN: i32 = 2;
pub const GAP: i32 = 3;

/// Lays out one side's groups: `sizes[i]` = portrait size of group i (by tier), `bottom` = the
/// portrait's bottom line (game pixels from the screen bottom), `extra(i)` = the group's
/// distance hint (digits text or arrow length) when it has one.
pub fn layout_side(groups: &[Group], sizes: &[(i32, i32)], bottom: i32, screen_h: i32, dist: impl Fn(&Group) -> Option<Hint>) -> Vec<Placed> {
    let mut x = MARGIN;
    let mut out = Vec::new();
    for (g, &(w, h)) in groups.iter().zip(sizes) {
        let y = bottom.clamp(overlay::GLYPH_H + 2, (screen_h - h - overlay::GLYPH_H - 2).max(overlay::GLYPH_H + 2));
        let count = (g.slots.len() > 1).then(|| (x, y + h + 1, g.slots.len().min(99).to_string()));
        let (mut d, mut a) = (None, None);
        match dist(g) {
            Some(Hint::Digits(t)) => d = Some((x, y - overlay::GLYPH_H - 1, t)),
            Some(Hint::Arrow(len)) => a = Some((x, y - 5 - 1, len)),
            None => {}
        }
        out.push(Placed { portrait: (x, y), count, dist: d, arrow: a });
        let wide = [Some(w), out.last().and_then(|p| p.count.as_ref()).map(|c| overlay::text_width(&c.2)), out.last().and_then(|p| p.dist.as_ref()).map(|c| overlay::text_width(&c.2)), out.last().and_then(|p| p.arrow).map(|a| a.2 + 4)].into_iter().flatten().max().unwrap_or(w);
        x += wide + GAP;
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub enum Hint {
    Digits(String),
    Arrow(i32),
}

pub fn hint_for(cfg: &OffscreenConfig, d: f32) -> Option<Hint> {
    if d < cfg.near {
        return None;
    }
    match cfg.distance {
        Distance::Digits => Some(Hint::Digits(distance_text(d))),
        Distance::Arrow => Some(Hint::Arrow(arrow_len(d, cfg.near))),
        Distance::Off => None,
    }
}

// ------------------------------------------------------------------ live state

/// One player's portraits: (size tier 0 big / 1 small) x (facing right / left) sprites (GC
/// handles), their sizes, and the head's bottom in pixels above the monarch's feet.
struct Portrait {
    slot: u8,
    key: (i32, i32, Dim),
    sprites: [[usize; 2]; 2],
    sizes: [(i32, i32); 2],
    head_bottom: [i32; 2],
    /// How far the whole drawing reaches left or right of the feet, in world units.
    reach: f32,
}

static ON: AtomicBool = AtomicBool::new(false);
static LAST_VIEW_MS: AtomicU64 = AtomicU64::new(0);
static CFG: Mutex<Option<OffscreenConfig>> = Mutex::new(None);
static HIDDEN_WHY: Mutex<Option<String>> = Mutex::new(None);
static PORTRAITS: Mutex<Vec<Portrait>> = Mutex::new(Vec::new());
/// Last failed portrait build per slot: (slot, time, error).
static MISS: Mutex<Vec<(u8, u64, String)>> = Mutex::new(Vec::new());
/// Slots shown last view tick (edge hysteresis).
static SHOWN: Mutex<Vec<u8>> = Mutex::new(Vec::new());
/// What is drawn now, for `offscreen.state`.
static DRAWN: Mutex<Vec<(Group, Placed)>> = Mutex::new(Vec::new());
/// Arrow sprites by (len, left): GC handle.
static ARROWS: Mutex<Vec<(i32, bool, usize)>> = Mutex::new(Vec::new());

fn cfg() -> OffscreenConfig {
    lock(&CFG).unwrap_or_default()
}

unsafe fn target(rt: &Runtime, h: usize) -> Ptr {
    if h == 0 {
        std::ptr::null_mut()
    } else {
        (rt.api.il2cpp_gchandle_get_target)(h)
    }
}

unsafe fn get_obj(rt: &Runtime, obj: Ptr, m: &str) -> Option<Ptr> {
    invoke_inst(rt, obj, m, &mut []).ok().filter(|p| !p.is_null())
}

unsafe fn field_ptr(rt: &Runtime, obj: Ptr, name: &str) -> Option<Ptr> {
    field_addr(rt, obj, name).map(|a| *(a as *const Ptr)).filter(|p| !p.is_null())
}

unsafe fn position(rt: &Runtime, comp: Ptr) -> Option<[f32; 3]> {
    let tr = get_obj(rt, comp, "get_transform")?;
    rt.unbox::<[f32; 3]>(invoke_inst(rt, tr, "get_position", &mut []).ok()?)
}

unsafe fn shown_renderer(rt: &Runtime, r: Ptr) -> bool {
    overlay::alive(rt, r)
        && get_obj(rt, r, "get_gameObject").and_then(|g| rt.unbox::<u8>(invoke_inst(rt, g, "get_activeInHierarchy", &mut []).ok()?)).unwrap_or(0) != 0
        && rt.unbox::<u8>(invoke_inst(rt, r, "get_enabled", &mut []).unwrap_or(std::ptr::null_mut())).unwrap_or(0) != 0
}

/// Light effects drawn with the monarch (the water reflection light): not part of the portrait.
unsafe fn is_effect(rt: &Runtime, r: Ptr) -> bool {
    get_obj(rt, r, "get_sharedMaterial").and_then(|m| get_obj(rt, m, "get_shader")).and_then(|s| get_obj(rt, s, "get_name")).and_then(|n| rt.read_string(n)).is_some_and(|n| n.contains("Reflect"))
}

/// What draws a monarch as the game shows it: every shown sprite renderer of its steed (body,
/// rider, mane, ...) with the steed's root renderer first (it decides the facing), and the crown.
unsafe fn monarch_parts(rt: &Runtime, p: Ptr) -> (Vec<Ptr>, Option<Ptr>) {
    let mut v: Vec<Ptr> = Vec::new();
    if let Some(go) = field_ptr(rt, p, "_steed").and_then(|s| get_obj(rt, s, "get_gameObject")) {
        if let Some(t) = rt.class("UnityEngine.CoreModule.dll", "UnityEngine", "SpriteRenderer").and_then(|k| rt.type_object(k)) {
            if let Some(root) = invoke_inst(rt, go, "GetComponent", &mut [t]).ok().filter(|r| !r.is_null() && shown_renderer(rt, *r)) {
                v.push(root);
            }
            let mut inactive = 0u8;
            if let Ok(arr) = invoke_inst(rt, go, "GetComponentsInChildren", &mut [t, &mut inactive as *mut u8 as *mut std::ffi::c_void]) {
                if !arr.is_null() {
                    let n = (rt.api.il2cpp_array_length)(arr) as usize;
                    for i in 0..n.min(64) {
                        let r = *((arr as usize + 0x20 + i * 8) as *const Ptr);
                        if !r.is_null() && !v.contains(&r) && shown_renderer(rt, r) && !is_effect(rt, r) {
                            v.push(r);
                        }
                    }
                }
            }
        }
    }
    let crown = field_ptr(rt, p, "_crownSprite").filter(|r| shown_renderer(rt, *r));
    if let Some(c) = crown {
        if !v.contains(&c) {
            v.push(c);
        }
    }
    (v, crown)
}

/// Snapshot box: wide enough for any rider on any steed, feet `SNAP_FEET` px above the bottom.
const SNAP_W: i32 = 96;
const SNAP_H: i32 = 128;
const SNAP_FEET: i32 = 32;
/// The steed and rider sprites face right when not mirrored (snapshots are turned to that).
const NATIVE_FACES_RIGHT: bool = true;

/// Snapshot of `parts` around monarch `p` (rows top first), feet at (SNAP_W/2, SNAP_FEET), turned
/// to the sprites' own facing (`facing` mirrored = the picture is mirrored back around the feet).
unsafe fn snap_parts(rt: &Runtime, p: Ptr, parts: &[Ptr], facing: Ptr) -> Result<Vec<Px>, String> {
    if parts.is_empty() {
        return Err("no renderer shown".into());
    }
    let origin = position(rt, p).ok_or("monarch position")?;
    let px = overlay::snapshot(rt, parts, origin, SNAP_W, SNAP_H, SNAP_W / 2, SNAP_FEET)?;
    Ok(if overlay::mirrored(rt, facing) { mirror(&px, SNAP_W) } else { px })
}

/// The whole monarch, and the crown alone (to find the head), as snapshots.
unsafe fn snap_monarch(rt: &Runtime, p: Ptr) -> Result<(Vec<Px>, Option<Vec<Px>>), String> {
    let (parts, crown) = monarch_parts(rt, p);
    let Some(&facing) = parts.first() else { return Err("no steed or crown renderer shown".into()) };
    let all = snap_parts(rt, p, &parts, facing)?;
    let c = match crown {
        Some(c) => Some(snap_parts(rt, p, &[c], facing)?),
        None => None,
    };
    Ok((all, c))
}

unsafe fn portrait_key(rt: &Runtime, p: Ptr, dim: Dim) -> (i32, i32, Dim) {
    let model = crate::nplayer::model_of(rt, p).unwrap_or(-1);
    let steed = field_ptr(rt, p, "_steed").and_then(|s| rt.get_field::<i32>(s, "steedType")).unwrap_or(-1);
    (model, steed, dim)
}

unsafe fn free_portrait(rt: &Runtime, pt: &Portrait) {
    for row in pt.sprites {
        for h in row {
            let s = target(rt, h);
            overlay::free_sprite(rt, s);
            if h != 0 {
                (rt.api.il2cpp_gchandle_free)(h);
            }
        }
    }
}

unsafe fn build_portrait(rt: &Runtime, slot: u8, p: Ptr, dim: Dim) -> Result<Portrait, String> {
    let (img, crown) = snap_monarch(rt, p)?;
    let crown_box = crown.as_ref().and_then(|c| overlay::opaque_box(SNAP_W, SNAP_H, |x, y| c[((SNAP_H - 1 - y) * SNAP_W + x) as usize][3] as f32 / 255.0));
    let mut sprites = [[0usize; 2]; 2];
    let mut sizes = [(0, 0); 2];
    let mut head_bottom = [0; 2];
    let reach = drawing_reach(&img, SNAP_W);
    for (t, (cw, ch)) in [BIG, SMALL].into_iter().enumerate() {
        let r = match crown_box {
            // opaque_box is y-up: the crown's top row from the top is SNAP_H - (y + h).
            Some(b) => crown_crop(&img, SNAP_W, SNAP_H, (b[0], SNAP_H - (b[1] + b[3]), b[2]), cw, ch),
            None => head_crop(&img, SNAP_W, SNAP_H, cw, ch),
        }
        .ok_or("snapshot has no opaque pixel")?;
        let mut px = crop(&img, SNAP_W, r);
        apply_dim(&mut px, r[2], dim);
        let (right, left) = if NATIVE_FACES_RIGHT { (px.clone(), mirror(&px, r[2])) } else { (mirror(&px, r[2]), px.clone()) };
        for (f, pic) in [right, left].into_iter().enumerate() {
            let s = overlay::sprite_from_pixels(rt, &format!("kmp offscreen {slot} {t} {f}"), r[2], r[3], &pic)?;
            sprites[t][f] = (rt.api.il2cpp_gchandle_new)(s, false);
        }
        sizes[t] = (r[2], r[3]);
        head_bottom[t] = SNAP_H - 1 - (r[1] + r[3] - 1) - SNAP_FEET;
    }
    Ok(Portrait { slot, key: portrait_key(rt, p, dim), sprites, sizes, head_bottom, reach })
}

/// Portrait index for `slot`, (re)built when the skin, steed or dim changed. Failures are
/// retried at most once a second.
unsafe fn ensure_portrait(rt: &Runtime, slot: u8, p: Ptr, dim: Dim) -> Option<usize> {
    let key = portrait_key(rt, p, dim);
    {
        let v = lock(&PORTRAITS);
        if let Some(i) = v.iter().position(|x| x.slot == slot && x.key == key && x.sprites.iter().flatten().all(|h| overlay::alive(rt, target(rt, *h)))) {
            return Some(i);
        }
    }
    let now = crate::win::tick_ms();
    if lock(&MISS).iter().any(|m| m.0 == slot && now.saturating_sub(m.1) < 1000) {
        return None;
    }
    // Drop the old one: items showing it go first.
    let old: Vec<Portrait> = {
        let mut v = lock(&PORTRAITS);
        let (gone, keep): (Vec<Portrait>, Vec<Portrait>) = v.drain(..).partition(|x| x.slot == slot);
        *v = keep;
        gone
    };
    if !old.is_empty() {
        overlay::remove_all(rt, ID);
        for o in &old {
            free_portrait(rt, o);
        }
    }
    match build_portrait(rt, slot, p, dim) {
        Ok(pt) => {
            info!("offscreen: portrait for slot {slot}: model {} steed {} dim {}, big {:?} small {:?}, head {:?} px above the feet", pt.key.0, pt.key.1, dim.name(), pt.sizes[0], pt.sizes[1], pt.head_bottom);
            lock(&MISS).retain(|m| m.0 != slot);
            let mut v = lock(&PORTRAITS);
            v.push(pt);
            Some(v.len() - 1)
        }
        Err(e) => {
            let mut m = lock(&MISS);
            if !m.iter().any(|x| x.0 == slot && x.2 == e) {
                warn!("offscreen: portrait for slot {slot}: {e}");
            }
            m.retain(|x| x.0 != slot);
            m.push((slot, now, e));
            None
        }
    }
}

unsafe fn arrow_sprite(rt: &Runtime, len: i32, left: bool) -> Option<Ptr> {
    if let Some(h) = lock(&ARROWS).iter().find(|a| a.0 == len && a.1 == left).map(|a| a.2) {
        let s = target(rt, h);
        if overlay::alive(rt, s) {
            return Some(s);
        }
    }
    let (fill, line) = overlay::text_palette(rt);
    let to8 = |c: [f32; 4]| [(c[0] * 255.0).round() as u8, (c[1] * 255.0).round() as u8, (c[2] * 255.0).round() as u8, 255];
    let (w, h, cells) = arrow_cells(len, left);
    let px: Vec<Px> = cells.iter().map(|c| match c {
        2 => to8(fill),
        1 => to8(line),
        _ => [0; 4],
    }).collect();
    let s = overlay::sprite_from_pixels(rt, &format!("kmp offscreen arrow {len}"), w, h, &px).ok()?;
    let mut a = lock(&ARROWS);
    a.retain(|x| !(x.0 == len && x.1 == left));
    a.push((len, left, (rt.api.il2cpp_gchandle_new)(s, false)));
    Some(s)
}

unsafe fn hide(rt: &Runtime, why: String, remove: bool) {
    if remove {
        overlay::remove_all(rt, ID);
    } else {
        overlay::set_visible(rt, ID, false);
    }
    lock(&DRAWN).clear();
    lock(&SHOWN).clear();
    *lock(&HIDDEN_WHY) = Some(why);
}

/// The measured reach of `slot`'s last portrait, else [`DEFAULT_REACH`].
fn reach_of(slot: u8) -> f32 {
    lock(&PORTRAITS).iter().find(|p| p.slot == slot).map_or(DEFAULT_REACH, |p| p.reach + REACH_PAD)
}

/// Every frame while markers are shown: true when a shown monarch has come (back) on screen, so
/// the marker must go now rather than at the next 100 ms view tick.
unsafe fn shown_came_on_screen(rt: &Runtime) -> bool {
    let shown = lock(&SHOWN).clone();
    if shown.is_empty() {
        return false;
    }
    let Some(view) = overlay::world_view(rt) else { return true };
    let seen = crate::players::players().seen(rt);
    shown.iter().any(|slot| match seen.iter().find(|s| s.slot == *slot && !s.local) {
        Some(s) => match position(rt, s.monarch as Ptr) {
            Some(p) => off_screen(view.x, view.half_w, p[0], reach_of(*slot), true).is_none(),
            None => true,
        },
        None => true,
    })
}

unsafe fn view_tick(rt: &Runtime) {
    let c = cfg();
    if !c.enabled {
        return hide(rt, "disabled in kmp.toml [offscreen]".into(), true);
    }
    if let Some(why) = overlay::not_playable_reason(rt) {
        return hide(rt, why, false);
    }
    let seen = crate::players::players().seen(rt);
    let Some(me) = seen.iter().find(|s| s.local) else { return hide(rt, "no local monarch".into(), false) };
    let Some(local_x) = position(rt, me.monarch as Ptr).map(|p| p[0]) else { return hide(rt, "local monarch position unreadable".into(), false) };
    let others: Vec<(Other, Ptr, f32)> = seen.iter().filter(|s| !s.local).filter_map(|s| position(rt, s.monarch as Ptr).map(|p| (Other { slot: s.slot, x: p[0], reach: reach_of(s.slot) }, s.monarch as Ptr, p[1]))).collect();
    if others.is_empty() {
        return hide(rt, "no other player".into(), true);
    }
    let Some(view) = overlay::world_view(rt) else { return hide(rt, "world camera unreadable".into(), false) };
    let shown = lock(&SHOWN).clone();
    let groups = plan(view.x, view.half_w, local_x, &others.iter().map(|o| o.0).collect::<Vec<_>>(), &shown);
    *lock(&SHOWN) = groups.iter().flat_map(|g| g.slots.iter().copied()).collect();
    if groups.is_empty() {
        overlay::remove_all(rt, ID);
        lock(&DRAWN).clear();
        *lock(&HIDDEN_WHY) = Some("every player is on screen".into());
        return;
    }
    if !overlay::ready(rt) {
        *lock(&HIDDEN_WHY) = Some("overlay not ready".into());
        return;
    }
    let Some((_, screen_h)) = overlay::screen_px(rt) else { return };
    let px_per_unit = screen_h as f32 / (2.0 * view.half_h);
    // Every portrait first: a rebuild clears this mod's items, so none may be placed yet.
    for g in &groups {
        if let Some(o) = others.iter().find(|o| o.0.slot == g.slots[0]) {
            ensure_portrait(rt, g.slots[0], o.1, c.dim);
        }
    }
    let mut keep: Vec<String> = Vec::new();
    let mut drawn = Vec::new();
    for side in [Side::Left, Side::Right] {
        let gs: Vec<Group> = groups.iter().filter(|g| g.side == side).cloned().collect();
        if gs.is_empty() {
            continue;
        }
        // Portraits of each group's nearest member.
        let mut pics = Vec::new();
        for g in &gs {
            let (_, p, y) = *others.iter().find(|o| o.0.slot == g.slots[0]).expect("group member is an other");
            let t = g.tier.min(1);
            let face = if side == Side::Left { 0 } else { 1 }; // inward: right on the left edge
            let Some(i) = ensure_portrait(rt, g.slots[0], p, c.dim) else { continue };
            let v = lock(&PORTRAITS);
            let pt = &v[i];
            let feet = ((y - (view.y - view.half_h)) * px_per_unit).round() as i32;
            pics.push((g.clone(), pt.sprites[t][face], pt.sizes[t], feet + pt.head_bottom[t]));
        }
        if pics.is_empty() {
            continue;
        }
        let gl: Vec<Group> = pics.iter().map(|p| p.0.clone()).collect();
        let sizes: Vec<(i32, i32)> = pics.iter().map(|p| p.2).collect();
        // One bottom line per side: the nearest group's head line.
        let bottom = pics[0].3;
        let placed = layout_side(&gl, &sizes, bottom, screen_h, |g| hint_for(&c, g.dist));
        let anchor = side.anchor();
        for (k, (pic, pl)) in pics.iter().zip(placed).enumerate() {
            let key = format!("{}{k}", side.name());
            let sprite = target(rt, pic.1);
            overlay::icon(rt, ID, &format!("{key}.portrait"), sprite, anchor, pl.portrait.0, pl.portrait.1);
            keep.push(format!("{key}.portrait"));
            if let Some((x, y, t)) = &pl.count {
                overlay::text(rt, ID, &format!("{key}.count"), t, anchor, *x, *y);
                keep.push(format!("{key}.count"));
            }
            if let Some((x, y, t)) = &pl.dist {
                overlay::text(rt, ID, &format!("{key}.dist"), t, anchor, *x, *y);
                keep.push(format!("{key}.dist"));
            }
            if let Some((x, y, len)) = pl.arrow {
                if let Some(s) = arrow_sprite(rt, len, side == Side::Left) {
                    overlay::icon(rt, ID, &format!("{key}.arrow"), s, anchor, x, y);
                    keep.push(format!("{key}.arrow"));
                }
            }
            drawn.push((pic.0.clone(), pl));
        }
    }
    overlay::retain(rt, ID, &keep);
    overlay::set_visible(rt, ID, true);
    *lock(&DRAWN) = drawn;
    *lock(&HIDDEN_WHY) = None;
}

// ------------------------------------------------------------------ mod

pub struct OffscreenMod;

impl crate::mods::Mod for OffscreenMod {
    fn id(&self) -> &'static str {
        ID
    }
    /// Presentation only. Whether such mods count toward the join check (a player who turned it
    /// off cannot join a host who has it on) is Stephen's call, asked 2026-12-12; until he answers
    /// it counts. To exclude it, return false here: one line. A peer without it is safe either way
    /// (modnet drops and counts MOD_STATE / MOD_RELIABLE for a mod that is not on).
    fn in_handshake(&self) -> bool {
        true
    }
    fn deps(&self) -> &'static [crate::mods::Dep] {
        const D: [crate::mods::Dep; 1] = [crate::mods::Dep::on(crate::mods::MULTIPLAYER)];
        &D
    }
    unsafe fn on_load(&self, cx: &crate::mods::LoadCx) -> Result<crate::mods::Loaded, String> {
        *lock(&CFG) = Some(cx.cfg.offscreen);
        if !cx.cfg.offscreen.enabled {
            return Ok(crate::mods::Loaded::Off("disabled in kmp.toml [offscreen]".into()));
        }
        if !cx.layout_ok {
            return Ok(crate::mods::Loaded::Off("MethodInfo layout check failed".into()));
        }
        ON.store(true, Ordering::Release);
        Ok(crate::mods::Loaded::On)
    }
    unsafe fn on_tick(&self, rt: &Runtime) {
        let now = crate::win::tick_ms();
        let lv = LAST_VIEW_MS.load(Ordering::Relaxed);
        if now.saturating_sub(lv) >= 100 || shown_came_on_screen(rt) {
            LAST_VIEW_MS.store(now, Ordering::Relaxed);
            view_tick(rt);
        }
    }
    fn register_commands(&self) {
        crate::ctl::register(crate::ctl::Command { name: "markers", main_thread: true, handler: cmd_markers, help: "off-screen player markers: config, local monarch and camera, every other monarch (x, on/off screen), the groups drawn with their pixel positions, portraits, why hidden; set changes the runtime config; probe/dump read the monarch renderers and write snapshots" });
    }
}

fn group_json(g: &Group, p: &Placed) -> Json {
    Json::obj()
        .with("side", g.side.name())
        .with("tier", g.tier as i64)
        .with("slots", g.slots.iter().map(|s| Json::from(*s as i64)).collect::<Vec<_>>())
        .with("dist", (g.dist * 10.0).round() / 10.0)
        .with("portrait_xy", vec![Json::from(p.portrait.0), Json::from(p.portrait.1)])
        .with("count", p.count.as_ref().map(|c| c.2.clone()))
        .with("dist_text", p.dist.as_ref().map(|c| c.2.clone()))
        .with("arrow_len", p.arrow.map(|a| a.2))
}

fn cmd_markers(req: &Json) -> Json {
    let Some(s) = crate::shared() else { return Json::obj().with("ok", false).with("error", "runtime not up") };
    let rt = &s.rt;
    if let Some(set) = req.get("set") {
        let mut c = cfg();
        let mut bad = Vec::new();
        for (k, v) in [("enabled", set.get("enabled")), ("distance", set.get("distance")), ("dim", set.get("dim")), ("near", set.get("near"))] {
            let Some(v) = v else { continue };
            let val = match v {
                Json::Bool(b) => crate::config::Value::Bool(*b),
                Json::Num(n) => crate::config::Value::Float(*n),
                Json::Str(s) => crate::config::Value::Str(s.clone()),
                _ => {
                    bad.push(k);
                    continue;
                }
            };
            if !c.apply(&format!("offscreen.{k}"), &val) {
                bad.push(k);
            }
        }
        if !bad.is_empty() {
            return Json::obj().with("ok", false).with("code", "bad_args").with("error", format!("bad values for {bad:?}"));
        }
        *lock(&CFG) = Some(c);
        LAST_VIEW_MS.store(0, Ordering::Relaxed);
    }
    unsafe {
        let c = cfg();
        // One guard at a time: two `lock` temporaries in one statement would deadlock.
        let why = lock(&HIDDEN_WHY).clone();
        let mut j = Json::obj()
            .with("on", ON.load(Ordering::Acquire))
            .with("config", Json::obj().with("enabled", c.enabled).with("distance", c.distance.name()).with("dim", c.dim.name()).with("near", c.near as f64))
            .with("visible", why.is_none())
            .with("hidden_why", why);
        let view = overlay::world_view(rt);
        if let Some(v) = view {
            j.set("view", Json::obj().with("x", v.x).with("y", v.y).with("half_w", v.half_w).with("half_h", v.half_h));
        }
        let seen = crate::players::players().seen(rt);
        let shown = lock(&SHOWN).clone();
        j.set(
            "seen",
            seen.iter()
                .map(|p| {
                    let pos = position(rt, p.monarch as Ptr);
                    Json::obj()
                        .with("slot", p.slot as i64)
                        .with("local", p.local)
                        .with("x", pos.map(|q| q[0]))
                        .with("y", pos.map(|q| q[1]))
                        .with("model", crate::nplayer::model_of(rt, p.monarch as Ptr))
                        .with("off_screen", match (view, pos) {
                            (Some(v), Some(q)) if !p.local => off_screen(v.x, v.half_w, q[0], reach_of(p.slot), shown.contains(&p.slot)).map(|s| s.name()),
                            _ => None,
                        })
                })
                .collect::<Vec<_>>(),
        );
        j.set("drawn", lock(&DRAWN).iter().map(|(g, p)| group_json(g, p)).collect::<Vec<_>>());
        j.set(
            "portraits",
            lock(&PORTRAITS)
                .iter()
                .map(|p| Json::obj().with("slot", p.slot as i64).with("model", p.key.0).with("steed", p.key.1).with("dim", p.key.2.name()).with("big", format!("{}x{}", p.sizes[0].0, p.sizes[0].1)).with("small", format!("{}x{}", p.sizes[1].0, p.sizes[1].1)).with("head_bottom", vec![Json::from(p.head_bottom[0]), Json::from(p.head_bottom[1])]).with("reach", p.reach as f64))
                .collect::<Vec<_>>(),
        );
        j.set("misses", lock(&MISS).iter().map(|m| Json::obj().with("slot", m.0 as i64).with("error", m.2.clone())).collect::<Vec<_>>());
        if req.get("probe").is_some() || req.get("dump").is_some() {
            j.set("probe", probe(rt, &seen, req.bool("dump").unwrap_or(false)));
        }
        j.set("overlay", overlay::state_json(rt, Some(ID)));
        j
    }
}

// ------------------------------------------------------------------ probe (bring-up)

unsafe fn name_of(rt: &Runtime, o: Ptr) -> Option<String> {
    get_obj(rt, o, "get_name").and_then(|n| rt.read_string(n))
}

unsafe fn renderer_json(rt: &Runtime, r: Ptr) -> Json {
    let go = get_obj(rt, r, "get_gameObject");
    let mat = get_obj(rt, r, "get_sharedMaterial");
    let mut j = Json::obj()
        .with("go", go.and_then(|g| name_of(rt, g)))
        .with("active", go.and_then(|g| rt.unbox::<u8>(invoke_inst(rt, g, "get_activeInHierarchy", &mut []).ok()?)).map(|b| b != 0))
        .with("layer", go.and_then(|g| rt.unbox::<i32>(invoke_inst(rt, g, "get_layer", &mut []).ok()?)))
        .with("enabled", rt.unbox::<u8>(invoke_inst(rt, r, "get_enabled", &mut []).unwrap_or(std::ptr::null_mut())).map(|b| b != 0))
        .with("material", mat.and_then(|m| name_of(rt, m)))
        .with("shader", mat.and_then(|m| get_obj(rt, m, "get_shader")).and_then(|s| name_of(rt, s)))
        .with("flipX", rt.unbox::<u8>(invoke_inst(rt, r, "get_flipX", &mut []).unwrap_or(std::ptr::null_mut())).map(|b| b != 0))
        .with("sorting", format!("{:?}/{:?}", rt.unbox::<i32>(invoke_inst(rt, r, "get_sortingLayerID", &mut []).unwrap_or(std::ptr::null_mut())), rt.unbox::<i32>(invoke_inst(rt, r, "get_sortingOrder", &mut []).unwrap_or(std::ptr::null_mut()))))
        .with("color", rt.unbox::<[f32; 4]>(invoke_inst(rt, r, "get_color", &mut []).unwrap_or(std::ptr::null_mut())).map(|c| format!("{c:?}")));
    if let Some(t) = get_obj(rt, r, "get_transform") {
        j.set("pos", rt.unbox::<[f32; 3]>(invoke_inst(rt, t, "get_position", &mut []).unwrap_or(std::ptr::null_mut())).map(|p| format!("{p:?}")));
        j.set("scale", rt.unbox::<[f32; 3]>(invoke_inst(rt, t, "get_lossyScale", &mut []).unwrap_or(std::ptr::null_mut())).map(|p| format!("{p:?}")));
    }
    if let Some(sp) = get_obj(rt, r, "get_sprite") {
        j.set("sprite", overlay::sprite_json(rt, sp));
    }
    j
}

unsafe fn write_dump(name: &str, w: i32, h: i32, px: &[Px]) -> String {
    let dir = crate::log::home_dir().join("offscreen-probe");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(format!("{name}.rgba"));
    let mut b = format!("RGBA {w} {h}\n").into_bytes();
    for p in px {
        b.extend_from_slice(p);
    }
    match std::fs::write(&path, b) {
        Ok(()) => path.display().to_string(),
        Err(e) => format!("write failed: {e}"),
    }
}

unsafe fn probe(rt: &Runtime, seen: &[crate::players::SeenPlayer], dump: bool) -> Json {
    let mut j = Json::obj().with("overlay_ready", overlay::ready(rt));
    let amb = rt.class(crate::coop::ACS, "", "BaseSpriteFX").and_then(|k| rt.get_static_field::<i32>(k, "SPAmbientResponse"));
    j.set("ambient_id", amb);
    let mut list = Vec::new();
    for p in seen {
        let m = p.monarch as Ptr;
        let mut e = Json::obj().with("slot", p.slot as i64).with("local", p.local).with("model", crate::nplayer::model_of(rt, m));
        let (parts, _) = monarch_parts(rt, m);
        e.set("parts", parts.iter().map(|r| renderer_json(rt, *r)).collect::<Vec<_>>());
        if let Some(fx) = field_ptr(rt, m, "_riderFx") {
            let col = |n: &str| rt.unbox::<[f32; 4]>(invoke_inst(rt, fx, n, &mut []).unwrap_or(std::ptr::null_mut())).map(|c| format!("{c:?}"));
            e.set("rider_fx", Json::obj().with("a", col("get_recolorA")).with("b", col("get_recolorB")).with("c", col("get_recolorC")).with("ambient", rt.unbox::<f32>(invoke_inst(rt, fx, "get_ambientResponse", &mut []).unwrap_or(std::ptr::null_mut()))));
        }
        if dump {
            let tag = format!("slot{}", p.slot);
            if let Some(origin) = position(rt, m) {
                // Render path check: an empty draw cleared to opaque red reads back red.
                match overlay::snapshot_with(rt, &[], origin, 8, 8, 4, 2, 0, [1.0, 0.0, 0.0, 1.0]) {
                    Ok(px) => e.set("clear_check", format!("{:?}", px[0])),
                    Err(er) => e.set("clear_check", er),
                }
            }
            match snap_monarch(rt, m) {
                Ok((px, crown)) => {
                    e.set("snap_opaque", px.iter().filter(|p| p[3] == 255).count() as i64);
                    e.set("snap", write_dump(&format!("{tag}-snap"), SNAP_W, SNAP_H, &px));
                    if let Some(c) = crown {
                        e.set("crown_opaque", c.iter().filter(|p| p[3] == 255).count() as i64);
                    }
                }
                Err(er) => e.set("snap_error", er),
            }
        }
        list.push(e);
    }
    j.set("monarchs", list);
    j
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_keys() {
        use crate::config::Value;
        let mut c = OffscreenConfig::default();
        assert!(c.enabled && c.distance == Distance::Digits && c.dim == Dim::Palette);
        assert!(c.apply("offscreen.dim", &Value::Str("dither".into())));
        assert_eq!(c.dim, Dim::Dither);
        assert!(c.apply("offscreen.distance", &Value::Bool(false)));
        assert_eq!(c.distance, Distance::Off);
        assert!(c.apply("offscreen.distance", &Value::Str("arrow".into())));
        assert_eq!(c.distance, Distance::Arrow);
        assert!(c.apply("offscreen.near", &Value::Int(30)));
        assert_eq!(c.near, 30.0);
        assert!(!c.apply("offscreen.dim", &Value::Str("alpha".into())), "no transparency look");
        assert!(!c.apply("offscreen.size", &Value::Int(3)));
        assert!(c.apply("offscreen.enabled", &Value::Bool(false)));
        assert!(!c.enabled);
    }

    #[test]
    fn off_screen_has_hysteresis_at_the_edge() {
        // View x 0, half width 15, a point-sized monarch.
        assert_eq!(off_screen(0.0, 15.0, 10.0, 0.0, false), None);
        assert_eq!(off_screen(0.0, 15.0, 15.1, 0.0, false), None, "just past the edge: not yet");
        assert_eq!(off_screen(0.0, 15.0, 15.5, 0.0, false), None, "inside the hysteresis band: not yet");
        assert_eq!(off_screen(0.0, 15.0, 15.8, 0.0, false), Some(Side::Right));
        assert_eq!(off_screen(0.0, 15.0, 15.6, 0.0, true), Some(Side::Right), "stays while still well outside");
        assert_eq!(off_screen(0.0, 15.0, 15.45, 0.0, true), None, "goes a frame's movement before any pixel is back");
        assert_eq!(off_screen(0.0, 15.0, 14.9, 0.0, true), None, "never shown while on screen");
        assert_eq!(off_screen(0.0, 15.0, -40.0, 0.0, false), Some(Side::Left));
    }

    #[test]
    fn no_marker_while_any_part_is_on_screen_whatever_came_before() {
        // Stephen 2026-12-12: walk a monarch across both edges in 1/64-unit steps, shown or not.
        for reach in [0.0f32, 0.72, 0.875, 1.5] {
            for i in -400..=400 {
                let x = 15.0 + reach + i as f32 / 64.0;
                for was in [false, true] {
                    // Visible, or so near the edge that one late frame could bring a pixel in.
                    let visible = x - reach < 15.0 + 0.37;
                    if visible {
                        assert_eq!(off_screen(0.0, 15.0, x, reach, was), None, "x {x} reach {reach} was {was}");
                        assert_eq!(off_screen(0.0, 15.0, -x, reach, was), None, "x {} reach {reach} was {was}", -x);
                    }
                }
            }
        }
    }

    #[test]
    fn a_monarch_whose_drawing_still_reaches_into_view_has_no_marker() {
        // Centre 1 unit past the edge, but the horse reaches 1 unit back: its tail is on screen.
        assert_eq!(off_screen(0.0, 15.0, 16.0, 1.0, false), None);
        assert_eq!(off_screen(0.0, 15.0, -16.0, 1.0, false), None);
        assert_eq!(off_screen(0.0, 15.0, 16.8, 1.0, false), Some(Side::Right));
        assert_eq!(off_screen(0.0, 15.0, 16.6, 1.0, true), Some(Side::Right), "hysteresis stays outside the screen");
        assert_eq!(off_screen(0.0, 15.0, 16.4, 1.0, true), None, "within a frame's movement of the edge: gone");
        assert_eq!(off_screen(0.0, 15.0, 15.9, 1.0, true), None, "the tail is on screen: no marker");
        let o = |slot, x| Other { slot, x, reach: 1.0 };
        assert!(plan(0.0, 15.0, 0.0, &[o(1, 16.0)], &[]).is_empty());
        assert_eq!(plan(0.0, 15.0, 0.0, &[o(1, 16.8)], &[]).len(), 1);
    }

    #[test]
    fn reach_is_the_farther_opaque_column_from_the_feet() {
        // 8 wide, feet on column 4: opaque at columns 1 and 5 -> 3 px left, 2 px right.
        let mut px = vec![Z; 16];
        px[1] = A;
        px[8 + 5] = B;
        assert_eq!(drawing_reach(&px, 8), 3.0 / 32.0);
        px[8 + 7] = B;
        assert_eq!(drawing_reach(&px, 8), 4.0 / 32.0);
        assert_eq!(drawing_reach(&[Z; 16], 8), DEFAULT_REACH);
    }

    #[test]
    fn plan_sorts_by_distance_merges_close_players_and_caps_tiers() {
        let o = |slot, x| Other { slot, x, reach: 0.0 };
        // Local monarch at 0, view 0 +- 15.
        let others = [o(1, 30.0), o(2, 33.0), o(3, 60.0), o(4, -20.0), o(5, 5.0), o(6, 120.0), o(7, 200.0)];
        let g = plan(0.0, 15.0, 0.0, &others, &[]);
        let left: Vec<_> = g.iter().filter(|g| g.side == Side::Left).collect();
        let right: Vec<_> = g.iter().filter(|g| g.side == Side::Right).collect();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].slots, vec![4]);
        assert_eq!(left[0].tier, 0);
        assert_eq!(right.len(), 3);
        assert_eq!(right[0].slots, vec![1, 2], "30 and 33 merge");
        assert_eq!(right[0].dist, 30.0);
        assert_eq!(right[1].slots, vec![3]);
        assert_eq!(right[1].tier, 1);
        assert_eq!(right[2].slots, vec![6, 7], "past the last tier everyone joins it");
        assert!(g.iter().all(|g| !g.slots.contains(&5)), "on screen: no marker");
        assert!(plan(0.0, 15.0, 0.0, &[o(1, 3.0), o(2, -9.0)], &[]).is_empty(), "everyone in view: nothing");
    }

    #[test]
    fn distance_hint_is_digits_or_arrow_never_both_and_hidden_when_near() {
        let mut c = OffscreenConfig::default();
        assert_eq!(hint_for(&c, 10.0), None);
        assert_eq!(hint_for(&c, 41.0), Some(Hint::Digits("40".into())));
        assert_eq!(hint_for(&c, 123.0), Some(Hint::Digits("120".into())));
        c.distance = Distance::Arrow;
        assert_eq!(hint_for(&c, 24.0), Some(Hint::Arrow(2)));
        assert_eq!(hint_for(&c, 64.0), Some(Hint::Arrow(6)));
        assert_eq!(hint_for(&c, 5000.0), Some(Hint::Arrow(16)));
        c.distance = Distance::Off;
        assert_eq!(hint_for(&c, 500.0), None);
        assert_eq!(distance_text(99999.0), "9999");
    }

    #[test]
    fn arrow_points_out_with_a_closed_outline() {
        let (w, h, c) = arrow_cells(4, true);
        assert_eq!((w, h), (8, 5));
        // Tip (fill) on the left at row 2, x 1; the right end is the shaft.
        assert_eq!(c[(2 * w + 1) as usize], 2);
        assert_eq!(c[(1 * w + 2) as usize], 2);
        assert_eq!(c[(2 * w + 6) as usize], 2);
        for (i, v) in c.iter().enumerate() {
            let (x, y) = (i as i32 % w, i as i32 / w);
            if *v == 2 {
                assert!(x > 0 && y > 0 && x < w - 1 && y < h - 1, "fill on the border");
            }
        }
        let (_, _, r) = arrow_cells(4, false);
        assert_eq!(r[(2 * w + (w - 2)) as usize], 2, "mirrored for the right edge");
        assert!(c.iter().all(|v| *v <= 2));
    }

    const A: Px = [200, 180, 40, 255];
    const B: Px = [120, 40, 40, 255];
    const D: Px = [30, 20, 20, 255];
    const Z: Px = [0, 0, 0, 0];

    #[test]
    fn palette_darken_only_uses_the_pictures_own_colours() {
        let mut px = vec![A, B, D, Z, A, D];
        palette_darken(&mut px);
        assert_eq!(px, vec![B, D, D, Z, B, D]);
        let pal = palette_of(&[A, B, D]);
        assert!(px.iter().filter(|p| p[3] == 255).all(|p| pal.contains(p)));
        assert!(px.iter().all(|p| p[3] == 0 || p[3] == 255));
    }

    #[test]
    fn dither_covers_every_other_pixel_with_the_darkest_colour() {
        // 3x2: A A A / A Z A
        let mut px = vec![A, A, A, A, Z, D];
        dither(&mut px, 3);
        assert_eq!(px, vec![A, D, A, D, Z, D]);
    }

    #[test]
    fn head_crop_takes_the_top_rows_around_the_head() {
        // 10x8, a 2-wide head at x 6..7 from row 1, a wider body below.
        let w = 10;
        let mut px = vec![Z; 80];
        for y in 1..3 {
            for x in 6..8 {
                px[(y * w + x) as usize] = A;
            }
        }
        for y in 3..8 {
            for x in 2..10 {
                px[(y * w + x) as usize] = B;
            }
        }
        let r = head_crop(&px, 10, 8, 4, 4).unwrap();
        assert_eq!(r, [5, 1, 4, 4], "4 wide centred on the head, from its top row");
        let c = crop(&px, 10, r);
        assert_eq!(c.len(), 16);
        assert_eq!(c[1], A);
        let small = head_crop(&px, 10, 8, 2, 2).unwrap();
        assert_eq!(small, [6, 1, 2, 2]);
        assert_eq!(head_crop(&[Z; 4], 2, 2, 2, 2), None);
        assert_eq!(mirror(&[A, B, D, Z], 2), vec![B, A, Z, D]);
    }

    #[test]
    fn crown_crop_hangs_from_the_crown() {
        // 12x10: crown 2 wide at x 4..5 row 2, head below it, a horse head higher up at x 10.
        let w = 12;
        let mut px = vec![Z; 120];
        px[(0 * w + 10) as usize] = B;
        for x in 4..6 {
            px[(2 * w + x) as usize] = A;
        }
        for y in 3..10 {
            for x in 3..7 {
                px[(y * w + x) as usize] = D;
            }
        }
        let r = crown_crop(&px, 12, 10, (4, 2, 2), 4, 5).unwrap();
        assert_eq!(r, [3, 2, 4, 5], "from the crown down, the horse head above is not used");
        let r = crown_crop(&px, 12, 10, (4, 2, 2), 2, 2).unwrap();
        assert_eq!(r, [4, 2, 2, 2]);
    }

    #[test]
    fn side_layout_steps_inward_in_whole_pixels() {
        let g = |tier: usize, slots: Vec<u8>, dist: f32| Group { side: Side::Left, tier, slots, dist };
        let groups = [g(0, vec![1, 2], 30.0), g(1, vec![3], 60.0)];
        let c = OffscreenConfig::default();
        let p = layout_side(&groups, &[(14, 14), (9, 9)], 40, 180, |g| hint_for(&c, g.dist));
        assert_eq!(p[0].portrait, (MARGIN, 40));
        assert_eq!(p[0].count, Some((MARGIN, 40 + 14 + 1, "2".to_string())));
        assert_eq!(p[0].dist, Some((MARGIN, 40 - overlay::GLYPH_H - 1, "30".to_string())));
        assert_eq!(p[1].portrait, (MARGIN + 14 + GAP, 40));
        assert_eq!(p[1].count, None);
        assert!(p.iter().all(|p| p.arrow.is_none()));
        // Clamped onto the screen.
        let p = layout_side(&groups[..1], &[(14, 14)], -50, 180, |_| None);
        assert_eq!(p[0].portrait.1, overlay::GLYPH_H + 2);
    }
}
