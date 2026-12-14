//! The draft screen, drawn with the game's own interface (docs/design/ART.md "Draft screen").
//!
//! It is a twin of the game's `Interface Overlay Canvas`, the pixel-perfect canvas that shows the
//! day banner and the notification popup at a whole number of screen pixels per unit: same scale,
//! same sorting. Our own, because the game switches its canvas off as soon as it has nothing to
//! say, which would blank a draft in the middle of a choice (seen live). While it is off its
//! `CanvasScaler` has put the canvas back to scale 1, so the scale is worked out from the scaler's
//! own settings ([`scaler_scale`]) and never read from the canvas. A card is
//! the popup's own nine-slice panel sprite, the game's `KingdomMenu` pixel font at the two sizes
//! the popup uses, and one of the game's own unit sprites as the Banner's picture, one sprite
//! texel per canvas unit. Nothing is shipped, smoothed, faded or scaled, and every position is a
//! whole canvas unit. The chosen card stands four units higher than the others.

use crate::coop::{invoke_inst, lock, singleton};
use crate::il2cpp::{Ptr, Runtime};
use crate::json::Json;
use kmp_coinfall::card::Banner;
use std::ffi::c_void;
use std::sync::Mutex;

const UI: &str = "UnityEngine.UI.dll";
const UIM: &str = "UnityEngine.UIModule.dll";
const CORE: &str = "UnityEngine.CoreModule.dll";

/// How far the chosen card or word stands above the row.
const NUDGE: i32 = 4;
const CARD_H: i32 = 130;
/// An action's panel: the panel sprite's own borders (10 + 8) around one line of text.
const ACTION_H: i32 = 24;
const GAP: i32 = 4;
/// The room for a card's picture: the tallest one on the row, between these. A steed taller than
/// that (or wider than the card) is shown by the crown instead, never scaled.
const ICON_H: i32 = 34;
const ICON_MAX_H: i32 = 46;
/// Coins that fill while the pay key is held on a choice.
pub const HOLD_COINS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tint {
    /// The popup's own text colour.
    Plain,
    /// `InterfaceOverlay.textGlow`, the game's gold text.
    Gold,
    /// Copper and gem tiers: the coin's brass and the gem's red.
    Copper,
    Gem,
    /// A choice that cannot be afforded.
    Dim,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CardView {
    pub name: String,
    pub text: String,
    pub foot: String,
    /// A line of its own above the foot (the crew's votes); empty = none.
    pub votes: String,
    pub tint: Tint,
    pub banner: Option<Banner>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub title: String,
    pub title_tint: Tint,
    pub cards: Vec<CardView>,
    /// Words under the cards: (text, can be chosen).
    pub actions: Vec<(String, bool)>,
}

/// Handles (GC) of what is built.
struct Built {
    view: View,
    root: usize,
    /// (RectTransform, resting x, resting y, width) of each card, then each action.
    spots: Vec<(usize, i32, i32, i32)>,
    coins: Vec<usize>,
    coin_row: usize,
    sel: usize,
    held: usize,
    scale: Scale,
}

static B: Mutex<Option<Built>> = Mutex::new(None);
static ERR: Mutex<Option<String>> = Mutex::new(None);
/// Banner pictures, cut to their pixels: (banner, sprite handle, w, h).
static ICONS: Mutex<Vec<(Option<Banner>, usize, i32, i32)>> = Mutex::new(Vec::new());
/// The game's coin, (sprite handle, w, h).
static COIN: Mutex<Option<(usize, i32, i32)>> = Mutex::new(None);

unsafe fn hold(rt: &Runtime, o: Ptr) -> usize {
    (rt.api.il2cpp_gchandle_new)(o, false)
}
unsafe fn get(rt: &Runtime, h: usize) -> Ptr {
    if h == 0 {
        std::ptr::null_mut()
    } else {
        (rt.api.il2cpp_gchandle_get_target)(h)
    }
}
unsafe fn free(rt: &Runtime, h: usize) {
    if h != 0 {
        (rt.api.il2cpp_gchandle_free)(h);
    }
}
unsafe fn obj(rt: &Runtime, o: Ptr, m: &str) -> Result<Ptr, String> {
    invoke_inst(rt, o, m, &mut [])?.as_mut().map(|p| p as Ptr).ok_or(format!("{m} is null"))
}
unsafe fn val<T: Copy>(rt: &Runtime, o: Ptr, m: &str) -> Option<T> {
    invoke_inst(rt, o, m, &mut []).ok().and_then(|b| rt.unbox::<T>(b))
}
unsafe fn set<T>(rt: &Runtime, o: Ptr, m: &str, mut v: T) -> Result<(), String> {
    invoke_inst(rt, o, m, &mut [&mut v as *mut T as *mut c_void]).map(|_| ())
}

pub unsafe fn overlay_object(rt: &Runtime) -> Result<Ptr, String> {
    let m = singleton(rt, "Managers").ok_or("no Managers")?;
    let g = rt.get_field::<Ptr>(m, "game").filter(|p| !p.is_null()).ok_or("no Game")?;
    obj(rt, g, "get_interfaceOverlay")
}

/// The dawn banner (the day's number) is on screen: the draft comes after it.
pub unsafe fn day_banner_up(rt: &Runtime) -> bool {
    let Ok(io) = overlay_object(rt) else { return false };
    rt.get_field::<Ptr>(io, "dayCounterPanel").filter(|p| !p.is_null()).and_then(|p| val::<f32>(rt, p, "get_alpha")).is_some_and(|a| a > 0.0)
}

/// The scale a `CanvasScaler` gives its canvas on a `screen` this big. `mode` 0 = constant, 1 =
/// with the screen size; `fit` 0 = `matching` between width and height, 1 = expand, 2 = shrink.
fn scaler_scale(mode: i32, factor: f32, reference: [f32; 2], fit: i32, matching: f32, screen: (i32, i32)) -> f32 {
    if mode != 1 || reference[0] <= 0.0 || reference[1] <= 0.0 {
        return factor;
    }
    let (w, h) = (screen.0 as f32 / reference[0], screen.1 as f32 / reference[1]);
    match fit {
        1 => w.min(h),
        2 => w.max(h),
        _ => (w.log2() * (1.0 - matching) + h.log2() * matching).exp2(),
    }
}

/// Our canvas: a whole number of screen pixels per unit (one size for every pixel, also where the
/// game's own scale is a fraction), and its size in units.
fn whole_canvas(scale: f32, screen: (i32, i32)) -> (i32, (i32, i32)) {
    let s = ((scale + 0.01).floor() as i32).max(1);
    (s, (screen.0 / s, screen.1 / s))
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Scale {
    /// Screen pixels per canvas unit.
    px: i32,
    units: (i32, i32),
    /// The scaler's reference pixels per unit (the panel's nine-slice borders use it).
    reference: f32,
    game: f32,
}

unsafe fn scale(rt: &Runtime, overlay: Ptr) -> Result<Scale, String> {
    let side = |m| rt.call_static(CORE, "UnityEngine", "Screen", m, &mut []).ok().and_then(|b| rt.unbox::<i32>(b)).filter(|x| *x > 0).ok_or("screen size");
    let screen = (side("get_width")?, side("get_height")?);
    let sc = crate::nplayer::component(rt, obj(rt, overlay, "get_gameObject")?, UI, "UnityEngine.UI", "CanvasScaler", false)?;
    let game = scaler_scale(
        val(rt, sc, "get_uiScaleMode").ok_or("scaler mode")?,
        val(rt, sc, "get_scaleFactor").ok_or("scaler factor")?,
        val(rt, sc, "get_referenceResolution").ok_or("scaler resolution")?,
        val(rt, sc, "get_screenMatchMode").ok_or("scaler fit")?,
        val(rt, sc, "get_matchWidthOrHeight").ok_or("scaler matching")?,
        screen,
    );
    let (px, units) = whole_canvas(game, screen);
    Ok(Scale { px, units, reference: val(rt, sc, "get_referencePixelsPerUnit").ok_or("scaler reference")?, game })
}

/// What the game's own popup is drawn with.
struct Kit {
    /// The game's Canvas component, whose sorting ours copies.
    source: Ptr,
    layer: i32,
    scale: Scale,
    canvas: (i32, i32),
    panel: Ptr,
    ppu_mult: f32,
    font: Ptr,
    big: i32,
    small: i32,
    plain: [f32; 4],
    gold: [f32; 4],
}

unsafe fn kit(rt: &Runtime) -> Result<Kit, String> {
    let io = overlay_object(rt)?;
    let popup = rt.get_field::<Ptr>(io, "notificationPopup").filter(|p| !p.is_null()).ok_or("no NotificationPopup")?;
    let t1 = rt.get_field::<Ptr>(popup, "Text1").filter(|p| !p.is_null()).ok_or("popup Text1")?;
    let t2 = rt.get_field::<Ptr>(popup, "Text2").filter(|p| !p.is_null()).ok_or("popup Text2")?;
    let go = obj(rt, popup, "get_gameObject")?;
    let img = crate::nplayer::component(rt, go, UI, "UnityEngine.UI", "Image", false)?;
    let scale = scale(rt, io)?;
    let source = crate::nplayer::component(rt, obj(rt, io, "get_gameObject")?, UIM, "UnityEngine", "Canvas", false)?;
    Ok(Kit {
        source,
        layer: val::<i32>(rt, go, "get_layer").unwrap_or(5),
        scale,
        canvas: scale.units,
        panel: obj(rt, img, "get_sprite")?,
        ppu_mult: val::<f32>(rt, img, "get_pixelsPerUnitMultiplier").unwrap_or(1.0),
        font: obj(rt, t1, "get_font")?,
        big: val::<i32>(rt, t1, "get_fontSize").unwrap_or(14),
        small: val::<i32>(rt, t2, "get_fontSize").unwrap_or(8),
        plain: val::<[f32; 4]>(rt, t2, "get_color").unwrap_or([1.0; 4]),
        gold: crate::overlay::text_palette(rt).0,
    })
}

impl Kit {
    fn color(&self, t: Tint) -> [f32; 4] {
        let rgb = |r: u8, g: u8, b: u8| [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0];
        match t {
            Tint::Plain => self.plain,
            Tint::Gold => self.gold,
            // The game's own sprite colours: coin_spin_0, gem_spin_0's commonest step, and the
            // lightest iron of the warhorse barding (STYLE-BIBLE §3).
            Tint::Copper => rgb(0xcb, 0xa2, 0x4c),
            Tint::Gem => rgb(0xf9, 0x5e, 0x39),
            Tint::Dim => rgb(0x74, 0x7f, 0x8c),
        }
    }
}

/// A new object of one UI component under `parent`, its top-left corner `x`, `y` units right of
/// and below the parent's.
#[allow(clippy::too_many_arguments)]
unsafe fn node(rt: &Runtime, k: &Kit, name: &str, parent: Ptr, class: Option<&str>, x: i32, y: i32, w: i32, h: i32) -> Result<(Ptr, Ptr, Ptr), String> {
    let gk = rt.class(CORE, "UnityEngine", "GameObject").ok_or("GameObject")?;
    let ctor = rt.methods_named(gk, ".ctor", 1).into_iter().find(|m| rt.param_type_name(*m, 0) == "System.String").ok_or("GameObject(string)")?;
    let go = (rt.api.il2cpp_object_new)(gk);
    rt.invoke(ctor, go, &mut [rt.new_string(name)])?;
    let add = rt.methods_named(gk, "AddComponent", 1).into_iter().find(|m| !(rt.api.il2cpp_method_is_generic)(*m)).ok_or("AddComponent(Type)")?;
    let (img, ns, cls) = match class {
        Some(c) => (UI, "UnityEngine.UI", c),
        None => (CORE, "UnityEngine", "RectTransform"),
    };
    let ck = rt.class(img, ns, cls).ok_or(format!("{cls} class"))?;
    let comp = rt.invoke(add, go, &mut [rt.type_object(ck).ok_or("type")?])?;
    if comp.is_null() {
        return Err(format!("AddComponent({cls}) returned null"));
    }
    set(rt, go, "set_layer", k.layer)?;
    let tr = obj(rt, go, "get_transform")?;
    let mut keep = 0u8;
    invoke_inst(rt, tr, "SetParent", &mut [parent, &mut keep as *mut u8 as *mut c_void])?;
    let a = [0.0f32, 1.0];
    set(rt, tr, "set_anchorMin", a)?;
    set(rt, tr, "set_anchorMax", a)?;
    set(rt, tr, "set_pivot", [0.0f32, 1.0])?;
    set(rt, tr, "set_sizeDelta", [w as f32, h as f32])?;
    set(rt, tr, "set_anchoredPosition", [x as f32, -y as f32])?;
    Ok((go, tr, comp))
}

/// A screen-space canvas with the game overlay's settings. Returns its transform. The setter for
/// `pixelPerfect` is stripped from this build; everything on it sits at whole units from the
/// screen's corner instead, which at a whole scale is the same grid.
unsafe fn twin_canvas(rt: &Runtime, k: &Kit) -> Result<Ptr, String> {
    let gk = rt.class(CORE, "UnityEngine", "GameObject").ok_or("GameObject")?;
    let ctor = rt.methods_named(gk, ".ctor", 1).into_iter().find(|m| rt.param_type_name(*m, 0) == "System.String").ok_or("GameObject(string)")?;
    let go = (rt.api.il2cpp_object_new)(gk);
    rt.invoke(ctor, go, &mut [rt.new_string("kmp coinfall canvas")])?;
    let made = || -> Result<Ptr, String> {
        let add = rt.methods_named(gk, "AddComponent", 1).into_iter().find(|m| !(rt.api.il2cpp_method_is_generic)(*m)).ok_or("AddComponent(Type)")?;
        let ck = rt.class(UIM, "UnityEngine", "Canvas").ok_or("Canvas class")?;
        let c = rt.invoke(add, go, &mut [rt.type_object(ck).ok_or("type")?])?;
        if c.is_null() {
            return Err("AddComponent(Canvas) returned null".into());
        }
        set(rt, go, "set_layer", k.layer)?;
        set(rt, c, "set_renderMode", 0i32)?; // ScreenSpaceOverlay, as the game's
        set(rt, c, "set_scaleFactor", k.scale.px as f32)?;
        set(rt, c, "set_referencePixelsPerUnit", k.scale.reference)?;
        set(rt, c, "set_sortingOrder", val::<i32>(rt, k.source, "get_sortingOrder").unwrap_or(0))?;
        obj(rt, go, "get_transform")
    };
    made().inspect_err(|_| crate::overlay::destroy(rt, go))
}

#[allow(clippy::too_many_arguments)]
unsafe fn image(rt: &Runtime, k: &Kit, name: &str, parent: Ptr, sprite: Ptr, sliced: bool, x: i32, y: i32, w: i32, h: i32) -> Result<(Ptr, Ptr), String> {
    let (go, tr, im) = node(rt, k, name, parent, Some("Image"), x, y, w, h)?;
    invoke_inst(rt, im, "set_sprite", &mut [sprite])?;
    if sliced {
        set(rt, im, "set_type", 1i32)?;
        set(rt, im, "set_pixelsPerUnitMultiplier", k.ppu_mult)?;
    }
    set(rt, im, "set_raycastTarget", 0u8)?;
    Ok((go, tr))
}

/// Text in the popup's font, centred, wrapped to `w`. Returns the height it needs.
#[allow(clippy::too_many_arguments)]
unsafe fn text(rt: &Runtime, k: &Kit, name: &str, parent: Ptr, s: &str, size: i32, tint: Tint, x: i32, y: i32, w: i32, h: i32) -> Result<i32, String> {
    let (_, _, t) = node(rt, k, name, parent, Some("Text"), x, y, w, h)?;
    invoke_inst(rt, t, "set_font", &mut [k.font])?;
    set(rt, t, "set_fontSize", size)?;
    set(rt, t, "set_supportRichText", 0u8)?;
    set(rt, t, "set_alignment", 1i32)?; // UpperCenter
    set(rt, t, "set_horizontalOverflow", 0i32)?; // Wrap
    set(rt, t, "set_verticalOverflow", 1i32)?; // Overflow
    set(rt, t, "set_color", k.color(tint))?;
    set(rt, t, "set_raycastTarget", 0u8)?;
    invoke_inst(rt, t, "set_text", &mut [rt.new_string(s)])?;
    Ok(val::<f32>(rt, t, "get_preferredHeight").map(|h| h.ceil() as i32).unwrap_or(size + 1))
}

unsafe fn icon(rt: &Runtime, b: Option<Banner>) -> Option<(Ptr, i32, i32)> {
    if let Some(e) = lock(&ICONS).iter().find(|e| e.0 == b) {
        let s = get(rt, e.1);
        if crate::overlay::alive(rt, s) {
            return Some((s, e.2, e.3));
        }
    }
    let crop = |s: Ptr| crate::overlay::crop_to_pixels(rt, s, 0).ok().map(|(c, b)| (c, b[2], b[3]));
    let idle = |tag: &str| crate::counter::idle_icon(rt, tag).and_then(|(c, _)| crate::overlay::sprite_px(rt, c).map(|(w, h)| (c, w, h)));
    let (s, w, h) = match b {
        Some(Banner::Yew) => crop(crate::counter::prefab_sprite(rt, "Archer")?)?,
        Some(Banner::Sheaf) => crop(crate::counter::prefab_sprite(rt, "Farmer")?)?,
        Some(Banner::Bastion) => crop(crate::counter::prefab_sprite(rt, "Worker")?)?,
        Some(Banner::Camp) => crop(crate::counter::prefab_sprite(rt, "Beggar")?)?,
        Some(Banner::Bounty) => idle("Knight")?,
        // The monarch's own steed as it stands; draft-rule writs show the game's crown.
        Some(Banner::Saddle) => {
            let me = crate::debug::local_monarch(rt)?;
            let steed = crate::debug::field_ptr(rt, me, "_steed")?;
            crop(crate::counter::renderer_sprite(rt, obj(rt, steed, "get_gameObject").ok()?)?)?
        }
        None => crop(crate::counter::sprite_named(rt, "crown_loading_0")?)?,
        // Kin (the crew writs): the game's crown counter, the one that shows more than one crown.
        Some(Banner::Kin) => crop(crate::counter::sprite_named(rt, "crowns_1").or_else(|| crate::counter::sprite_named(rt, "crown_loading_0"))?)?,
    };
    let mut v = lock(&ICONS);
    v.retain(|e| e.0 != b);
    v.push((b, hold(rt, s), w, h));
    Some((s, w, h))
}

/// The game's coin sprite, from its own coin object.
unsafe fn coin(rt: &Runtime) -> Option<(Ptr, i32, i32)> {
    if let Some(c) = *lock(&COIN) {
        let s = get(rt, c.0);
        if crate::overlay::alive(rt, s) {
            return Some((s, c.1, c.2));
        }
    }
    let s = crate::counter::sprite_named(rt, "coin_spin_0")?;
    let (c, b) = crate::overlay::crop_to_pixels(rt, s, 0).ok()?;
    *lock(&COIN) = Some((hold(rt, c), b[2], b[3]));
    Some((c, b[2], b[3]))
}

/// Card width for `n` cards on a canvas `cw` units wide: the popup's proportions, narrower when
/// the row is long. Always even, so centring stays on whole units.
pub fn card_width(n: usize, cw: i32) -> i32 {
    let room = (cw - 16 - GAP * (n as i32 - 1)) / (n as i32).max(1);
    room.min(116) & !1
}

unsafe fn build(rt: &Runtime, v: &View) -> Result<Built, String> {
    let k = kit(rt)?;
    let canvas = twin_canvas(rt, &k)?;
    let rh = hold(rt, obj(rt, canvas, "get_gameObject")?);
    let mut b = Built { view: v.clone(), root: rh, spots: Vec::new(), coins: Vec::new(), coin_row: 0, sel: usize::MAX, held: 0, scale: k.scale };
    // On any error the half-built tree goes.
    let filled = node(rt, &k, "draft", canvas, None, k.canvas.0 / 2, k.canvas.1 / 2, 2, 2).and_then(|(_, root, _)| fill(rt, &k, v, root, &mut b));
    if let Err(e) = filled {
        drop_built(rt, b);
        return Err(e);
    }
    Ok(b)
}

unsafe fn fill(rt: &Runtime, k: &Kit, v: &View, root: Ptr, b: &mut Built) -> Result<(), String> {
    let n = v.cards.len();
    let w = card_width(n, k.canvas.0);
    let row = n as i32 * w + (n as i32 - 1) * GAP;
    // The row's top: a third of the way down the upper half, clear of the riders below.
    let top = -k.canvas.1 / 2 + 28;
    text(rt, k, "title", root, &v.title, k.big, v.title_tint, -k.canvas.0 / 2, top - 21, k.canvas.0, 18)?;
    let fits = |i: &(Ptr, i32, i32)| i.1 <= w - 16 && i.2 <= ICON_MAX_H;
    let icons: Vec<_> = v.cards.iter().map(|c| icon(rt, c.banner).filter(fits).or_else(|| icon(rt, None))).collect();
    // One height for the whole row, so the names stay on one line and no picture reaches into them.
    let icon_h = icons.iter().flatten().map(|i| i.2).max().unwrap_or(0).max(ICON_H);
    for (i, c) in v.cards.iter().enumerate() {
        let x = -row / 2 + i as i32 * (w + GAP);
        let (_, tr, _) = node(rt, k, &format!("card {i}"), root, None, x, top, w, CARD_H)?;
        b.spots.push((hold(rt, tr), x, top, w));
        image(rt, k, "panel", tr, k.panel, true, 0, 0, w, CARD_H)?;
        let mut y = 8;
        if let Some((s, iw, ih)) = icons[i] {
            image(rt, k, "banner", tr, s, false, (w - iw) / 2, y + icon_h - ih, iw, ih)?;
            y += icon_h + 3;
        }
        y += text(rt, k, "name", tr, &c.name, k.small, c.tint, 8, y, w - 16, 10)? + 3;
        text(rt, k, "text", tr, &c.text, k.small, Tint::Plain, 8, y, w - 16, 40)?;
        if !c.votes.is_empty() {
            text(rt, k, "votes", tr, &c.votes, k.small, Tint::Gold, 8, CARD_H - 28, w - 16, 10)?;
        }
        text(rt, k, "foot", tr, &c.foot, k.small, Tint::Dim, 8, CARD_H - 18, w - 16, 10)?;
    }
    let y = top + CARD_H + GAP;
    let m = v.actions.len() as i32;
    let aw = ((row - (m - 1) * GAP) / m.max(1)).min(116) & !1;
    for (i, (s, on)) in v.actions.iter().enumerate() {
        let x = -(aw * m + (m - 1) * GAP) / 2 + i as i32 * (aw + GAP);
        let (_, tr, _) = node(rt, k, &format!("action {i}"), root, None, x, y, aw, ACTION_H)?;
        b.spots.push((hold(rt, tr), x, y, aw));
        image(rt, k, "panel", tr, k.panel, true, 0, 0, aw, ACTION_H)?;
        text(rt, k, "label", tr, s, k.small, if *on { Tint::Gold } else { Tint::Dim }, 0, 8, aw, 10)?;
    }
    if let Some((s, cw, ch)) = coin(rt) {
        let step = cw + 2;
        let (go, tr, _) = node(rt, k, "coins", root, None, 0, 0, step * HOLD_COINS as i32, ch)?;
        b.coin_row = hold(rt, tr);
        for i in 0..HOLD_COINS {
            let (g, _) = image(rt, k, "coin", tr, s, false, i as i32 * step, 0, cw, ch)?;
            set(rt, g, "SetActive", 0u8)?;
            b.coins.push(hold(rt, g));
        }
        let _ = go;
    }
    Ok(())
}

unsafe fn drop_built(rt: &Runtime, b: Built) {
    crate::overlay::destroy(rt, get(rt, b.root));
    for h in b.spots.iter().map(|s| s.0).chain(b.coins).chain([b.root, b.coin_row]) {
        free(rt, h);
    }
}

/// Shows `view` with choice `sel` raised and `held` coins of the hold filled. Builds only when
/// the content changed, moves only what moved. Returns false when the game's interface is not
/// there to draw on (the draft must then not hold the monarch).
pub unsafe fn show(rt: &Runtime, view: &View, sel: usize, held: usize) -> bool {
    let mut g = lock(&B);
    let now = overlay_object(rt).and_then(|o| scale(rt, o)).ok();
    let fresh = g.as_ref().is_some_and(|b| b.view == *view && Some(b.scale) == now && crate::overlay::alive(rt, get(rt, b.root)));
    if !fresh {
        if let Some(b) = g.take() {
            drop_built(rt, b);
        }
        match build(rt, view) {
            Ok(b) => {
                *g = Some(b);
                *lock(&ERR) = None;
            }
            Err(e) => {
                let mut l = lock(&ERR);
                if l.as_deref() != Some(e.as_str()) {
                    warn!("coinfall: the draft screen cannot be drawn: {e}");
                }
                *l = Some(e);
                return false;
            }
        }
    }
    let Some(b) = g.as_mut() else { return false };
    if b.sel != sel {
        for (i, (h, x, y, w)) in b.spots.iter().enumerate() {
            if i != sel && i != b.sel && b.sel != usize::MAX {
                continue;
            }
            let up = if i == sel { NUDGE } else { 0 };
            let _ = set(rt, get(rt, *h), "set_anchoredPosition", [*x as f32, (up - y) as f32]);
            if i == sel && b.coin_row != 0 {
                // The coins fill under the raised choice.
                let row = get(rt, b.coin_row);
                let cw = val::<[f32; 4]>(rt, row, "get_rect").map(|r| r[2] as i32).unwrap_or(0);
                let below = if i < b.view.cards.len() { CARD_H - 10 } else { ACTION_H - NUDGE };
                let _ = set(rt, row, "set_anchoredPosition", [(x + (w - cw) / 2) as f32, -(y + below) as f32]);
            }
        }
        b.sel = sel;
    }
    if b.held != held {
        for (i, c) in b.coins.iter().enumerate() {
            let _ = set(rt, get(rt, *c), "SetActive", (i < held) as u8);
        }
        b.held = held;
    }
    true
}

pub unsafe fn hide(rt: &Runtime) {
    if let Some(b) = lock(&B).take() {
        drop_built(rt, b);
    }
}

// ------------------------------------------------------------------ the badge

/// What the badge of a minimized draft says: screens waiting, and the reopen key/button.
#[derive(Clone, Debug, PartialEq)]
pub struct Badge {
    pub count: usize,
    pub controls: String,
}

/// The corner's margin, in canvas units.
const BADGE_MARGIN: i32 = 4;
/// The tallest picture the badge takes: the crown if it is this small, else the coin.
const BADGE_ICON_MAX_H: i32 = 14;

struct BuiltBadge {
    badge: Badge,
    root: usize,
    scale: Scale,
    size: (i32, i32),
    icon: &'static str,
}

static BADGE: Mutex<Option<BuiltBadge>> = Mutex::new(None);
static BADGE_ERR: Mutex<Option<String>> = Mutex::new(None);

/// One line of the popup's small font, from its left edge. Returns its width in whole units.
#[allow(clippy::too_many_arguments)]
unsafe fn label(rt: &Runtime, k: &Kit, name: &str, parent: Ptr, s: &str, tint: Tint, x: i32, y: i32) -> Result<i32, String> {
    let (_, tr, t) = node(rt, k, name, parent, Some("Text"), x, y, 200, 10)?;
    invoke_inst(rt, t, "set_font", &mut [k.font])?;
    set(rt, t, "set_fontSize", k.small)?;
    set(rt, t, "set_supportRichText", 0u8)?;
    set(rt, t, "set_alignment", 0i32)?; // UpperLeft
    set(rt, t, "set_horizontalOverflow", 1i32)?; // Overflow
    set(rt, t, "set_verticalOverflow", 1i32)?;
    set(rt, t, "set_color", k.color(tint))?;
    set(rt, t, "set_raycastTarget", 0u8)?;
    invoke_inst(rt, t, "set_text", &mut [rt.new_string(s)])?;
    let w = val::<f32>(rt, t, "get_preferredWidth").map(|w| w.ceil() as i32).unwrap_or(6 * s.len() as i32);
    set(rt, tr, "set_sizeDelta", [w as f32, 10.0])?;
    Ok(w)
}

/// The badge's content from its left edge: the picture, the number, the controls. Returns the
/// panel's size.
unsafe fn badge_fill(rt: &Runtime, k: &Kit, b: &Badge, root: Ptr, panel: Ptr, pic: Option<(Ptr, i32, i32)>) -> Result<(i32, i32), String> {
    let h = pic.map_or(ACTION_H, |p| (p.2 + 14).max(ACTION_H));
    let ty = (h - 10) / 2 + 1;
    let mut x = 9;
    if let Some((s, iw, ih)) = pic {
        image(rt, k, "picture", root, s, false, x, (h - ih) / 2, iw, ih)?;
        x += iw + 3;
    }
    x += label(rt, k, "count", root, &b.count.to_string(), Tint::Plain, x, ty)?;
    if !b.controls.is_empty() {
        x += 4;
        x += label(rt, k, "controls", root, &b.controls, Tint::Gold, x, ty)?;
    }
    let w = x + 9;
    set(rt, panel, "set_sizeDelta", [w as f32, h as f32])?;
    Ok((w, h))
}

unsafe fn badge_build(rt: &Runtime, b: &Badge) -> Result<BuiltBadge, String> {
    let k = kit(rt)?;
    let canvas = twin_canvas(rt, &k)?;
    let root_h = hold(rt, obj(rt, canvas, "get_gameObject")?);
    // The crown of the game's loading screen when it is small enough, else its coin.
    let crown = icon(rt, None).filter(|i| i.2 <= BADGE_ICON_MAX_H);
    let (pic, name) = match crown {
        Some(c) => (Some(c), "crown_loading_0"),
        None => (coin(rt), "coin_spin_0"),
    };
    let made = node(rt, &k, "draft badge", canvas, None, BADGE_MARGIN, BADGE_MARGIN, 2, 2).and_then(|(_, root, _)| {
        // The panel first, so it is drawn under the rest; sized once the text is measured.
        let (_, panel) = image(rt, &k, "panel", root, k.panel, true, 0, 0, ACTION_H, ACTION_H)?;
        badge_fill(rt, &k, b, root, panel, pic)
    });
    match made {
        Ok(size) => Ok(BuiltBadge { badge: b.clone(), root: root_h, scale: k.scale, size, icon: name }),
        Err(e) => {
            crate::overlay::destroy(rt, get(rt, root_h));
            free(rt, root_h);
            Err(e)
        }
    }
}

unsafe fn badge_drop(rt: &Runtime, b: BuiltBadge) {
    crate::overlay::destroy(rt, get(rt, b.root));
    free(rt, b.root);
}

/// Shows the badge of a minimized draft in the top-left corner, or takes it away (None). Built
/// again only when what it says or the scale changed.
pub unsafe fn badge(rt: &Runtime, want: Option<&Badge>) {
    let mut g = lock(&BADGE);
    let Some(want) = want else {
        if let Some(b) = g.take() {
            badge_drop(rt, b);
        }
        return;
    };
    let now = overlay_object(rt).and_then(|o| scale(rt, o)).ok();
    if g.as_ref().is_some_and(|b| b.badge == *want && Some(b.scale) == now && crate::overlay::alive(rt, get(rt, b.root))) {
        return;
    }
    if let Some(b) = g.take() {
        badge_drop(rt, b);
    }
    match badge_build(rt, want) {
        Ok(b) => {
            *g = Some(b);
            *lock(&BADGE_ERR) = None;
        }
        Err(e) => {
            let mut l = lock(&BADGE_ERR);
            if l.as_deref() != Some(e.as_str()) {
                warn!("coinfall: the draft badge cannot be drawn: {e}");
            }
            *l = Some(e);
        }
    }
}

pub fn badge_json() -> Json {
    let g = lock(&BADGE);
    Json::obj()
        .with("shown", g.is_some())
        .with("count", g.as_ref().map(|b| b.badge.count))
        .with("controls", g.as_ref().map(|b| b.badge.controls.clone()))
        .with("picture", g.as_ref().map(|b| b.icon))
        .with("rect", g.as_ref().map(|b| Json::from(vec![Json::from(BADGE_MARGIN), Json::from(BADGE_MARGIN), Json::from(b.size.0), Json::from(b.size.1)])))
        .with("error", lock(&BADGE_ERR).clone())
}

pub fn state_json() -> Json {
    let g = lock(&B);
    Json::obj()
        .with("shown", g.is_some())
        .with("error", lock(&ERR).clone())
        .with("selected", g.as_ref().map(|b| b.sel))
        .with("canvas", g.as_ref().map(|b| Json::from(vec![Json::from(b.scale.units.0), Json::from(b.scale.units.1)])))
        .with("scale", g.as_ref().map(|b| Json::obj().with("px", b.scale.px).with("game", b.scale.game as f64).with("reference", b.scale.reference as f64)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The scale comes from the scaler's settings, so a canvas the game has switched off (its
    /// scale reads 1 then) does not shrink the cards; and it is a whole number on every screen.
    #[test]
    fn the_scale_follows_the_games_scaler() {
        let r = [480.0, 270.0];
        assert_eq!(scaler_scale(1, 1.0, r, 0, 0.0, (960, 540)), 2.0);
        assert_eq!(scaler_scale(1, 1.0, r, 1, 0.0, (1920, 1200)), 4.0);
        assert!((scaler_scale(1, 1.0, r, 2, 0.0, (1920, 1200)) - 4.4444).abs() < 1e-3);
        assert!((scaler_scale(1, 1.0, r, 0, 0.5, (1920, 1080)) - 4.0).abs() < 1e-4);
        assert_eq!(scaler_scale(0, 3.0, r, 0, 0.0, (960, 540)), 3.0);
        assert_eq!(whole_canvas(2.0, (960, 540)), (2, (480, 270)));
        assert_eq!(whole_canvas(5.3333, (2560, 1440)), (5, (512, 288)));
        assert_eq!(whole_canvas(3.9999, (1920, 1080)), (4, (480, 270)));
        assert_eq!(whole_canvas(0.4, (320, 180)).0, 1);
    }

    #[test]
    fn rows_fit_the_canvas_on_whole_units() {
        for cw in [480, 640, 683, 426] {
            for n in 1..=5 {
                let w = card_width(n, cw);
                assert!(w % 2 == 0 && w > 60, "{n} cards on {cw}: {w}");
                assert!(n as i32 * w + (n as i32 - 1) * GAP <= cw - 16);
            }
        }
        assert_eq!(card_width(3, 480), 116);
    }
}
