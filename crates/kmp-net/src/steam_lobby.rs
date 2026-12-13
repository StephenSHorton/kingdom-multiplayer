//! Our Steam lobby (docs/design/STEAM-SESSION.md): tags, the join gates, the host's member
//! tracker, and the flat ISteamMatchmaking binding. Everything except [`SteamLobbyApi`] is
//! plain logic over the [`LobbyApi`] trait, unit-tested with [`FakeLobby`].
//!
//! Lobby data (all values strings):
//!
//! | key | value |
//! |---|---|
//! | `kmp_mod` | `kingdom-multiplayer` (absent in a vanilla lobby) |
//! | `kmp_proto` | kmp-net protocol version |
//! | `kmp_build` | GameAssembly.dll sha256 (64 hex) |
//! | `kmp_ver` | full loader version `<crate version>-<build id>` (exact build match) |
//! | `kmp_gproto` | the game's `NetworkProtocolVersion` as the mod sets it |
//! | `kmp_cap` | player cap (also the Steam member limit) |
//! | `kmp_mods` | sha256 (64 hex) of the host's handshake mods list; shown, not a join gate (the kmp handshake refuses a different list and names the differences) |
//! | `kmp_udp` | test runs only: the host's 127.0.0.1 UDP port (transport swapped for the rig) |

use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_void, CStr, CString};

pub const MOD_ID: &str = "kingdom-multiplayer";

pub mod key {
    pub const MOD: &str = "kmp_mod";
    pub const PROTO: &str = "kmp_proto";
    pub const BUILD: &str = "kmp_build";
    pub const VER: &str = "kmp_ver";
    pub const GPROTO: &str = "kmp_gproto";
    pub const CAP: &str = "kmp_cap";
    pub const UDP: &str = "kmp_udp";
    pub const MODS: &str = "kmp_mods";
}

/// `EChatRoomEnterResponse`.
pub mod enter {
    pub const SUCCESS: u32 = 1;
    pub const DOESNT_EXIST: u32 = 2;
    pub const NOT_ALLOWED: u32 = 3;
    pub const FULL: u32 = 4;
    pub const ERROR: u32 = 5;
    pub const BANNED: u32 = 6;
    pub const LIMITED: u32 = 7;
}

/// The slice of ISteamMatchmaking (+ user/friends) the lobby layer uses.
pub trait LobbyApi {
    fn set_data(&mut self, lobby: u64, key: &str, value: &str) -> bool;
    /// Empty when unknown (Steam returns "" for a missing key or data not received yet).
    fn get_data(&self, lobby: u64, key: &str) -> String;
    fn set_member_limit(&mut self, lobby: u64, n: i32) -> bool;
    fn member_limit(&self, lobby: u64) -> i32;
    fn members(&self, lobby: u64) -> Vec<u64>;
    fn owner(&self, lobby: u64) -> u64;
    fn leave(&mut self, lobby: u64);
    fn request_data(&mut self, lobby: u64) -> bool;
    fn local_user(&self) -> u64;
}

// ------------------------------------------------------------------ tags

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LobbyTags {
    pub proto: u16,
    pub build: String,
    pub mod_version: String,
    pub game_proto: i32,
    pub cap: u16,
    /// Test runs only (rig): the UDP port that stands in for the Steam transport.
    pub udp_port: Option<u16>,
    /// sha256 hex of the host's handshake mods list (`kmp_mods`; empty = not written).
    pub mods_hash: String,
}

impl LobbyTags {
    pub fn pairs(&self) -> Vec<(&'static str, String)> {
        let mut v = vec![
            (key::MOD, MOD_ID.to_string()),
            (key::PROTO, self.proto.to_string()),
            (key::BUILD, self.build.clone()),
            (key::VER, self.mod_version.clone()),
            (key::GPROTO, self.game_proto.to_string()),
            (key::CAP, self.cap.to_string()),
        ];
        if !self.mods_hash.is_empty() {
            v.push((key::MODS, self.mods_hash.clone()));
        }
        if let Some(p) = self.udp_port {
            v.push((key::UDP, p.to_string()));
        }
        v
    }

    /// Writes every tag and the member limit. Returns the keys that failed.
    pub fn write(&self, api: &mut dyn LobbyApi, lobby: u64) -> Vec<&'static str> {
        let mut failed = Vec::new();
        for (k, v) in self.pairs() {
            if !api.set_data(lobby, k, &v) {
                failed.push(k);
            }
        }
        if !api.set_member_limit(lobby, self.cap as i32) {
            failed.push("member_limit");
        }
        failed
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TagVerdict {
    Ours,
    /// No `kmp_mod`: a vanilla lobby (or data not received yet).
    Vanilla,
    /// A kingdom-multiplayer lobby we cannot join: (key, theirs, ours).
    Mismatch(&'static str, String, String),
}

/// Compares a lobby's data with ours. Every key must match exactly (the host's kmp
/// handshake checks the same three plus the game build, so a lobby that passes here is not
/// refused there for version reasons). `kmp_mods` is not checked here: a different mods list is
/// refused by the kmp handshake, whose reject names the mods that differ.
pub fn check_tags(ours: &LobbyTags, get: &dyn Fn(&str) -> String) -> TagVerdict {
    let m = get(key::MOD);
    if m.is_empty() {
        return TagVerdict::Vanilla;
    }
    if m != MOD_ID {
        return TagVerdict::Mismatch(key::MOD, m, MOD_ID.into());
    }
    let want = [(key::PROTO, ours.proto.to_string()), (key::BUILD, ours.build.clone()), (key::VER, ours.mod_version.clone()), (key::GPROTO, ours.game_proto.to_string())];
    for (k, v) in want {
        let theirs = get(k);
        if theirs != v {
            return TagVerdict::Mismatch(k, theirs, v);
        }
    }
    TagVerdict::Ours
}

/// One short line for the player. No tutorial text.
pub fn verdict_message(v: &TagVerdict) -> String {
    match v {
        TagVerdict::Ours => String::new(),
        TagVerdict::Vanilla => format!("Can't join: that game is not running {PRODUCT}"),
        TagVerdict::Mismatch(k, theirs, ours) if *k == key::VER => version_message(theirs, ours),
        TagVerdict::Mismatch(k, _, _) if *k == key::BUILD => "Can't join: host has a different game version".into(),
        TagVerdict::Mismatch(_, _, _) => format!("Can't join: host runs an incompatible {PRODUCT}"),
    }
}

pub fn enter_message(response: u32, cap: Option<u16>) -> String {
    match response {
        enter::FULL => match cap {
            Some(c) => format!("Can't join: game is full ({c}/{c})"),
            None => "Can't join: game is full".into(),
        },
        enter::DOESNT_EXIST => "Can't join: that game has ended".into(),
        enter::NOT_ALLOWED | enter::BANNED | enter::LIMITED => "Can't join: not allowed".into(),
        _ => format!("Can't join (Steam lobby error {response})"),
    }
}

/// Up to `k` names, then `+N`; with `k` = 0 just the count (`2 mods`).
fn names(v: &[String], k: usize) -> String {
    if k == 0 {
        return if v.len() == 1 { "1 mod".into() } else { format!("{} mods", v.len()) };
    }
    let mut s = v.iter().take(k).cloned().collect::<Vec<_>>().join(", ");
    if v.len() > k {
        s.push_str(&format!(" +{}", v.len() - k));
    }
    s
}

/// The game's dialog grows with its one line and does not wrap (seen live: 70 characters fill
/// about 730 of a 960 px window's width), so the line is kept within this many characters.
pub const MODS_MESSAGE_MAX: usize = 88;

/// One line for a joiner the host refused for its mods, from the host's diff (`only_host` = mods
/// this player lacks or has turned off). Fewer names per group until it fits
/// [`MODS_MESSAGE_MAX`]; at worst only counts.
pub fn mods_message(d: &crate::wire::ModsDiff) -> String {
    let ids: Vec<String> = d.versions.iter().map(|v| v.0.clone()).collect();
    let build = |k: usize| {
        let mut s = String::from("Can't join: mods differ.");
        if !d.only_host.is_empty() {
            s.push_str(&format!(" Host has: {}.", names(&d.only_host, k)));
        }
        if !d.only_client.is_empty() {
            s.push_str(&format!(" You have: {}.", names(&d.only_client, k)));
        }
        if !ids.is_empty() {
            s.push_str(&format!(" Other version: {}.", names(&ids, k)));
        }
        if d.more > 0 {
            s.push_str(&format!(" +{} more.", d.more));
        }
        s
    };
    let total = d.only_host.len() + d.only_client.len() + d.versions.len() + d.more;
    (0..=3)
        .rev()
        .map(build)
        .find(|m| m.len() <= MODS_MESSAGE_MAX)
        .unwrap_or_else(|| format!("Can't join: mods differ from the host's ({total} differ)."))
}

/// The mod's name as players see it (the ecosystem is "Crownkit", Stephen 2026-12-12). The lobby
/// tag value [`MOD_ID`], the crates and the `%LOCALAPPDATA%` folder keep `kingdom-multiplayer`.
pub const PRODUCT: &str = "Crownkit";

/// One line for a joiner whose loader build differs from the host's (both the full versions of
/// the handshake / `kmp_ver` tag, e.g. `0.2.0-3da26f97`). Peers must run the exact same build.
/// Within [`MODS_MESSAGE_MAX`]; versions too long to fit are left out, and so are versions with
/// anything but printable ASCII (both strings come from the peer: a lobby tag or a reject detail,
/// and the game's pixel font has no other glyphs).
pub fn version_message(host: &str, mine: &str) -> String {
    let shown = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_graphic());
    let full = format!("Can't join: host runs {PRODUCT} {host}, you run {mine}.");
    if full.len() <= MODS_MESSAGE_MAX && shown(host) && shown(mine) {
        return full;
    }
    format!("Can't join: host runs another {PRODUCT} version.")
}

/// [`reject_message`] with the host's detail (a mods refusal names the mods, a version refusal
/// both versions).
pub fn rejection_message(r: &crate::wire::Reject, cap: Option<u16>) -> String {
    if r.reason == crate::RejectReason::ModVersion {
        if let Some(d) = crate::wire::VersionDiff::decode(&r.detail) {
            return version_message(&d.host, &d.joiner);
        }
    }
    if r.reason == crate::RejectReason::ModsMismatch {
        let d = crate::wire::ModsDiff::decode(&r.detail);
        if !d.is_empty() {
            return mods_message(&d);
        }
    }
    if r.reason == crate::RejectReason::NotAccepting {
        if let Some(m) = not_now_message(&r.detail) {
            return m.into();
        }
    }
    reject_message(r.reason, cap)
}

/// `NotAccepting` with the host's word for what its game is doing (kmp-loader joinable.rs). The
/// sentences are ours: a host cannot put text of its own on a joiner's screen.
fn not_now_message(word: &str) -> Option<&'static str> {
    Some(match word {
        "lost" => "Can't join: the host lost the crown. Try again in the next reign",
        "cave" => "Can't join: the host is in a cave. Try again in a moment",
        "sailing" => "Can't join: the host is at sea. Try again in a moment",
        "loading" => "Can't join: the host's game is loading. Try again in a moment",
        "leaving" => "Can't join: the host is leaving the campaign. Try again in a moment",
        _ => return None,
    })
}

pub fn reject_message(reason: crate::RejectReason, cap: Option<u16>) -> String {
    use crate::RejectReason::*;
    match reason {
        ModsMismatch => "Can't join: mods differ from the host's".into(),
        Full => enter_message(enter::FULL, cap),
        ModVersion => format!("Can't join: host runs another {PRODUCT} version"),
        Protocol => format!("Can't join: host runs an incompatible {PRODUCT}"),
        GameBuild => "Can't join: host has a different game version".into(),
        NotAccepting => "Can't join right now; try again in a moment".into(),
        Kicked => "Removed from the game".into(),
        HandshakeTimeout => "Can't join: no answer from the host".into(),
        _ => format!("Disconnected ({reason:?})"),
    }
}

// ------------------------------------------------------------------ joiner gates

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreJoin {
    /// Tags say ours: do the real JoinLobby now.
    Join,
    /// Not ours: never join; show this.
    Refuse(String),
    /// Data not here yet: wait for the lobby-data callback or the timeout.
    Wait,
}

/// Before `JoinLobby`: decide from the lobby data if we have it (Steam caches data of
/// lobbies we requested or are in). An empty `kmp_mod` is not proof of a vanilla lobby
/// until the lobby-data callback says the data arrived (`data_arrived`).
pub fn prejoin(ours: &LobbyTags, api: &dyn LobbyApi, lobby: u64, data_arrived: bool) -> PreJoin {
    match check_tags(ours, &|k| api.get_data(lobby, k)) {
        TagVerdict::Ours => PreJoin::Join,
        TagVerdict::Vanilla if !data_arrived => PreJoin::Wait,
        v => PreJoin::Refuse(verdict_message(&v)),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entered {
    /// Ours: open our session to the owner (over UDP on `udp` in test runs).
    Connect { owner: u64, udp: Option<u16>, cap: Option<u16> },
    /// Leave the lobby at once (no game connection is attempted) and show this.
    Refuse(String),
}

/// After Steam says we entered `lobby` (our `OnLobbyEntered` prefix). The lobby data is
/// always available to a member, so this is the authoritative check.
pub fn on_entered(ours: &LobbyTags, api: &dyn LobbyApi, lobby: u64, response: u32, allow_udp: bool) -> Entered {
    let cap = api.get_data(lobby, key::CAP).parse::<u16>().ok();
    if response != enter::SUCCESS {
        return Entered::Refuse(enter_message(response, cap.or_else(|| u16::try_from(api.member_limit(lobby)).ok().filter(|c| *c > 0))));
    }
    match check_tags(ours, &|k| api.get_data(lobby, k)) {
        TagVerdict::Ours => {}
        v => return Entered::Refuse(verdict_message(&v)),
    }
    let owner = api.owner(lobby);
    if owner == 0 || (owner == api.local_user() && !allow_udp) {
        return Entered::Refuse("Can't join: lobby has no host".into());
    }
    let udp = if allow_udp { api.get_data(lobby, key::UDP).parse::<u16>().ok() } else { None };
    Entered::Connect { owner, udp, cap }
}

// ------------------------------------------------------------------ host member tracker

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MemberAction {
    /// New lobby member: allow their session.
    Allow(u64),
    /// Left the lobby: end their session.
    Gone(u64),
    /// In the lobby for `grace_ms` without completing our handshake: a vanilla game (or a
    /// broken one). Steam lobbies have no kick: we never accept them and close their old
    /// P2P session; their own game then gives up and leaves.
    Refuse(u64),
}

pub struct HostLobby {
    pub lobby: u64,
    pub me: u64,
    pub cap: u16,
    pub grace_ms: u64,
    /// Whether peers are Steam users (false in rig runs: kmp peers come over UDP and have no
    /// Steam id, so nobody can be matched or refused).
    pub steam_peers: bool,
    first_seen: HashMap<u64, u64>,
    joined: HashSet<u64>,
    refused: HashSet<u64>,
}

impl HostLobby {
    pub fn new(lobby: u64, me: u64, cap: u16, steam_peers: bool) -> Self {
        HostLobby { lobby, me, cap, grace_ms: 20_000, steam_peers, first_seen: HashMap::new(), joined: HashSet::new(), refused: HashSet::new() }
    }

    /// A member completed our handshake (its Steam id from the transport).
    pub fn mark_joined(&mut self, steam_id: u64) {
        self.joined.insert(steam_id);
    }
    pub fn is_refused(&self, steam_id: u64) -> bool {
        self.refused.contains(&steam_id)
    }
    pub fn member_count(&self) -> usize {
        self.first_seen.len() + 1
    }
    pub fn refused_count(&self) -> usize {
        self.refused.len()
    }

    pub fn update(&mut self, members: &[u64], now: u64) -> Vec<MemberAction> {
        let mut out = Vec::new();
        let set: HashSet<u64> = members.iter().copied().filter(|m| *m != self.me && *m != 0).collect();
        let gone: Vec<u64> = self.first_seen.keys().copied().filter(|m| !set.contains(m)).collect();
        for m in gone {
            self.first_seen.remove(&m);
            self.joined.remove(&m);
            self.refused.remove(&m);
            out.push(MemberAction::Gone(m));
        }
        let mut new: Vec<u64> = set.iter().copied().filter(|m| !self.first_seen.contains_key(m)).collect();
        new.sort_unstable();
        for m in new {
            self.first_seen.insert(m, now);
            out.push(MemberAction::Allow(m));
        }
        if self.steam_peers {
            let mut late: Vec<u64> = self
                .first_seen
                .iter()
                .filter(|(m, &t)| !self.joined.contains(m) && !self.refused.contains(m) && now.saturating_sub(t) >= self.grace_ms)
                .map(|(m, _)| *m)
                .collect();
            late.sort_unstable();
            for m in late {
                self.refused.insert(m);
                out.push(MemberAction::Refuse(m));
            }
        }
        out
    }
}

/// The remote-user panel line: "Name +N  k/cap". Short, no tutorial text.
pub fn status_line(names: &[String], players: usize, cap: u16) -> String {
    let first = names.first().map(|s| s.as_str()).unwrap_or("--");
    if names.len() > 1 {
        format!("{first} +{}  {players}/{cap}", names.len() - 1)
    } else {
        format!("{first}  {players}/{cap}")
    }
}

// ------------------------------------------------------------------ real flat binding

type FnAccessor = unsafe extern "C" fn() -> *mut c_void;
type FnSetData = unsafe extern "C" fn(*mut c_void, u64, *const c_char, *const c_char) -> bool;
type FnGetData = unsafe extern "C" fn(*mut c_void, u64, *const c_char) -> *const c_char;
type FnSetLimit = unsafe extern "C" fn(*mut c_void, u64, i32) -> bool;
type FnLobbyI32 = unsafe extern "C" fn(*mut c_void, u64) -> i32;
type FnMemberByIdx = unsafe extern "C" fn(*mut c_void, u64, i32) -> u64;
type FnLobbyU64 = unsafe extern "C" fn(*mut c_void, u64) -> u64;
type FnLobbyVoid = unsafe extern "C" fn(*mut c_void, u64);
type FnLobbyBool = unsafe extern "C" fn(*mut c_void, u64) -> bool;
type FnIfaceU64 = unsafe extern "C" fn(*mut c_void) -> u64;
type FnIfaceStr = unsafe extern "C" fn(*mut c_void) -> *const c_char;

/// ISteamMatchmaking v009 + ISteamUser/ISteamFriends/ISteamNetworking bits, resolved by name
/// from the game's already-loaded steam_api64.dll. Main thread only.
pub struct SteamLobbyApi {
    mm: *mut c_void,
    set_data: FnSetData,
    get_data: FnGetData,
    set_limit: FnSetLimit,
    get_limit: FnLobbyI32,
    num_members: FnLobbyI32,
    member_by_idx: FnMemberByIdx,
    owner: FnLobbyU64,
    leave: FnLobbyVoid,
    request_data: FnLobbyBool,
    user: Option<(FnAccessor, FnIfaceU64)>,
    friends: Option<(FnAccessor, FnIfaceStr)>,
    p2p_close: Option<(FnAccessor, FnLobbyBool)>,
}

// SAFETY: used from the game's main thread only (the loader calls it from hooks and its tick).
unsafe impl Send for SteamLobbyApi {}

impl SteamLobbyApi {
    pub fn load() -> Result<Self, crate::steam::LoadError> {
        let m = crate::steam::Module::loaded("steam_api64.dll")?;
        // SAFETY: each symbol is the flat-API function with this signature (steam_api_flat.h).
        unsafe {
            let mm = std::mem::transmute::<*mut c_void, FnAccessor>(m.sym("SteamAPI_SteamMatchmaking_v009")?)();
            if mm.is_null() {
                return Err(crate::steam::LoadError::NullInterface);
            }
            let opt2 = |a: &'static str, b: &'static str| -> Option<(*mut c_void, *mut c_void)> { Some((m.sym(a).ok()?, m.sym(b).ok()?)) };
            Ok(SteamLobbyApi {
                mm,
                set_data: std::mem::transmute::<*mut c_void, FnSetData>(m.sym("SteamAPI_ISteamMatchmaking_SetLobbyData")?),
                get_data: std::mem::transmute::<*mut c_void, FnGetData>(m.sym("SteamAPI_ISteamMatchmaking_GetLobbyData")?),
                set_limit: std::mem::transmute::<*mut c_void, FnSetLimit>(m.sym("SteamAPI_ISteamMatchmaking_SetLobbyMemberLimit")?),
                get_limit: std::mem::transmute::<*mut c_void, FnLobbyI32>(m.sym("SteamAPI_ISteamMatchmaking_GetLobbyMemberLimit")?),
                num_members: std::mem::transmute::<*mut c_void, FnLobbyI32>(m.sym("SteamAPI_ISteamMatchmaking_GetNumLobbyMembers")?),
                member_by_idx: std::mem::transmute::<*mut c_void, FnMemberByIdx>(m.sym("SteamAPI_ISteamMatchmaking_GetLobbyMemberByIndex")?),
                owner: std::mem::transmute::<*mut c_void, FnLobbyU64>(m.sym("SteamAPI_ISteamMatchmaking_GetLobbyOwner")?),
                leave: std::mem::transmute::<*mut c_void, FnLobbyVoid>(m.sym("SteamAPI_ISteamMatchmaking_LeaveLobby")?),
                request_data: std::mem::transmute::<*mut c_void, FnLobbyBool>(m.sym("SteamAPI_ISteamMatchmaking_RequestLobbyData")?),
                user: opt2("SteamAPI_SteamUser_v023", "SteamAPI_ISteamUser_GetSteamID").map(|(a, b)| (std::mem::transmute::<*mut c_void, FnAccessor>(a), std::mem::transmute::<*mut c_void, FnIfaceU64>(b))),
                friends: opt2("SteamAPI_SteamFriends_v017", "SteamAPI_ISteamFriends_GetPersonaName").map(|(a, b)| (std::mem::transmute::<*mut c_void, FnAccessor>(a), std::mem::transmute::<*mut c_void, FnIfaceStr>(b))),
                p2p_close: opt2("SteamAPI_SteamNetworking_v006", "SteamAPI_ISteamNetworking_CloseP2PSessionWithUser").map(|(a, b)| (std::mem::transmute::<*mut c_void, FnAccessor>(a), std::mem::transmute::<*mut c_void, FnLobbyBool>(b))),
            })
        }
    }

    /// The local player's Steam persona name (our kmp hello name in Steam sessions).
    pub fn persona_name(&self) -> Option<String> {
        let (acc, get) = self.friends?;
        // SAFETY: flat API; the returned string is owned by Steam and valid until the next call.
        unsafe {
            let f = acc();
            if f.is_null() {
                return None;
            }
            let p = get(f);
            (!p.is_null()).then(|| CStr::from_ptr(p).to_string_lossy().into_owned())
        }
    }

    /// Old-API `CloseP2PSessionWithUser` for a real id (a vanilla member's connect attempt).
    pub fn close_p2p(&self, user: u64) -> bool {
        let Some((acc, close)) = self.p2p_close else { return false };
        // SAFETY: flat API on a real Steam id.
        unsafe {
            let n = acc();
            !n.is_null() && close(n, user)
        }
    }
}

impl LobbyApi for SteamLobbyApi {
    fn set_data(&mut self, lobby: u64, key: &str, value: &str) -> bool {
        let (Ok(k), Ok(v)) = (CString::new(key), CString::new(value)) else { return false };
        // SAFETY: flat API, NUL-terminated strings live across the call.
        unsafe { (self.set_data)(self.mm, lobby, k.as_ptr(), v.as_ptr()) }
    }
    fn get_data(&self, lobby: u64, key: &str) -> String {
        let Ok(k) = CString::new(key) else { return String::new() };
        // SAFETY: flat API; Steam returns "" (never null) for a missing key; copied at once.
        unsafe {
            let p = (self.get_data)(self.mm, lobby, k.as_ptr());
            if p.is_null() {
                String::new()
            } else {
                CStr::from_ptr(p).to_string_lossy().into_owned()
            }
        }
    }
    fn set_member_limit(&mut self, lobby: u64, n: i32) -> bool {
        // SAFETY: flat API.
        unsafe { (self.set_limit)(self.mm, lobby, n) }
    }
    fn member_limit(&self, lobby: u64) -> i32 {
        // SAFETY: flat API.
        unsafe { (self.get_limit)(self.mm, lobby) }
    }
    fn members(&self, lobby: u64) -> Vec<u64> {
        // SAFETY: flat API; the index is below the count Steam just returned.
        unsafe {
            let n = (self.num_members)(self.mm, lobby).clamp(0, 256);
            (0..n).map(|i| (self.member_by_idx)(self.mm, lobby, i)).collect()
        }
    }
    fn owner(&self, lobby: u64) -> u64 {
        // SAFETY: flat API.
        unsafe { (self.owner)(self.mm, lobby) }
    }
    fn leave(&mut self, lobby: u64) {
        // SAFETY: flat API.
        unsafe { (self.leave)(self.mm, lobby) }
    }
    fn request_data(&mut self, lobby: u64) -> bool {
        // SAFETY: flat API.
        unsafe { (self.request_data)(self.mm, lobby) }
    }
    fn local_user(&self) -> u64 {
        let Some((acc, get)) = self.user else { return 0 };
        // SAFETY: flat API.
        unsafe {
            let u = acc();
            if u.is_null() {
                0
            } else {
                get(u)
            }
        }
    }
}

// ------------------------------------------------------------------ fake (tests)

/// In-memory lobbies for tests (and for documenting the expected Steam behaviour).
#[derive(Default)]
pub struct FakeLobby {
    pub me: u64,
    pub data: HashMap<u64, HashMap<String, String>>,
    pub limit: HashMap<u64, i32>,
    pub members: HashMap<u64, Vec<u64>>,
    pub owners: HashMap<u64, u64>,
    pub left: Vec<u64>,
    pub requested: Vec<u64>,
}

impl LobbyApi for FakeLobby {
    fn set_data(&mut self, lobby: u64, key: &str, value: &str) -> bool {
        if self.owners.get(&lobby) != Some(&self.me) {
            return false; // only the owner may set lobby data
        }
        self.data.entry(lobby).or_default().insert(key.into(), value.into());
        true
    }
    fn get_data(&self, lobby: u64, key: &str) -> String {
        self.data.get(&lobby).and_then(|d| d.get(key)).cloned().unwrap_or_default()
    }
    fn set_member_limit(&mut self, lobby: u64, n: i32) -> bool {
        if self.owners.get(&lobby) != Some(&self.me) {
            return false;
        }
        self.limit.insert(lobby, n);
        true
    }
    fn member_limit(&self, lobby: u64) -> i32 {
        self.limit.get(&lobby).copied().unwrap_or(0)
    }
    fn members(&self, lobby: u64) -> Vec<u64> {
        self.members.get(&lobby).cloned().unwrap_or_default()
    }
    fn owner(&self, lobby: u64) -> u64 {
        self.owners.get(&lobby).copied().unwrap_or(0)
    }
    fn leave(&mut self, lobby: u64) {
        self.left.push(lobby);
        if let Some(m) = self.members.get_mut(&lobby) {
            m.retain(|x| *x != self.me);
        }
    }
    fn request_data(&mut self, lobby: u64) -> bool {
        self.requested.push(lobby);
        true
    }
    fn local_user(&self) -> u64 {
        self.me
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOBBY: u64 = 0x0186_0000_0000_0042;
    const HOST: u64 = 0x0110_0001_0000_0001;
    const ME: u64 = 0x0110_0001_0000_0002;

    fn tags() -> LobbyTags {
        LobbyTags { proto: 1, build: "4ab99cf5".repeat(8), mod_version: "0.1.0".into(), game_proto: 0x4B4D_0109, cap: 4, udp_port: None, mods_hash: String::new() }
    }

    fn hosted() -> FakeLobby {
        let mut f = FakeLobby { me: HOST, ..Default::default() };
        f.owners.insert(LOBBY, HOST);
        f.members.insert(LOBBY, vec![HOST]);
        assert!(tags().write(&mut f, LOBBY).is_empty());
        f.me = ME;
        f
    }

    #[test]
    fn host_writes_every_tag_and_the_cap() {
        let f = hosted();
        assert_eq!(f.member_limit(LOBBY), 4);
        assert_eq!(f.get_data(LOBBY, key::MOD), MOD_ID);
        assert_eq!(f.get_data(LOBBY, key::GPROTO), (0x4B4D_0109).to_string());
        assert_eq!(f.get_data(LOBBY, key::CAP), "4");
        assert_eq!(f.get_data(LOBBY, key::UDP), "");
        assert_eq!(check_tags(&tags(), &|k| f.get_data(LOBBY, k)), TagVerdict::Ours);
    }

    #[test]
    fn mods_hash_is_written_as_kmp_mods_and_is_no_join_gate() {
        let mut f = FakeLobby { me: HOST, ..Default::default() };
        f.owners.insert(LOBBY, HOST);
        let host = LobbyTags { mods_hash: "ab".repeat(32), ..tags() };
        assert!(host.write(&mut f, LOBBY).is_empty());
        assert_eq!(f.get_data(LOBBY, key::MODS), "ab".repeat(32));
        // A joiner with another mods list still passes the lobby gate: the kmp handshake refuses
        // it and names the mods.
        let joiner = LobbyTags { mods_hash: "cd".repeat(32), ..tags() };
        assert_eq!(check_tags(&joiner, &|k| f.get_data(LOBBY, k)), TagVerdict::Ours);
        // No hash, no key.
        assert!(!tags().pairs().iter().any(|(k, _)| *k == key::MODS));
    }

    #[test]
    fn non_owner_cannot_tag() {
        let mut f = FakeLobby { me: ME, ..Default::default() };
        f.owners.insert(LOBBY, HOST);
        assert_eq!(tags().write(&mut f, LOBBY).len(), tags().pairs().len() + 1);
    }

    #[test]
    fn vanilla_lobby_waits_for_data_then_is_refused_before_joining() {
        let mut f = FakeLobby { me: ME, ..Default::default() };
        f.owners.insert(LOBBY, HOST);
        assert_eq!(prejoin(&tags(), &f, LOBBY, false), PreJoin::Wait);
        assert!(matches!(prejoin(&tags(), &f, LOBBY, true), PreJoin::Refuse(m) if m.contains("not running")));
        // and after entering (if the pre-join check timed out) it is refused before any connection
        f.members.insert(LOBBY, vec![HOST, ME]);
        assert!(matches!(on_entered(&tags(), &f, LOBBY, enter::SUCCESS, false), Entered::Refuse(_)));
    }

    #[test]
    fn our_lobby_joins_and_connects_to_the_owner() {
        let f = hosted();
        assert_eq!(prejoin(&tags(), &f, LOBBY, false), PreJoin::Join);
        assert_eq!(on_entered(&tags(), &f, LOBBY, enter::SUCCESS, false), Entered::Connect { owner: HOST, udp: None, cap: Some(4) });
    }

    #[test]
    fn mismatches_are_refused_with_a_reason() {
        let mut f = hosted();
        f.data.get_mut(&LOBBY).unwrap().insert(key::VER.into(), "0.2.0".into());
        assert!(matches!(prejoin(&tags(), &f, LOBBY, true), PreJoin::Refuse(m) if m.contains("0.2.0")));
        let mut f = hosted();
        f.data.get_mut(&LOBBY).unwrap().insert(key::BUILD.into(), "00".repeat(32));
        assert!(matches!(on_entered(&tags(), &f, LOBBY, enter::SUCCESS, false), Entered::Refuse(m) if m.contains("game version")));
        let mut f = hosted();
        f.data.get_mut(&LOBBY).unwrap().insert(key::GPROTO.into(), "9".into());
        assert!(matches!(on_entered(&tags(), &f, LOBBY, enter::SUCCESS, false), Entered::Refuse(_)));
    }

    #[test]
    fn version_refusal_names_both_builds_within_the_limit() {
        // Handshake path: the host's ModVersion detail carries both full versions.
        let d = crate::wire::VersionDiff { host: "0.2.0-3da26f97".into(), joiner: "0.2.0-f00e4ded".into() };
        let r = crate::wire::Reject { reason: crate::RejectReason::ModVersion, detail: d.encode() };
        assert_eq!(rejection_message(&r, None), "Can't join: host runs Crownkit 0.2.0-3da26f97, you run 0.2.0-f00e4ded.");
        // Lobby-tag path (Steam flow, before the handshake): the same line.
        let mut f = hosted();
        f.data.get_mut(&LOBBY).unwrap().insert(key::VER.into(), "0.2.0-3da26f97".into());
        let ours = LobbyTags { mod_version: "0.2.0-f00e4ded".into(), ..tags() };
        assert_eq!(prejoin(&ours, &f, LOBBY, true), PreJoin::Refuse("Can't join: host runs Crownkit 0.2.0-3da26f97, you run 0.2.0-f00e4ded.".into()));
        // Too long for the dialog (it does not wrap): no versions, still one line.
        let long = crate::wire::VersionDiff { host: "9".repeat(60), joiner: "0.2.0-f00e4ded".into() };
        let r = crate::wire::Reject { reason: crate::RejectReason::ModVersion, detail: long.encode() };
        let m = rejection_message(&r, None);
        assert!(m.len() <= MODS_MESSAGE_MAX, "{m}");
        assert_eq!(m, "Can't join: host runs another Crownkit version.");
        // Peer-supplied text that is not printable ASCII (newlines, other scripts) is not shown.
        assert_eq!(version_message("0.2.0\nOK", "0.2.0-f00e4ded"), "Can't join: host runs another Crownkit version.");
        assert_eq!(version_message("0.2.0-3da26f97", "0.2.0 é"), "Can't join: host runs another Crownkit version.");
        // An older host's free-text detail.
        let old = crate::wire::Reject { reason: crate::RejectReason::ModVersion, detail: "mod 0.1.3 != 0.2.0".into() };
        assert_eq!(rejection_message(&old, None), "Can't join: host runs another Crownkit version");
    }

    #[test]
    fn full_lobby_is_refused_with_the_cap() {
        let f = hosted();
        assert_eq!(on_entered(&tags(), &f, LOBBY, enter::FULL, false), Entered::Refuse("Can't join: game is full (4/4)".into()));
        assert_eq!(reject_message(crate::RejectReason::Full, Some(6)), "Can't join: game is full (6/6)");
        // A mods refusal names the mods from the host's diff.
        let d = crate::wire::ModsDiff { only_host: vec!["counter".into(), "riders".into()], only_client: vec!["extra".into()], versions: vec![("offscreen".into(), "0.2.0".into(), "0.1.0".into())], more: 0 };
        let r = crate::wire::Reject { reason: crate::RejectReason::ModsMismatch, detail: d.encode() };
        assert_eq!(rejection_message(&r, None), "Can't join: mods differ. Host has: 2 mods. You have: 1 mod. Other version: 1 mod.");
        let five = crate::wire::ModsDiff { only_host: (1..=5).map(|i| format!("m{i}")).collect(), more: 2, ..Default::default() };
        assert_eq!(mods_message(&five), "Can't join: mods differ. Host has: m1, m2, m3 +2. +2 more.");
        // Long names on every side: fewer names, then counts only; never past the limit.
        let long = |p: &str| (1..=4).map(|i| format!("{p}-long-mod-name-{i}")).collect::<Vec<_>>();
        let big = crate::wire::ModsDiff { only_host: long("host"), only_client: long("mine"), versions: long("ver").into_iter().map(|i| (i, "1".into(), "2".into())).collect(), more: 0 };
        let m = mods_message(&big);
        assert!(m.len() <= MODS_MESSAGE_MAX, "{m}");
        assert_eq!(m, "Can't join: mods differ. Host has: 4 mods. You have: 4 mods. Other version: 4 mods.");
        // Counts on every side plus left-out entries would pass the limit: one total instead.
        let over = crate::wire::ModsDiff { more: 12, ..big.clone() };
        let m = mods_message(&over);
        assert!(m.len() <= MODS_MESSAGE_MAX, "{m}");
        assert_eq!(m, "Can't join: mods differ from the host's (24 differ).");
        let two = crate::wire::ModsDiff { only_host: vec!["counter".into(), "riders".into()], only_client: vec!["content".into()], ..Default::default() };
        assert_eq!(mods_message(&two), "Can't join: mods differ. Host has: counter, riders. You have: content.");
        for (word, want) in [("lost", "lost the crown"), ("cave", "cave"), ("sailing", "at sea"), ("loading", "loading"), ("leaving", "leaving")] {
            let r = crate::wire::Reject { reason: crate::RejectReason::NotAccepting, detail: word.into() };
            assert!(rejection_message(&r, None).contains(want), "{word}");
        }
        let odd = crate::wire::Reject { reason: crate::RejectReason::NotAccepting, detail: "<b>anything</b>".into() };
        assert_eq!(rejection_message(&odd, None), "Can't join right now; try again in a moment");
        let bare = crate::wire::Reject { reason: crate::RejectReason::ModsMismatch, detail: String::new() };
        assert_eq!(rejection_message(&bare, None), "Can't join: mods differ from the host's");
        let full = crate::wire::Reject { reason: crate::RejectReason::Full, detail: "session full".into() };
        assert_eq!(rejection_message(&full, Some(4)), "Can't join: game is full (4/4)");
    }

    #[test]
    fn udp_port_is_used_only_in_test_runs() {
        let mut f = FakeLobby { me: HOST, ..Default::default() };
        f.owners.insert(LOBBY, HOST);
        let mut t = tags();
        t.udp_port = Some(47310);
        assert!(t.write(&mut f, LOBBY).is_empty());
        // same account in the rig: owner == local user is fine only with udp allowed
        assert_eq!(on_entered(&tags(), &f, LOBBY, enter::SUCCESS, true), Entered::Connect { owner: HOST, udp: Some(47310), cap: Some(4) });
        assert!(matches!(on_entered(&tags(), &f, LOBBY, enter::SUCCESS, false), Entered::Refuse(_)));
    }

    #[test]
    fn member_tracker_allows_ends_and_refuses_vanilla_after_grace() {
        let mut h = HostLobby::new(LOBBY, HOST, 4, true);
        let (a, b) = (10u64, 11u64);
        assert_eq!(h.update(&[HOST, a], 0), vec![MemberAction::Allow(a)]);
        h.mark_joined(a);
        assert_eq!(h.update(&[HOST, a, b], 1000), vec![MemberAction::Allow(b)]);
        assert_eq!(h.member_count(), 3);
        assert!(h.update(&[HOST, a, b], 20_000).is_empty());
        assert_eq!(h.update(&[HOST, a, b], 21_000), vec![MemberAction::Refuse(b)]);
        assert!(h.is_refused(b));
        assert!(h.update(&[HOST, a, b], 40_000).is_empty()); // refused once
        assert_eq!(h.update(&[HOST, b], 41_000), vec![MemberAction::Gone(a)]);
        assert_eq!(h.update(&[HOST], 42_000), vec![MemberAction::Gone(b)]);
        assert!(!h.is_refused(b)); // may come back with the mod
    }

    #[test]
    fn rig_udp_lobby_never_refuses_members() {
        let mut h = HostLobby::new(LOBBY, HOST, 4, false);
        assert_eq!(h.update(&[HOST, 7], 0), vec![MemberAction::Allow(7)]);
        assert!(h.update(&[HOST, 7], 100_000).is_empty());
    }

    #[test]
    fn status_line_is_short() {
        assert_eq!(status_line(&["Ann".into()], 2, 4), "Ann  2/4");
        assert_eq!(status_line(&["Ann".into(), "Bo".into(), "Cy".into()], 4, 6), "Ann +2  4/6");
        assert_eq!(status_line(&[], 1, 4), "--  1/4");
    }
}
