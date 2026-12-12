//! Mod interface, resolver and the static mod list (docs/design/ECOSYSTEM.md 2.1, R4).
//!
//! Every code mod is compiled in and implements [`Mod`]. At init the core resolves the list by
//! declared dependencies (a pure step with clear errors), then calls `on_load` in that order; a mod
//! whose required dependency is not loaded is skipped, and `[mods]` in kmp.toml turns a mod off by
//! id (default: every mod on). `on_tick` runs on the main thread every pumped frame, in load order.
//!
//! The first mods are the existing code, registered without moving files (that is R5):
//! `multiplayer` (coop.rs, nplayer.rs, steam_session.rs), `coop-rules` (rules.rs) and `riders`
//! (riders.rs).

use crate::config::Config;
use crate::il2cpp::Runtime;
use crate::json::Json;
use std::sync::Mutex;

pub const MULTIPLAYER: &str = "multiplayer";
pub const COOP_RULES: &str = "coop-rules";
pub const RIDERS: &str = "riders";

/// A dependency on another mod by id. A required one that is not loaded skips the mod.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dep {
    pub id: &'static str,
    pub optional: bool,
}

impl Dep {
    pub const fn on(id: &'static str) -> Dep {
        Dep { id, optional: false }
    }
    pub const fn optional(id: &'static str) -> Dep {
        Dep { id, optional: true }
    }
}

/// What `on_load` sees.
pub struct LoadCx<'a> {
    pub rt: &'a Runtime,
    pub cfg: &'a Config,
    /// Layout check passed and every required contract entry resolved.
    pub mp: bool,
    /// Isolated launch (rig test profile or second copy).
    pub test: bool,
    pub layout_ok: bool,
    pub missing_required: &'a [String],
}

/// A successful `on_load`: the mod runs, or it chose to stay off (a gate, not a failure).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Loaded {
    On,
    Off(String),
}

pub trait Mod: Sync {
    fn id(&self) -> &'static str;
    fn version(&self) -> &'static str {
        crate::VERSION
    }
    fn deps(&self) -> &'static [Dep] {
        &[]
    }
    /// Main thread, after il2cpp is up and before game code runs. `Err` = failed (logged by the mod).
    unsafe fn on_load(&self, cx: &LoadCx) -> Result<Loaded, String>;
    /// Main thread, every pumped frame, only while the mod is on.
    unsafe fn on_tick(&self, _rt: &Runtime) {}
    /// The mod's ctl commands (`ctl::register`), called once after a successful load.
    fn register_commands(&self) {}
}

// ------------------------------------------------------------------ resolver (pure)

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResolveError {
    DuplicateId(String),
    /// (mod, the required dependency nobody provides)
    UnknownDep(String, String),
    /// The ids on the cycle, in order.
    Cycle(Vec<String>),
}

impl std::fmt::Display for ResolveError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            ResolveError::DuplicateId(id) => write!(f, "two mods have the id '{id}'"),
            ResolveError::UnknownDep(m, d) => write!(f, "mod '{m}' needs '{d}', which is not in the mod list"),
            ResolveError::Cycle(ids) => write!(f, "dependency cycle: {}", ids.join(" -> ")),
        }
    }
}

/// One mod as the resolver sees it.
#[derive(Clone, Debug)]
pub struct Spec {
    pub id: &'static str,
    pub deps: Vec<Dep>,
}

/// Load order (indices into `specs`): every mod after the mods it depends on (required or
/// optional, when present); otherwise the list order is kept.
pub fn resolve(specs: &[Spec]) -> Result<Vec<usize>, ResolveError> {
    for (i, s) in specs.iter().enumerate() {
        if specs[..i].iter().any(|o| o.id == s.id) {
            return Err(ResolveError::DuplicateId(s.id.into()));
        }
    }
    let idx = |id: &str| specs.iter().position(|s| s.id == id);
    let mut edges: Vec<Vec<usize>> = Vec::with_capacity(specs.len());
    for s in specs {
        let mut e = Vec::new();
        for d in &s.deps {
            match idx(d.id) {
                Some(j) => e.push(j),
                None if d.optional => {}
                None => return Err(ResolveError::UnknownDep(s.id.into(), d.id.into())),
            }
        }
        edges.push(e);
    }
    // Depth-first, in list order; a grey node met again is a cycle.
    #[derive(Clone, Copy, PartialEq)]
    enum Mark {
        White,
        Grey,
        Black,
    }
    fn visit(i: usize, edges: &[Vec<usize>], marks: &mut [Mark], stack: &mut Vec<usize>, out: &mut Vec<usize>, specs: &[Spec]) -> Result<(), ResolveError> {
        match marks[i] {
            Mark::Black => return Ok(()),
            Mark::Grey => {
                let from = stack.iter().position(|&s| s == i).unwrap_or(0);
                let mut ids: Vec<String> = stack[from..].iter().map(|&s| specs[s].id.to_string()).collect();
                ids.push(specs[i].id.into());
                return Err(ResolveError::Cycle(ids));
            }
            Mark::White => {}
        }
        marks[i] = Mark::Grey;
        stack.push(i);
        for &j in &edges[i] {
            visit(j, edges, marks, stack, out, specs)?;
        }
        stack.pop();
        marks[i] = Mark::Black;
        out.push(i);
        Ok(())
    }
    let mut marks = vec![Mark::White; specs.len()];
    let mut out = Vec::with_capacity(specs.len());
    for i in 0..specs.len() {
        visit(i, &edges, &mut marks, &mut Vec::new(), &mut out, specs)?;
    }
    Ok(out)
}

/// Why a mod in load order does not get `on_load`: disabled in kmp.toml, or a required
/// dependency that is not on. `loaded(id)` answers for mods earlier in the order.
pub fn skip_reason(spec: &Spec, enabled: bool, loaded: impl Fn(&str) -> Option<String>) -> Option<String> {
    if !enabled {
        return Some("disabled in kmp.toml [mods]".into());
    }
    for d in spec.deps.iter().filter(|d| !d.optional) {
        if let Some(state) = loaded(d.id) {
            return Some(format!("needs {} ({state})", d.id));
        }
    }
    None
}

// ------------------------------------------------------------------ runtime

/// The static mod list. Order here is only the tie-break; dependencies decide.
pub fn list() -> &'static [&'static dyn Mod] {
    static LIST: [&dyn Mod; 3] = [&crate::coop::MultiplayerMod, &crate::rules::CoopRulesMod, &crate::riders::RidersMod];
    &LIST
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    On,
    Off(String),
    Failed(String),
    Disabled,
    Skipped(String),
}

impl State {
    pub fn label(&self) -> &'static str {
        match self {
            State::On => "on",
            State::Off(_) => "off",
            State::Failed(_) => "failed",
            State::Disabled => "disabled",
            State::Skipped(_) => "skipped",
        }
    }
    fn detail(&self) -> Option<&str> {
        match self {
            State::Off(s) | State::Failed(s) | State::Skipped(s) => Some(s),
            _ => None,
        }
    }
}

struct Entry {
    m: &'static dyn Mod,
    state: State,
}

/// Mods in load order with their state (filled by [`load_all`]).
static LOADED: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
static RESOLVE_ERROR: Mutex<Option<String>> = Mutex::new(None);

fn specs_of(mods: &[&'static dyn Mod]) -> Vec<Spec> {
    mods.iter().map(|m| Spec { id: m.id(), deps: m.deps().to_vec() }).collect()
}

/// "Resolve, then `on_load` in order." A resolve error loads nothing (and is logged).
pub unsafe fn load_all(cx: &LoadCx) {
    let mods = list();
    let specs = specs_of(mods);
    for id in cx.cfg.mods.keys() {
        if !specs.iter().any(|s| s.id == id) {
            warn!("kmp.toml [mods]: unknown mod id '{id}' (known: {})", specs.iter().map(|s| s.id).collect::<Vec<_>>().join(", "));
        }
    }
    let order = match resolve(&specs) {
        Ok(o) => o,
        Err(e) => {
            error!("mods: cannot resolve the mod list: {e}; no mod loaded");
            *RESOLVE_ERROR.lock().unwrap_or_else(|p| p.into_inner()) = Some(e.to_string());
            return;
        }
    };
    info!("mods: load order {}", order.iter().map(|&i| specs[i].id).collect::<Vec<_>>().join(", "));
    for i in order {
        let m = mods[i];
        let state = {
            let done = LOADED.lock().unwrap_or_else(|p| p.into_inner());
            let loaded = |id: &str| match done.iter().find(|e| e.m.id() == id) {
                Some(e) if e.state == State::On => None,
                Some(e) => Some(e.state.label().to_string()),
                None => Some("not loaded".into()),
            };
            skip_reason(&specs[i], cx.cfg.mod_enabled(m.id()), loaded)
        };
        let state = match state {
            Some(r) if !cx.cfg.mod_enabled(m.id()) => {
                info!("mods: {} {} {r}", m.id(), m.version());
                State::Disabled
            }
            Some(r) => {
                info!("mods: {} {} skipped: {r}", m.id(), m.version());
                State::Skipped(r)
            }
            None => {
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| m.on_load(cx))).unwrap_or_else(|_| Err("panicked in on_load".into()));
                match r {
                    Ok(Loaded::On) => {
                        m.register_commands();
                        info!("mods: {} {} on ({} hook targets)", m.id(), m.version(), crate::detour::chain::links_of(m.id()));
                        State::On
                    }
                    Ok(Loaded::Off(why)) => {
                        info!("mods: {} {} off: {why}", m.id(), m.version());
                        State::Off(why)
                    }
                    Err(e) => {
                        info!("mods: {} {} failed: {e}", m.id(), m.version());
                        State::Failed(e)
                    }
                }
            }
        };
        LOADED.lock().unwrap_or_else(|p| p.into_inner()).push(Entry { m, state });
    }
}

pub fn is_on(id: &str) -> bool {
    LOADED.lock().unwrap_or_else(|p| p.into_inner()).iter().any(|e| e.m.id() == id && e.state == State::On)
}

/// Main thread, every pumped frame: `on_tick` of each mod that is on, in load order.
pub unsafe fn tick(rt: &Runtime) {
    let on: Vec<&'static dyn Mod> = LOADED.lock().unwrap_or_else(|p| p.into_inner()).iter().filter(|e| e.state == State::On).map(|e| e.m).collect();
    for m in on {
        m.on_tick(rt);
    }
}

// ------------------------------------------------------------------ ctl

pub fn register_commands() {
    crate::ctl::register(crate::ctl::Command { name: "mods", main_thread: false, handler: cmd_mods, help: "mod list in load order: id, version, state (on/off/failed/disabled/skipped), detail, deps, hook targets per mod; total and shared hook targets" });
}

fn cmd_mods(_: &Json) -> Json {
    let list: Vec<Json> = LOADED
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .map(|e| {
            Json::obj()
                .with("id", e.m.id())
                .with("version", e.m.version())
                .with("state", e.state.label())
                .with("detail", e.state.detail().map(String::from))
                .with("deps", e.m.deps().iter().map(|d| Json::obj().with("id", d.id).with("optional", d.optional)).collect::<Vec<_>>())
                .with("hooks", crate::detour::chain::links_of(e.m.id()))
        })
        .collect();
    let chains = crate::detour::chain::snapshot();
    Json::obj()
        .with("mods", list)
        .with("resolve_error", RESOLVE_ERROR.lock().unwrap_or_else(|p| p.into_inner()).clone())
        .with("hook_targets", chains.len())
        .with("shared_targets", crate::detour::chain::shared_targets())
        .with("players", crate::players::players().count())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(id: &'static str, deps: &[Dep]) -> Spec {
        Spec { id, deps: deps.to_vec() }
    }
    fn ids(specs: &[Spec], order: &[usize]) -> Vec<&'static str> {
        order.iter().map(|&i| specs[i].id).collect()
    }

    #[test]
    fn the_static_list_resolves_with_multiplayer_first() {
        let specs = specs_of(list());
        let order = resolve(&specs).expect("static mod list");
        assert_eq!(ids(&specs, &order), [MULTIPLAYER, COOP_RULES, RIDERS]);
        for s in &specs[1..] {
            assert!(s.deps.contains(&Dep::on(MULTIPLAYER)), "{} must need multiplayer", s.id);
        }
    }

    #[test]
    fn dependencies_come_first_and_list_order_breaks_ties() {
        // Fixture: counter -> overlay; director optional on players-ui (absent); coinfall -> director.
        let specs = [
            spec("coinfall", &[Dep::on("director")]),
            spec("counter", &[Dep::on("overlay")]),
            spec("director", &[Dep::optional("multiplayer"), Dep::optional("players-ui")]),
            spec("overlay", &[]),
            spec("multiplayer", &[]),
        ];
        let order = resolve(&specs).unwrap();
        assert_eq!(ids(&specs, &order), ["multiplayer", "director", "coinfall", "overlay", "counter"]);
        // Stable: the same input always gives the same order.
        assert_eq!(resolve(&specs).unwrap(), order);
    }

    #[test]
    fn errors_name_the_problem() {
        let dup = [spec("a", &[]), spec("a", &[])];
        assert_eq!(resolve(&dup), Err(ResolveError::DuplicateId("a".into())));
        let unknown = [spec("counter", &[Dep::on("overlay")])];
        let e = resolve(&unknown).unwrap_err();
        assert_eq!(e, ResolveError::UnknownDep("counter".into(), "overlay".into()));
        assert_eq!(e.to_string(), "mod 'counter' needs 'overlay', which is not in the mod list");
        let cycle = [spec("x", &[]), spec("a", &[Dep::on("b")]), spec("b", &[Dep::on("c")]), spec("c", &[Dep::optional("a")])];
        let e = resolve(&cycle).unwrap_err();
        assert_eq!(e, ResolveError::Cycle(vec!["a".into(), "b".into(), "c".into(), "a".into()]));
        assert_eq!(e.to_string(), "dependency cycle: a -> b -> c -> a");
    }

    #[test]
    fn skip_reasons_for_disabled_mods_and_missing_deps() {
        let rules = spec(COOP_RULES, &[Dep::on(MULTIPLAYER)]);
        let on = |_: &str| None;
        assert_eq!(skip_reason(&rules, true, on), None);
        assert_eq!(skip_reason(&rules, false, on).as_deref(), Some("disabled in kmp.toml [mods]"));
        let mp_off = |id: &str| (id == MULTIPLAYER).then(|| "off".to_string());
        assert_eq!(skip_reason(&rules, true, mp_off).as_deref(), Some("needs multiplayer (off)"));
        let opt = spec("director", &[Dep::optional(MULTIPLAYER)]);
        assert_eq!(skip_reason(&opt, true, mp_off), None, "an optional dependency never skips");
    }

    #[test]
    fn kmp_toml_turns_mods_off_by_id() {
        let c = Config::from_text("[mods]\nriders = false\n");
        let specs = specs_of(list());
        let enabled: Vec<bool> = specs.iter().map(|s| c.mod_enabled(s.id)).collect();
        assert_eq!(enabled, [true, true, false]);
        let c = Config::from_text("[mods]\nmultiplayer = false\n");
        let mp_disabled = |id: &str| (id == MULTIPLAYER && !c.mod_enabled(id)).then(|| "disabled".to_string());
        assert_eq!(skip_reason(&specs[1], c.mod_enabled(COOP_RULES), mp_disabled).as_deref(), Some("needs multiplayer (disabled)"));
    }
}
