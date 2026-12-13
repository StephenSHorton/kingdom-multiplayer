//! `kmp.toml` next to the logs folder (`<home>/kmp.toml`). A tiny TOML subset parser:
//! `key = value` lines, `[section]` headers (keys become `section.key`), `#` comments,
//! values: bool, integer, float, "string", and one-line arrays of strings.

use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    List(Vec<String>),
    /// A one-line array of integers (pack `src/` specs: canvas, pivot, key ticks).
    Ints(Vec<i64>),
}

#[derive(Debug, Clone)]
pub struct Config {
    /// Master switch: false = pure version.dll proxy, no hooks at all.
    pub enabled: bool,
    /// Mute the game's audio (AudioListener) on the first engine tick. For test rigs.
    pub mute_audio: bool,
    /// Install the M1 proof tick hooks (engine Update methods) and log counters once a second.
    pub tick_hooks: bool,
    /// Which `Class.Method` Update methods to hook for the tick proof.
    pub tick_methods: Vec<String>,
    /// Log rotation threshold in KiB.
    pub log_max_kb: i64,
    /// Control channel port on 127.0.0.1 (0 = off). Env `KMP_CTL_PORT` overrides.
    pub ctl_port: i64,
    /// Install the co-op hooks (transport seam, N-player, rules, Steam lobby flow). Always on with
    /// a test profile. On by default: they pass through until the player hosts or joins; the one
    /// effect before that is the modded game protocol version (vanilla players cannot pair with us).
    pub coop_hooks: bool,
    /// Player cap for a kmp host (the host counts). The game itself still accepts one client.
    pub max_players: i64,
    /// Two game copies per PC (docs/design/TWO-COPIES-PER-PC.md): 127.0.0.1 port where the first
    /// copy listens for a second copy while it hosts or is joined, and where a second copy
    /// (launcher, env `KMP_SECOND_COPY=1`) joins. 0 = off.
    pub local_port: i64,
    /// M6 `[rules]` / `[difficulty]` (rules.rs).
    pub rules: crate::rules::RulesConfig,
    /// `[counter]` (counter.rs): villager counter on or off.
    pub counter: crate::counter::CounterConfig,
    /// `[offscreen]` (offscreen.rs): off-screen player markers on or off, distance hint, dim look.
    pub offscreen: crate::offscreen::OffscreenConfig,
    /// `[director]` (director.rs): the threat director's settings (the mod itself is `[mods] director`).
    pub director: crate::director::Settings,
    /// `[coinfall]` (coinfall/): the draft mode's settings (the mod itself is `[mods] coinfall`).
    pub coinfall: crate::coinfall::Settings,
    /// `[mods]`: `<mod id> = true|false` per mod (ECOSYSTEM R4). A mod not listed is on.
    pub mods: BTreeMap<String, bool>,
    /// `[packs]`: `<pack folder> = false` turns an installed content pack off (the mod manager
    /// writes it). A pack not listed is on.
    pub packs: BTreeMap<String, bool>,
    pub warnings: Vec<String>,
}

/// Default player cap (host included), set from the soak (docs/SOAK.md, 2026-12-11): the
/// host held 12 players (the hard limit, `nplayer::MAX_PLAYERS`) at +32% frame time; 8 is the
/// conservative default, below the hard limit, with gameplay proven live up to 6 instances.
pub const DEFAULT_MAX_PLAYERS: i64 = 8;

/// Default `local_port` (127.0.0.1 only: no firewall prompt, nothing reachable from outside).
pub const DEFAULT_LOCAL_PORT: i64 = 47390;

pub const DEFAULT_TEXT: &str = "# kingdom-multiplayer config (kmp.toml)\n\
# enabled = false turns the mod into a plain version.dll proxy.\n\
enabled = true\n\
# Mute game audio from the first engine tick (used by the test rig).\n\
mute_audio = false\n\
# Log a once-per-second counter from engine Update hooks (loader self-test).\n\
tick_hooks = false\n\
tick_methods = [\"SteamManager.Update\", \"Game.Update\", \"Menu.Update\"]\n\
log_max_kb = 4096\n\
# Localhost control channel (127.0.0.1 only; 0 = off). Env KMP_CTL_PORT overrides.\n\
ctl_port = 0\n\
# Co-op hooks (host/join through the game's online co-op menu). false = game runs vanilla.\n\
coop_hooks = true\n\
# Player cap for a host, host included (soak: docs/SOAK.md). Hard limit 12.\n\
max_players = 8\n\
# A second game copy on this PC (\"Start second copy.bat\") joins this one on 127.0.0.1:local_port\n\
# while it hosts or is joined. 0 = off. Both copies read the same value.\n\
local_port = 47390\n";

impl Default for Config {
    fn default() -> Self {
        Config {
            enabled: true,
            mute_audio: false,
            tick_hooks: false,
            tick_methods: vec!["SteamManager.Update".into(), "Game.Update".into(), "Menu.Update".into()],
            log_max_kb: 4096,
            ctl_port: 0,
            coop_hooks: true,
            max_players: DEFAULT_MAX_PLAYERS,
            local_port: DEFAULT_LOCAL_PORT,
            rules: crate::rules::RulesConfig::default(),
            counter: crate::counter::CounterConfig::default(),
            offscreen: crate::offscreen::OffscreenConfig::default(),
            director: crate::director::Settings::default(),
            coinfall: crate::coinfall::Settings::default(),
            mods: BTreeMap::new(),
            packs: BTreeMap::new(),
            warnings: Vec::new(),
        }
    }
}

/// A `kmp.toml` as a player's editor may have saved it: a UTF-8 byte order mark is dropped, and bytes
/// that are not UTF-8 (an ANSI save with an accent in a comment) do not lose the whole file.
fn file_text(b: &[u8]) -> String {
    String::from_utf8_lossy(b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(b)).into_owned()
}

pub fn parse(text: &str) -> (BTreeMap<String, Value>, Vec<String>) {
    let mut map = BTreeMap::new();
    let mut errs = Vec::new();
    let mut section = String::new();
    for (n, raw) in text.lines().enumerate() {
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            if let Some(name) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                section = name.trim().to_string();
            } else {
                errs.push(format!("line {}: bad section header", n + 1));
            }
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            errs.push(format!("line {}: expected key = value", n + 1));
            continue;
        };
        let key = if section.is_empty() { k.trim().to_string() } else { format!("{section}.{}", k.trim()) };
        match parse_value(v.trim()) {
            Some(val) => {
                map.insert(key, val);
            }
            None => errs.push(format!("line {}: bad value for {key}", n + 1)),
        }
    }
    (map, errs)
}

fn strip_comment(s: &str) -> &str {
    let mut in_str = false;
    for (i, c) in s.char_indices() {
        match c {
            '"' => in_str = !in_str,
            '#' if !in_str => return &s[..i],
            _ => {}
        }
    }
    s
}

fn parse_value(v: &str) -> Option<Value> {
    if v == "true" {
        return Some(Value::Bool(true));
    }
    if v == "false" {
        return Some(Value::Bool(false));
    }
    if let Some(s) = parse_str(v) {
        return Some(Value::Str(s));
    }
    if let Some(inner) = v.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        let parts: Vec<&str> = inner.split(',').map(|p| p.trim()).filter(|p| !p.is_empty()).collect();
        if !parts.is_empty() && parts.iter().all(|p| !p.starts_with('"')) {
            let ints: Option<Vec<i64>> = parts.iter().map(|p| p.replace('_', "").parse::<i64>().ok()).collect();
            return ints.map(Value::Ints);
        }
        let mut out = Vec::new();
        for p in parts {
            out.push(parse_str(p)?);
        }
        return Some(Value::List(out));
    }
    let t = v.replace('_', "");
    if let Ok(i) = t.parse::<i64>() {
        return Some(Value::Int(i));
    }
    t.parse::<f64>().ok().filter(|f| f.is_finite() && t.contains('.')).map(Value::Float)
}

fn parse_str(v: &str) -> Option<String> {
    let inner = v.strip_prefix('"')?.strip_suffix('"')?;
    if inner.contains('"') {
        return None;
    }
    Some(inner.replace("\\\\", "\\"))
}

impl Config {
    pub fn from_text(text: &str) -> Config {
        let (map, mut warnings) = parse(text);
        let mut c = Config::default();
        for (k, v) in &map {
            match (k.as_str(), v) {
                ("enabled", Value::Bool(b)) => c.enabled = *b,
                ("mute_audio", Value::Bool(b)) => c.mute_audio = *b,
                ("tick_hooks", Value::Bool(b)) => c.tick_hooks = *b,
                ("tick_methods", Value::List(l)) => c.tick_methods = l.clone(),
                ("log_max_kb", Value::Int(i)) => c.log_max_kb = *i,
                ("ctl_port", Value::Int(i)) if (0..=65535).contains(i) => c.ctl_port = *i,
                ("coop_hooks", Value::Bool(b)) => c.coop_hooks = *b,
                ("max_players", Value::Int(i)) if *i >= 2 => {
                    let hard = crate::nplayer::MAX_PLAYERS as i64;
                    if *i > hard {
                        warnings.push(format!("max_players {i} is above the hard limit {hard} (one id block per player); using {hard}"));
                    }
                    c.max_players = (*i).min(hard);
                }
                ("local_port", Value::Int(i)) if (0..=65535).contains(i) => c.local_port = *i,
                (k, Value::Bool(b)) if k.strip_prefix("mods.").is_some_and(|id| !id.is_empty()) => {
                    c.mods.insert(k[5..].to_string(), *b);
                }
                (k, Value::Bool(b)) if k.strip_prefix("packs.").is_some_and(|id| !id.is_empty()) => {
                    c.packs.insert(k[6..].to_string(), *b);
                }
                (k, v) if crate::offscreen::OffscreenConfig::is_key(k) => {
                    if !c.offscreen.apply(k, v) {
                        warnings.push(format!("unknown or mistyped key '{k}'"));
                    }
                }
                (k, v) if crate::director::Settings::is_key(k) => {
                    if !c.director.apply(k, v) {
                        warnings.push(format!("unknown or mistyped key '{k}'"));
                    }
                }
                (k, v) if crate::coinfall::Settings::is_key(k) => {
                    if !c.coinfall.apply(k, v) {
                        warnings.push(format!("unknown or mistyped key '{k}'"));
                    }
                }
                (k, v) if crate::counter::CounterConfig::is_key(k) => {
                    if !c.counter.apply(k, v) {
                        warnings.push(format!("unknown or mistyped key '{k}'"));
                    }
                }
                (k, v) if crate::rules::RulesConfig::is_key(k) => {
                    if !c.rules.apply(k, v) {
                        warnings.push(format!("unknown or mistyped key '{k}'"));
                    }
                }
                _ => warnings.push(format!("unknown or mistyped key '{k}'")),
            }
        }
        c.warnings = warnings;
        c
    }

    /// Whether `[mods]` leaves mod `id` on (the default; Coinfall brings the director with it).
    pub fn mod_enabled(&self, id: &str) -> bool {
        crate::mods::wanted(id, |m| self.mods.get(m).copied())
    }

    /// Whether `[packs]` leaves content pack `id` (its folder name) on (the default).
    pub fn pack_enabled(&self, id: &str) -> bool {
        self.packs.get(id).copied().unwrap_or(true)
    }

    /// Effective control port: env `KMP_CTL_PORT` (if a valid port) wins over `ctl_port`.
    pub fn effective_ctl_port(&self) -> u16 {
        match std::env::var("KMP_CTL_PORT").ok().map(|v| v.trim().parse::<u16>()) {
            Some(Ok(p)) => p,
            _ => self.ctl_port as u16,
        }
    }

    /// Loads `<home>/kmp.toml`, writing the default file if it does not exist.
    pub fn load() -> Config {
        let path = crate::log::home_dir().join("kmp.toml");
        match std::fs::read(&path) {
            Ok(b) => Config::from_text(&file_text(&b)),
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                // Never write over a file that is there but cannot be read (open in an editor).
                let mut c = Config::from_text(DEFAULT_TEXT);
                c.warnings.push(format!("cannot read {}: {e}; using the defaults", path.display()));
                c
            }
            Err(_) => {
                let _ = std::fs::create_dir_all(crate::log::home_dir());
                let _ = std::fs::write(&path, format!("{DEFAULT_TEXT}{}{}{}{}{}", crate::rules::DEFAULT_TEXT, crate::counter::DEFAULT_TEXT, crate::offscreen::DEFAULT_TEXT, crate::director::DEFAULT_TEXT, crate::coinfall::DEFAULT_TEXT));
                Config::from_text(DEFAULT_TEXT)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_text_round_trips() {
        let c = Config::from_text(DEFAULT_TEXT);
        assert!(c.warnings.is_empty(), "{:?}", c.warnings);
        assert!(c.enabled && !c.mute_audio && !c.tick_hooks && c.coop_hooks);
        assert_eq!(c.tick_methods.len(), 3);
    }

    /// The file Install.bat writes (and adds missing keys from) says what the loader's own defaults
    /// say, with no debug port, and names every key the loader would write itself (a key may be
    /// commented out there).
    #[test]
    fn the_installers_default_file_matches_the_loader() {
        let text = include_str!("../../../tools/kmp.default.toml");
        let c = Config::from_text(text);
        assert!(c.warnings.is_empty(), "{:?}", c.warnings);
        assert_eq!(c.ctl_port, 0);
        let (ours, errs) = parse(text);
        assert!(errs.is_empty(), "{errs:?}");
        let full = [DEFAULT_TEXT, crate::rules::DEFAULT_TEXT, crate::counter::DEFAULT_TEXT, crate::offscreen::DEFAULT_TEXT, crate::director::DEFAULT_TEXT, crate::coinfall::DEFAULT_TEXT].concat();
        let (loader, _) = parse(&full);
        let shown = |k: &str| text.lines().any(|l| l.trim_start().trim_start_matches(['#', ' ']).split_once('=').is_some_and(|(n, _)| n.trim() == k.rsplit('.').next().unwrap()));
        for (k, v) in &loader {
            assert!(shown(k), "tools/kmp.default.toml does not mention {k}");
            assert!(ours.get(k).is_none_or(|o| o == v), "{k}: the installer writes {:?}, the loader {v:?}", ours.get(k));
        }
        for k in ours.keys() {
            assert!(loader.contains_key(k), "{k} is in tools/kmp.default.toml only");
        }
        assert!(c.mod_enabled(crate::coinfall::ID) && c.mod_enabled(crate::director::ID), "Coinfall on by default, the director with it");
        assert!(c.coinfall.opt_in_new, "new campaigns play Coinfall");
    }

    #[test]
    fn a_file_saved_by_notepad_keeps_its_settings() {
        for b in [&b"\xEF\xBB\xBFenabled = false\r\nmax_players = 4\r\n"[..], b"enabled = false\r\n# caf\xE9\r\nmax_players = 4\r\n"] {
            let c = Config::from_text(&file_text(b));
            assert!(c.warnings.is_empty(), "{:?}", c.warnings);
            assert!(!c.enabled && c.max_players == 4);
        }
    }

    #[test]
    fn an_old_file_without_coop_hooks_gets_coop_on_and_no_tick_log() {
        // A kmp.toml written before the key existed (installed by an early build).
        let c = Config::from_text("enabled = true\nmute_audio = false\ntick_hooks = false\nlog_max_kb = 4096\n");
        assert!(c.warnings.is_empty(), "{:?}", c.warnings);
        assert!(c.coop_hooks && !c.tick_hooks);
        assert_eq!(c.max_players, DEFAULT_MAX_PLAYERS);
        assert_eq!(c.local_port, DEFAULT_LOCAL_PORT, "0.1.0 files get the local-copy port");
    }

    #[test]
    fn local_port_parses_and_rejects_bad_values() {
        assert_eq!(Config::from_text("local_port = 0\n").local_port, 0);
        assert_eq!(Config::from_text("local_port = 47391\n").local_port, 47391);
        let c = Config::from_text("local_port = 70000\n");
        assert_eq!(c.local_port, DEFAULT_LOCAL_PORT);
        assert_eq!(c.warnings.len(), 1);
    }

    #[test]
    fn parses_sections_comments_and_types() {
        let (m, e) = parse("a = 1 # c\n[net]\nport = 37_200\nname = \"x # y\"\nl = [\"a\", \"b\",]\nbad\n");
        assert_eq!(e.len(), 1);
        assert_eq!(m["a"], Value::Int(1));
        assert_eq!(m["net.port"], Value::Int(37200));
        assert_eq!(m["net.name"], Value::Str("x # y".into()));
        assert_eq!(m["net.l"], Value::List(vec!["a".into(), "b".into()]));
        let (m2, e2) = parse("a = [32, 16]\nb = [0, 1_0, -3]\nc = [1, \"x\"]\nd = []\n");
        assert_eq!(m2["a"], Value::Ints(vec![32, 16]));
        assert_eq!(m2["b"], Value::Ints(vec![0, 10, -3]));
        assert_eq!(m2["d"], Value::List(vec![]));
        assert!(!m2.contains_key("c") && e2.len() == 1, "mixed arrays are refused");
    }

    #[test]
    fn unknown_keys_warn() {
        let c = Config::from_text("mute_audio = true\nwhat = 3\nenabled = 5\n");
        assert!(c.mute_audio);
        assert!(c.enabled);
        assert_eq!(c.warnings.len(), 2);
    }

    #[test]
    fn counter_section_defaults_and_parses() {
        let full = format!("{DEFAULT_TEXT}{}{}", crate::rules::DEFAULT_TEXT, crate::counter::DEFAULT_TEXT);
        let c = Config::from_text(&full);
        assert!(c.warnings.is_empty(), "{:?}", c.warnings);
        assert_eq!(c.counter, crate::counter::CounterConfig::default());
        assert!(c.counter.enabled);
        assert_eq!(c.rules, Config::from_text(&format!("{DEFAULT_TEXT}{}", crate::rules::DEFAULT_TEXT)).rules, "the [counter] text does not change [rules]");
        assert_eq!(c.counter.pad_button, crate::counter::PadButton::View);
        let c = Config::from_text("[counter]\nenabled = false\npad_button = \"none\"\n");
        assert!(c.warnings.is_empty(), "{:?}", c.warnings);
        assert!(!c.counter.enabled);
        assert_eq!(c.counter.pad_button, crate::counter::PadButton::None);
        let c = Config::from_text("[counter]\npad_button = \"guide\"\n");
        assert_eq!(c.warnings.len(), 1, "{:?}", c.warnings);
        assert_eq!(c.counter.pad_button, crate::counter::PadButton::View, "an unknown name keeps the default");
        let c = Config::from_text("[counter]\nposition = \"middle\"\nsize = 3\n");
        assert_eq!(c.warnings.len(), 2, "{:?}", c.warnings);
    }

    #[test]
    fn offscreen_section_defaults_and_parses() {
        let full = format!("{DEFAULT_TEXT}{}{}{}", crate::rules::DEFAULT_TEXT, crate::counter::DEFAULT_TEXT, crate::offscreen::DEFAULT_TEXT);
        let c = Config::from_text(&full);
        assert!(c.warnings.is_empty(), "{:?}", c.warnings);
        assert_eq!(c.offscreen, crate::offscreen::OffscreenConfig::default());
        let c = Config::from_text("[offscreen]\nenabled = false\ndistance = false\ndim = \"dither\"\nnear = 40\n");
        assert!(c.warnings.is_empty(), "{:?}", c.warnings);
        assert!(!c.offscreen.enabled);
        assert_eq!(c.offscreen.distance, crate::offscreen::Distance::Off);
        assert_eq!(c.offscreen.dim, crate::offscreen::Dim::Dither);
        assert_eq!(c.offscreen.near, 40.0);
        let c = Config::from_text("[offscreen]\ndim = \"half\"\ndistance = \"arrow\"\n");
        assert_eq!(c.warnings.len(), 1, "{:?}", c.warnings);
        assert_eq!(c.offscreen.distance, crate::offscreen::Distance::Arrow);
        assert_eq!(c.offscreen.dim, crate::offscreen::Dim::Palette);
    }

    #[test]
    fn mods_section_enables_and_disables_by_id() {
        let c = Config::from_text("[mods]\nriders = false\ncoop-rules = true\n");
        assert!(c.warnings.is_empty(), "{:?}", c.warnings);
        assert_eq!(c.mods.get("riders"), Some(&false));
        assert_eq!(c.mods.get("coop-rules"), Some(&true));
        assert!(Config::from_text("").mods.is_empty(), "default: nothing listed, every mod on");
        assert_eq!(Config::from_text("[mods]\nriders = 0\n").warnings.len(), 1, "a non-bool value warns");
    }

    #[test]
    fn packs_section_turns_packs_off_by_folder_name() {
        let c = Config::from_text("[packs]\nsteeds-extra = false\nother = true\n");
        assert!(c.warnings.is_empty(), "{:?}", c.warnings);
        assert!(!c.pack_enabled("steeds-extra") && c.pack_enabled("other") && c.pack_enabled("not-listed"));
        assert_eq!(Config::from_text("[packs]\nsteeds-extra = 0\n").warnings.len(), 1);
    }

    /// `true` unless `[mods]` turns the mod off.
    #[test]
    fn mod_enabled_defaults_on() {
        let c = Config::from_text("[mods]\nriders = false\n");
        assert!(!c.mod_enabled("riders"));
        assert!(c.mod_enabled("multiplayer"));
    }

    #[test]
    fn max_players_clamps_to_the_hard_limit() {
        let c = Config::from_text("max_players = 40\n");
        assert_eq!(c.max_players, crate::nplayer::MAX_PLAYERS as i64);
        assert_eq!(c.warnings.len(), 1, "{:?}", c.warnings);
        let c = Config::from_text("max_players = 1\n");
        assert_eq!(c.max_players, Config::default().max_players);
        assert_eq!(c.warnings.len(), 1);
    }
}
