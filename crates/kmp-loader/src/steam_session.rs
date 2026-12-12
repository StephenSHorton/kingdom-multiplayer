//! M7: the player-facing Steam flow (docs/design/STEAM-SESSION.md).
//!
//! The player uses the game's own online menu. Underneath:
//! - Host: the game's `SteamPlatformManager.CreateLobby` asks Steam for a friends-only lobby;
//!   our `SteamMatchmaking.CreateLobby` hook raises its member cap to `max_players`. When
//!   `OnLobbyCreated` has run (the game's own `CommonCoreHost` included) we tag the lobby
//!   (`kmp_mod`, protocol, build, mod version, game protocol, cap), start a kmp host session
//!   over the Steam transport (ISteamNetworkingMessages), and point the game's
//!   `activeLobbyID` at the synthetic lobby: from then on the game sees only the synthetic ids
//!   of the M3 seam, exactly as in the rig. Invites (`InviteUserToLobby`,
//!   `ActivateGameOverlayInviteDialog`) are translated back to the real lobby.
//! - Join (invite, friends list, `+connect_lobby` boot): our `SteamMatchmaking.JoinLobby`
//!   hook asks for the lobby data first and never joins a lobby without our tags. When
//!   Steam says we entered (`OnLobbyEntered` prefix) the tags are checked again, the enter
//!   response too (full lobby), and our kmp session connects to the lobby owner; once the
//!   host welcomes us, coop.rs enters the synthetic lobby and the game runs its vanilla join.
//! - Vanilla isolation: real-id `OnP2PSessionRequested` is never handed to the game (old-API
//!   session closed), the game's `NetworkProtocolVersion` is set to a modded value, and lobby
//!   members that never complete our handshake are refused (Steam has no kick).
//! - UX: the game's remote-user panel (`Menu.SetRemoteUserPanel`) shows "Name +N  k/cap";
//!   refusals show one line through the game's generic dialog (fallback: its
//!   connection-failed modal).
//!
//! Test runs (rig): `steamhost {transport:"udp"}` creates a REAL lobby but tags a 127.0.0.1
//! UDP port; a second instance `steamjoin`s that lobby and the same code runs with the
//! transport swapped. Every hook body runs in catch_unwind; trampolines are called outside.

use crate::coop::{self, field_addr, get_bool, invoke_inst, lock, set_bool, Net, Sess, ACS};
use crate::ctl::{self, Command};
use crate::il2cpp::{Ptr, Runtime};
use crate::json::Json;
use crate::win::*;
use kmp_net::any::{AnyAddr, AnyTransport};
use kmp_net::steam::{SteamApi, SteamTransport};
use kmp_net::steam_lobby::{self, Entered, HostLobby, LobbyApi, LobbyTags, MemberAction, PreJoin, SteamLobbyApi};
use kmp_net::udp::{UdpConfig, UdpTransport};
use kmp_net::{ClientSession, ClientState, HostSession, SessionConfig};
use std::ffi::c_void;
use std::net::SocketAddr;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

const STEAMWORKS: &str = "com.rlabrecque.steamworks.net.dll";
/// `ELobbyType.k_ELobbyTypeFriendsOnly`.
const LOBBY_FRIENDS_ONLY: i32 = 1;
/// Pre-join lobby-data wait before falling back to join + the authoritative enter check.
const PREJOIN_TIMEOUT_MS: u64 = 5000;
const MEMBER_POLL_MS: u64 = 250;

// ------------------------------------------------------------------ state

#[derive(Default)]
struct Counters {
    lobbies_created: u64,
    create_cap_raised: u64,
    prejoin_refused: u64,
    prejoin_timeouts: u64,
    enter_refused: u64,
    enter_connected: u64,
    vanilla_p2p_refused: u64,
    vanilla_p2p_failures_ignored: u64,
    members_refused: u64,
    invites_translated: u64,
    invites_dropped: u64,
    panel_rewrites: u64,
    dialogs_shown: u64,
    dialog_fallbacks: u64,
}

#[derive(Default)]
struct State {
    api: Option<SteamLobbyApi>,
    /// Our hosted real lobby (member tracker).
    hosting: Option<HostLobby>,
    /// Client: the real lobby we are in (left when the game leaves the synthetic one).
    joined: u64,
    /// Client: lobby being checked before JoinLobby: (lobby, since, JoinLobby's MethodInfo).
    prejoin: Option<(u64, u64, usize)>,
    /// Lobby the pre-join check let through: the next JoinLobby for it is the real one.
    allow_join: u64,
    /// Test runs: the next hosted lobby uses UDP on this port instead of Steam.
    test_udp: Option<u16>,
    /// Message for the player (main thread shows it).
    pending_msg: Option<String>,
    last_msg: String,
    last_panel: (usize, u16),
    next_member_poll: u64,
    /// Client: kmp session close scheduled after the game left the synthetic lobby.
    close_at: u64,
    last_invite: Option<(u64, u64)>,
    /// Host: CreateLobby asked, OnLobbyCreated not seen yet (Steam may deliver the creator's
    /// LobbyEnter_t first: pass it through, never refuse our own new lobby).
    creating: bool,
    /// Client: lobby data said ours; the main thread re-runs the game's join for it.
    join_ready: Option<u64>,
    c: Counters,
}

static ST: Mutex<Option<State>> = Mutex::new(None);
static INSTALLED: AtomicBool = AtomicBool::new(false);
/// The game's protocol version as the mod sets it (0 until set).
static GAME_PROTO: AtomicI32 = AtomicI32::new(0);
static VANILLA_PROTO: AtomicI32 = AtomicI32::new(0);
static P2P_LOGGED: AtomicU64 = AtomicU64::new(0);

/// The game is shutting Steam down: drop every cached Steam handle and pending lobby action.
pub fn on_steam_shutdown() {
    with(|s| {
        s.close_at = 0;
        s.joined = 0;
        s.hosting = None;
        s.prejoin = None;
        s.join_ready = None;
        s.api = None;
    });
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut g = lock(&ST);
    f(g.get_or_insert_with(State::default))
}

fn ensure_api(s: &mut State) -> bool {
    if coop::steam_down() {
        return false;
    }
    if s.api.is_none() {
        match SteamLobbyApi::load() {
            Ok(a) => s.api = Some(a),
            Err(e) => {
                error!("steam: matchmaking flat API unavailable: {e}");
                return false;
            }
        }
    }
    true
}

pub fn enabled() -> bool {
    INSTALLED.load(Ordering::Acquire)
}

fn test_run() -> bool {
    // Rig test profiles only; a second copy is isolated too but is no test run.
    crate::test_mode()
}

/// Second-copy guard (docs/design/TWO-COPIES-PER-PC.md): the lobby flow is off, and this
/// process never creates, joins or leaves a real Steam lobby. The account's lobby belongs to the
/// first copy: a second copy leaving it would take the account (and the first copy) out.
static GUARD: AtomicBool = AtomicBool::new(false);
pub fn guard() -> bool {
    GUARD.load(Ordering::Acquire)
}
const GUARD_MSG: &str = "This is the second copy: it joins the first copy on this PC by itself. Host or join with the first copy.";

/// Guard counters (for `lobby` / tests): creates refused, joins refused, real callbacks swallowed, invites dropped.
static GUARD_COUNTS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
fn guard_hit(i: usize, what: &str) {
    let n = GUARD_COUNTS[i].fetch_add(1, Ordering::Relaxed) + 1;
    info!("steam guard (second copy): {what} (#{n})");
}

/// The client session belongs to the Steam flow (entered a real lobby).
pub fn joined_through_steam() -> bool {
    lock(&ST).as_ref().map(|s| s.joined != 0).unwrap_or(false)
}

/// Our lobby tags (None until the game build and this dll are hashed). `kmp_ver` is the full
/// version (exact build), so a joiner on another build is refused from the tags with the same
/// line the handshake would give.
fn our_tags(cap: u16, udp: Option<u16>) -> Option<LobbyTags> {
    let sha = crate::build_sha()?;
    let version = crate::full_version()?;
    let mods_hash = crate::modnet::mine().hash.iter().map(|b| format!("{b:02x}")).collect();
    Some(LobbyTags { proto: kmp_net::wire::PROTO, build: sha, mod_version: version, game_proto: GAME_PROTO.load(Ordering::Relaxed), cap, udp_port: udp, mods_hash })
}

fn say(msg: String) {
    info!("steam: {msg}");
    with(|s| s.pending_msg = Some(msg));
}

// ------------------------------------------------------------------ hooks

macro_rules! tramp {
    ($slot:ident, $ty:ty) => {
        std::mem::transmute::<usize, $ty>($slot.load(Ordering::Acquire))
    };
}

static T_CREATE: AtomicUsize = AtomicUsize::new(0);
static T_JOIN: AtomicUsize = AtomicUsize::new(0);
static T_INVITE: AtomicUsize = AtomicUsize::new(0);
static T_OVERLAY: AtomicUsize = AtomicUsize::new(0);
static T_CREATED: AtomicUsize = AtomicUsize::new(0);
static T_ENTERED: AtomicUsize = AtomicUsize::new(0);
static T_DATA: AtomicUsize = AtomicUsize::new(0);
static T_P2PREQ: AtomicUsize = AtomicUsize::new(0);
static T_PANEL: AtomicUsize = AtomicUsize::new(0);
static T_P2PFAIL: AtomicUsize = AtomicUsize::new(0);

type CreateFn = unsafe extern "C-unwind" fn(i32, i32, *const c_void) -> u64;
type JoinFn = unsafe extern "C-unwind" fn(u64, *const c_void) -> u64;
type InviteFn = unsafe extern "C-unwind" fn(u64, u64, *const c_void) -> bool;
type OverlayFn = unsafe extern "C-unwind" fn(u64, *const c_void);
type CbPtrFn = unsafe extern "C-unwind" fn(Ptr, *const u8, *const c_void);
type CbIdFn = unsafe extern "C-unwind" fn(Ptr, u64, *const c_void);
type PanelFn = unsafe extern "C-unwind" fn(Ptr, Ptr, Ptr, *const c_void);

pub static HITS: [AtomicU64; 10] = [const { AtomicU64::new(0) }; 10];
const HIT_NAMES: [&str; 10] = ["CreateLobby", "JoinLobby", "InviteUserToLobby", "ActivateGameOverlayInviteDialog", "OnLobbyCreated", "OnLobbyEntered", "OnLobbyDataUpdated", "OnP2PSessionRequested", "SetRemoteUserPanel", "OnP2PSessionFailed"];
fn hit(i: usize) {
    HITS[i].fetch_add(1, Ordering::Relaxed);
}

/// `SteamMatchmaking.CreateLobby(ELobbyType, int cMaxMembers)`: friends-only, our cap.
unsafe extern "C-unwind" fn h_create(ty: i32, max: i32, mi: *const c_void) -> u64 {
    if guard() {
        let _ = catch_unwind(|| {
            guard_hit(0, "CreateLobby refused");
            say(GUARD_MSG.into());
        });
        return 0; // k_uAPICallInvalid
    }
    let (t2, m2) = catch_unwind(|| {
        hit(0);
        if !enabled() {
            return (ty, max);
        }
        let cap = crate::config_max_players() as i32;
        info!("steam: CreateLobby(type {ty}, max {max}) -> (friends-only, max {cap})");
        with(|s| {
            s.c.create_cap_raised += 1;
            s.creating = true;
        });
        (LOBBY_FRIENDS_ONLY, cap)
    })
    .unwrap_or((ty, max));
    tramp!(T_CREATE, CreateFn)(t2, m2, mi)
}

/// `SteamMatchmaking.JoinLobby(CSteamID)`: never join a lobby without our tags.
unsafe extern "C-unwind" fn h_join(lobby: u64, mi: *const c_void) -> u64 {
    if guard() {
        let _ = catch_unwind(|| {
            guard_hit(1, &format!("JoinLobby({lobby:x}) refused"));
            say(GUARD_MSG.into());
        });
        return 0;
    }
    let go = catch_unwind(|| {
        hit(1);
        if !enabled() {
            return true;
        }
        prejoin_gate(lobby, mi as usize)
    })
    .unwrap_or(true);
    if go {
        tramp!(T_JOIN, JoinFn)(lobby, mi)
    } else {
        0 // k_uAPICallInvalid: the game does not wait on this handle
    }
}

/// Returns true when the real JoinLobby may run now.
fn prejoin_gate(lobby: u64, mi: usize) -> bool {
    with(|s| {
        // A join means we are not creating a lobby (a create whose callback never came).
        s.creating = false;
        if s.allow_join == lobby {
            s.allow_join = 0;
            return true;
        }
        if !ensure_api(s) {
            return true; // cannot check: the enter check still runs
        }
        let Some(tags) = our_tags(crate::config_max_players(), None) else {
            s.pending_msg = Some(coop::NO_BUILD_HASH.into());
            return false;
        };
        let api = s.api.as_mut().unwrap();
        api.request_data(lobby);
        match steam_lobby::prejoin(&tags, api, lobby, false) {
            PreJoin::Join => {
                info!("steam: JoinLobby({lobby:x}): lobby data is ours, joining");
                true
            }
            PreJoin::Refuse(m) => {
                s.c.prejoin_refused += 1;
                info!("steam: JoinLobby({lobby:x}) refused before joining: {m}");
                s.pending_msg = Some(m);
                false
            }
            PreJoin::Wait => {
                info!("steam: JoinLobby({lobby:x}): waiting for the lobby data before joining");
                s.prejoin = Some((lobby, tick_ms(), mi));
                false
            }
        }
    })
}

/// A joiner leaves the real lobby, except one it owns: on the rig every instance is the same
/// Steam account, and leaving would take the host instance out of its own lobby.
fn leave_as_client(a: &mut SteamLobbyApi, lobby: u64) {
    if a.owner(lobby) == a.local_user() {
        info!("steam: not leaving lobby {lobby:x}: this account owns it (same-account test run)");
        return;
    }
    a.leave(lobby);
}

/// Translates the synthetic lobby back to the real one; None = drop the call.
fn real_lobby_for(lobby: u64) -> Option<u64> {
    if lobby != coop::FAKE_LOBBY {
        return Some(lobby);
    }
    with(|s| {
        let real = s.hosting.as_ref().map(|h| h.lobby).filter(|l| *l != 0).or((s.joined != 0).then_some(s.joined));
        match real {
            Some(_) => s.c.invites_translated += 1,
            None => s.c.invites_dropped += 1,
        }
        real
    })
}

/// `SteamMatchmaking.InviteUserToLobby(lobby, invitee)`.
unsafe extern "C-unwind" fn h_invite(lobby: u64, who: u64, mi: *const c_void) -> bool {
    if guard() {
        let _ = catch_unwind(|| guard_hit(3, "invite dropped"));
        return false;
    }
    let r = catch_unwind(|| {
        hit(2);
        if coop::peer_of(who).is_some() {
            return None; // a synthetic invitee never reaches Steam
        }
        let real = real_lobby_for(lobby);
        with(|s| s.last_invite = Some((lobby, real.unwrap_or(0))));
        real
    });
    match r {
        Ok(Some(real)) => tramp!(T_INVITE, InviteFn)(real, who, mi),
        Ok(None) => false,
        Err(_) if lobby == coop::FAKE_LOBBY => false,
        Err(_) => tramp!(T_INVITE, InviteFn)(lobby, who, mi),
    }
}

/// `SteamFriends.ActivateGameOverlayInviteDialog(lobby)`.
unsafe extern "C-unwind" fn h_overlay(lobby: u64, mi: *const c_void) {
    if guard() {
        let _ = catch_unwind(|| guard_hit(3, "invite overlay dropped"));
        return;
    }
    let r = catch_unwind(|| {
        hit(3);
        let real = real_lobby_for(lobby);
        with(|s| s.last_invite = Some((lobby, real.unwrap_or(0))));
        real
    });
    match r {
        Ok(Some(real)) => tramp!(T_OVERLAY, OverlayFn)(real, mi),
        Ok(None) => {}
        Err(_) if lobby == coop::FAKE_LOBBY => {}
        Err(_) => tramp!(T_OVERLAY, OverlayFn)(lobby, mi),
    }
}

/// `SteamPlatformManager.OnLobbyCreated(LobbyCreated_t)` (16-byte struct: by pointer).
/// Our part runs FIRST (tags, kmp session): the game's handler ends in `CommonCoreHost`, and a
/// managed exception there would unwind past any postfix. Only the `activeLobbyID` rewrite
/// waits for the game's handler (which sets it); `tick` repeats it if that handler threw.
unsafe extern "C-unwind" fn h_created(this: Ptr, cb: *const u8, mi: *const c_void) {
    if guard() {
        // Never ours (CreateLobby is refused here): the game must not become a lobby host.
        let _ = catch_unwind(|| guard_hit(2, "LobbyCreated_t swallowed"));
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        hit(4);
        if cb.is_null() || !enabled() {
            return;
        }
        let result = std::ptr::read_unaligned(cb as *const i32);
        let lobby = std::ptr::read_unaligned(cb.add(8) as *const u64);
        if result != 1 {
            with(|s| s.creating = false);
            info!("steam: OnLobbyCreated failed (EResult {result}); nothing to do");
            return;
        }
        if let Some(sh) = crate::shared() {
            on_lobby_created(&sh.rt, this, lobby);
        }
    }));
    tramp!(T_CREATED, CbPtrFn)(this, cb, mi);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if let Some(sh) = crate::shared() {
            point_game_at_synthetic_lobby(&sh.rt);
        }
    }));
}

/// Host: the game's `activeLobbyID` is the synthetic lobby while we host a real one
/// (STEAM-SESSION.md section 1). Returns true when it had to be rewritten.
unsafe fn point_game_at_synthetic_lobby(rt: &Runtime) -> bool {
    let Some(real) = with(|s| s.hosting.as_ref().map(|h| h.lobby)) else { return false };
    let Some(pm) = platform(rt) else { return false };
    let Some(a) = field_addr(rt, pm, "activeLobbyID") else { return false };
    let cur = std::ptr::read_unaligned(a as *const u64);
    if cur == coop::FAKE_LOBBY {
        return false;
    }
    std::ptr::write_unaligned(a as *mut u64, coop::FAKE_LOBBY);
    set_bool(rt, pm, "inLobby", true);
    info!("steam: activeLobbyID {cur:x} -> synthetic lobby (hosting {real:x})");
    true
}

/// `SteamPlatformManager.OnLobbyEntered(LobbyEnter_t)` (24 bytes: by pointer).
unsafe extern "C-unwind" fn h_entered(this: Ptr, cb: *const u8, mi: *const c_void) {
    if guard() {
        // Our synthetic lobby (the auto-join's game join) goes to the game; a real lobby's enter
        // is swallowed and never left (leaving would pull the account out of the first copy's).
        let lobby = if cb.is_null() { 0 } else { std::ptr::read_unaligned(cb as *const u64) };
        if lobby != coop::FAKE_LOBBY {
            let _ = catch_unwind(|| guard_hit(2, &format!("LobbyEnter_t for real lobby {lobby:x} swallowed (not left)")));
            return;
        }
        tramp!(T_ENTERED, CbPtrFn)(this, cb, mi);
        return;
    }
    let skip = catch_unwind(AssertUnwindSafe(|| {
        hit(5);
        if cb.is_null() || !enabled() {
            return false;
        }
        let lobby = std::ptr::read_unaligned(cb as *const u64);
        let response = std::ptr::read_unaligned(cb.add(16) as *const u32);
        match crate::shared() {
            Some(sh) => on_lobby_entered(&sh.rt, this, lobby, response),
            None => false,
        }
    }))
    .unwrap_or(false);
    if !skip {
        tramp!(T_ENTERED, CbPtrFn)(this, cb, mi);
    }
}

/// `SteamPlatformManager.OnLobbyDataUpdated(LobbyDataUpdate_t)` (24 bytes: by pointer).
unsafe extern "C-unwind" fn h_data(this: Ptr, cb: *const u8, mi: *const c_void) {
    let skip = catch_unwind(AssertUnwindSafe(|| {
        hit(6);
        if cb.is_null() || !enabled() {
            return false;
        }
        let lobby = std::ptr::read_unaligned(cb as *const u64);
        let member = std::ptr::read_unaligned(cb.add(8) as *const u64);
        let ok = std::ptr::read_unaligned(cb.add(16)) != 0;
        on_lobby_data(lobby, member, ok)
    }))
    .unwrap_or(false);
    if !skip {
        tramp!(T_DATA, CbPtrFn)(this, cb, mi);
    }
}

/// `SteamPlatformManager.OnP2PSessionRequested(P2PSessionRequest_t)` (8 bytes: by value).
/// Real Steam ids never reach the game's accept path: our transport is ISteamNetworkingMessages,
/// so an old-API request comes from a vanilla game (or a stale session).
unsafe extern "C-unwind" fn h_p2preq(this: Ptr, id: u64, mi: *const c_void) {
    let refuse = catch_unwind(|| {
        hit(7);
        if !enabled() || coop::peer_of(id).is_some() {
            return false;
        }
        with(|s| {
            s.c.vanilla_p2p_refused += 1;
            if let Some(api) = s.api.as_ref() {
                api.close_p2p(id);
            }
        });
        let now = tick_ms();
        if now.saturating_sub(P2P_LOGGED.load(Ordering::Relaxed)) > 5000 {
            P2P_LOGGED.store(now, Ordering::Relaxed);
            info!("steam: old-API P2P session request from {id:x} refused (not a kmp peer; vanilla game?)");
        }
        true
    })
    .unwrap_or(true);
    if !refuse {
        tramp!(T_P2PREQ, CbIdFn)(this, id, mi);
    }
}

/// True when an old-API `P2PSessionConnectFail_t` must not reach the game: a real Steam id
/// (our players are synthetic ids on our own transport, so a real-id old-API failure is a vanilla
/// game we refused, or Steam's own) while the Steam flow is on. 0 is ours (`show_message`'s
/// fallback modal). Seen live: a real failure callback ran the game's connection-failure routine,
/// whose disconnect later ended the host's whole session.
fn swallow_p2p_failure(enabled: bool, id: u64) -> bool {
    enabled && id != 0 && coop::peer_of(id).is_none()
}

/// `SteamPlatformManager.OnP2PSessionFailed(P2PSessionConnectFail_t)` (16 bytes: by pointer).
unsafe extern "C-unwind" fn h_p2pfail(this: Ptr, cb: *const u8, mi: *const c_void) {
    let skip = catch_unwind(|| {
        hit(9);
        if cb.is_null() {
            return false;
        }
        let id = std::ptr::read_unaligned(cb as *const u64);
        let err = *cb.add(8);
        let skip = swallow_p2p_failure(enabled() || guard(), id);
        if skip {
            with(|s| s.c.vanilla_p2p_failures_ignored += 1);
            info!("steam: old-API P2P failure from real id {id:x} (error {err}) not passed to the game (not a kmp peer)");
        }
        skip
    })
    .unwrap_or(false);
    if !skip {
        tramp!(T_P2PFAIL, CbPtrFn)(this, cb, mi);
    }
}

/// `Menu.SetRemoteUserPanel(string local, string remote)`: while a kmp session runs, the remote
/// line is ours ("Name +N  k/cap").
unsafe extern "C-unwind" fn h_panel(this: Ptr, local: Ptr, remote: Ptr, mi: *const c_void) {
    let r = catch_unwind(AssertUnwindSafe(|| {
        hit(8);
        let (line, _) = status_text(true)?;
        let sh = crate::shared()?;
        with(|s| s.c.panel_rewrites += 1);
        Some(sh.rt.new_string(&line))
    }));
    let remote2 = match r {
        Ok(Some(s)) if !s.is_null() => s,
        _ => remote,
    };
    tramp!(T_PANEL, PanelFn)(this, local, remote2, mi)
}

// ------------------------------------------------------------------ flows (main thread)

unsafe fn platform(rt: &Runtime) -> Option<Ptr> {
    let k = rt.class(ACS, "", "SteamPlatformManager")?;
    rt.get_static_field::<Ptr>(k, "Inst").filter(|p| !p.is_null())
}

unsafe fn set_lobby_processing(rt: &Runtime, v: bool) {
    if let Some(pm) = platform(rt) {
        set_bool(rt, pm, "LobbyProcessing", v);
    }
}

fn host_cfg(rt_name: Option<String>) -> Option<SessionConfig> {
    let mut id = coop::identity()?;
    if let Some(n) = rt_name.filter(|n| !n.is_empty()) {
        id.name = n;
    }
    Some(SessionConfig::new(id))
}

/// Host: the game created a Steam lobby and ran its own host start. Tag it, start our session.
unsafe fn on_lobby_created(rt: &Runtime, pm: Ptr, lobby: u64) {
    with(|s| s.creating = false);
    if lock(&coop::NET).is_some() {
        error!("steam: lobby {lobby:x} created while a kmp session exists; not taking it over");
        return;
    }
    let cap = crate::config_max_players();
    let (udp, persona, me) = with(|s| {
        let ok = ensure_api(s);
        let persona = s.api.as_ref().and_then(|a| a.persona_name());
        let me = s.api.as_ref().map(|a| a.local_user()).unwrap_or(0);
        (if ok { s.test_udp.take() } else { None }, persona, me)
    });
    let Some(tags) = our_tags(cap, udp) else {
        error!("steam: lobby {lobby:x}: {}", coop::NO_BUILD_HASH);
        return;
    };
    let failed = with(|s| s.api.as_mut().map(|a| tags.write(a, lobby)).unwrap_or_else(|| vec!["api"]));
    if !failed.is_empty() {
        error!("steam: lobby {lobby:x}: could not set {failed:?}");
    }
    let Some(cfg) = host_cfg(if test_run() { None } else { persona.clone() }) else {
        error!("steam: lobby {lobby:x}: {}", coop::NO_BUILD_HASH);
        return;
    };
    let (transport, port): (AnyTransport, u16) = match udp {
        Some(p) => match UdpTransport::bind(p, UdpConfig { accept_incoming: true, ..Default::default() }) {
            Ok(t) => {
                let bound = t.local_addr().map(|a| a.port()).unwrap_or(p);
                (t.into(), bound)
            }
            Err(e) => {
                error!("steam: test UDP bind 127.0.0.1:{p}: {e}");
                return;
            }
        },
        None => match SteamApi::load() {
            Ok(api) => {
                info!("steam: ISteamNetworkingMessages ready (session-request callback {}, send buffer raised {})", api.callback_registered, api.send_buffer_raised);
                (SteamTransport::new(api, false).into(), 0)
            }
            Err(e) => {
                error!("steam: ISteamNetworkingMessages unavailable: {e}; lobby {lobby:x} stays without a session");
                return;
            }
        },
    };
    let mut transport = transport;
    coop::attach_local_host(&mut transport, crate::config_local_port());
    let kind = transport.kind();
    let host = HostSession::new(transport, cfg, cap, tick_ms());
    let sid = host.session_id();
    coop::start_session(Sess::Host(host), port);
    // The game sees only the synthetic lobby from here (membership checks, chat-update teardown
    // and invites all key on activeLobbyID; invites are translated back in h_invite/h_overlay):
    // rewritten after the game's handler, see h_created.
    with(|s| {
        s.hosting = Some(HostLobby::new(lobby, me, cap, udp.is_none()));
        s.c.lobbies_created += 1;
        s.next_member_poll = 0;
        s.last_panel = (0, 0);
    });
    let lh = get_bool(rt, pm, "lobbyHost");
    info!(
        "steam: HOST lobby {lobby:x} (friends-only, cap {cap}, tags {}), kmp session {sid:016x} over {kind}{}, lobbyHost={lh:?}",
        tags.pairs().iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(" "),
        if port != 0 { format!(" 127.0.0.1:{port}") } else { String::new() }
    );
}

/// Returns true when the game's own handler must not run.
unsafe fn on_lobby_entered(rt: &Runtime, pm: Ptr, lobby: u64, response: u32) -> bool {
    if lobby == coop::FAKE_LOBBY {
        return false; // coop.rs entering the synthetic lobby: the vanilla join path
    }
    if with(|s| s.creating) {
        info!("steam: OnLobbyEntered({lobby:x}) before OnLobbyCreated: our own new lobby, passed through");
        return false;
    }
    if with(|s| s.hosting.as_ref().map(|h| h.lobby) == Some(lobby)) {
        // Steam tells the creator it entered its own lobby. The game would skip it while
        // activeLobbyID was the real lobby; we moved that to the synthetic one, so skip here.
        return true;
    }
    if get_bool(rt, pm, "lobbyHost") == Some(true) {
        return false;
    }
    let cap = crate::config_max_players();
    let Some(tags) = our_tags(cap, None) else {
        say(coop::NO_BUILD_HASH.into());
        set_lobby_processing(rt, false);
        return true;
    };
    let allow_udp = test_run();
    let verdict = with(|s| {
        if !ensure_api(s) {
            return Entered::Refuse("Can't join: Steam lobby API unavailable".into());
        }
        steam_lobby::on_entered(&tags, s.api.as_ref().unwrap(), lobby, response, allow_udp)
    });
    let refuse = |msg: String| {
        with(|s| {
            s.c.enter_refused += 1;
            if response == steam_lobby::enter::SUCCESS {
                if let Some(a) = s.api.as_mut() {
                    leave_as_client(a, lobby);
                }
            }
        });
        set_lobby_processing(rt, false);
        info!("steam: entered lobby {lobby:x} (response {response}): refused, left at once: {msg}");
        say(msg);
        true
    };
    match verdict {
        Entered::Refuse(m) => refuse(m),
        Entered::Connect { owner, udp, cap: their_cap } => {
            if lock(&coop::NET).is_some() {
                return refuse("Can't join: already in a game".into());
            }
            let persona = with(|s| s.api.as_ref().and_then(|a| a.persona_name()));
            let Some(cfg) = host_cfg(if allow_udp { None } else { persona }) else { return refuse(coop::NO_BUILD_HASH.into()) };
            let (t, addr, port): (AnyTransport, AnyAddr, u16) = match udp {
                Some(p) => match UdpTransport::bind(0, UdpConfig::default()) {
                    Ok(t) => (t.into(), AnyAddr::Udp(SocketAddr::from(([127, 0, 0, 1], p))), p),
                    Err(e) => return refuse(format!("Can't join: test UDP bind failed ({e})")),
                },
                None => match SteamApi::load() {
                    Ok(api) => {
                        let mut t = SteamTransport::new(api, false);
                        t.allow(owner);
                        (t.into(), AnyAddr::Steam(owner), 0)
                    }
                    Err(e) => return refuse(format!("Can't join: Steam networking unavailable ({e})")),
                },
            };
            let kind = t.kind();
            match ClientSession::connect(t, addr, cfg, tick_ms()) {
                Ok(c) => {
                    coop::start_session(Sess::Client(c), port);
                    with(|s| {
                        s.joined = lobby;
                        s.c.enter_connected += 1;
                        s.last_panel = (0, 0);
                    });
                    info!("steam: entered lobby {lobby:x} (cap {their_cap:?}), our tags match: kmp handshake to owner {owner:x} over {kind}; the game joins once welcomed");
                    true
                }
                Err(e) => refuse(format!("Can't join: {e:?}")),
            }
        }
    }
}

/// Lobby data arrived for a lobby we are checking before joining. True = swallow the callback.
fn on_lobby_data(lobby: u64, member: u64, ok: bool) -> bool {
    let pending = with(|s| s.prejoin.map(|p| p.0) == Some(lobby));
    if !pending || member != lobby {
        return false;
    }
    let Some(tags) = our_tags(crate::config_max_players(), None) else { return true };
    let verdict = with(|s| s.api.as_ref().map(|a| steam_lobby::prejoin(&tags, a, lobby, ok)));
    match verdict {
        Some(PreJoin::Join) => {
            info!("steam: lobby {lobby:x} data arrived: ours, joining");
            with(|s| {
                s.prejoin = None;
                s.join_ready = Some(lobby);
            });
        }
        Some(PreJoin::Refuse(m)) => {
            info!("steam: lobby {lobby:x} data arrived: refused before joining: {m}");
            with(|s| {
                s.prejoin = None;
                s.c.prejoin_refused += 1;
            });
            if let Some(sh) = crate::shared() {
                unsafe { set_lobby_processing(&sh.rt, false) };
            }
            say(m);
        }
        _ => {}
    }
    true
}

/// Runs the join for a lobby the pre-join check let through: the game's own
/// `JoinLobbyFromBoot` (managed invoke, main thread), which reaches our JoinLobby hook again
/// with `allow_join` set. The game listens for `LobbyEnter_t` as a Callback (not a CallResult on
/// the handle), so a deferred join is delivered like any other.
unsafe fn join_now(rt: &Runtime, lobby: u64) {
    with(|s| {
        s.prejoin = None;
        s.allow_join = lobby;
    });
    // The game's JoinLobby set LobbyProcessing before the held call reached us, and it returns
    // at once while that flag is set: clear it, or the re-run join never reaches Steam.
    set_lobby_processing(rt, false);
    let r = match platform(rt) {
        Some(pm) => {
            let mut id = lobby;
            invoke_inst(rt, pm, "JoinLobbyFromBoot", &mut [&mut id as *mut u64 as *mut c_void]).map(|_| ())
        }
        None => Err("SteamPlatformManager.Inst null".into()),
    };
    with(|s| s.allow_join = 0);
    info!("steam: JoinLobby({lobby:x}) after the lobby-data check -> {r:?}");
}

/// coop.rs: the game left the synthetic lobby (LeaveActiveLobby). Leave the real one too and
/// end our session (host: now; client: after the game's last packets).
pub fn on_fake_lobby_left() {
    if coop::steam_down() {
        return;
    }
    let (host_lobby, joined) = with(|s| (s.hosting.as_ref().map(|h| h.lobby), s.joined));
    if let Some(l) = host_lobby {
        with(|s| {
            if let Some(a) = s.api.as_mut() {
                a.leave(l);
            }
            s.hosting = None;
        });
        if let Some(mut n) = lock(&coop::NET).take() {
            if let Sess::Host(h) = &mut n.sess {
                h.shutdown();
            }
        }
        coop::session_closed();
        info!("steam: host left lobby {l:x}: lobby left, kmp session closed");
    } else if joined != 0 {
        with(|s| {
            if let Some(a) = s.api.as_mut() {
                leave_as_client(a, joined);
            }
            s.joined = 0;
            s.close_at = tick_ms() + 3000;
        });
        info!("steam: client left lobby {joined:x}; kmp session closes in 3 s");
    }
}

/// Status line for the panel: (text, players).
/// `try_only`: from inside a game call (h_panel): never wait on NET there.
fn status_text(try_only: bool) -> Option<(String, usize)> {
    let g = if try_only {
        match coop::NET.try_lock() {
            Ok(g) => g,
            Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return None,
        }
    } else {
        lock(&coop::NET)
    };
    let n: &Net = g.as_ref()?;
    match &n.sess {
        Sess::Host(h) => {
            let names: Vec<String> = h.peers().into_iter().map(|p| p.name).collect();
            let players = names.len() + 1;
            Some((steam_lobby::status_line(&names, players, crate::config_max_players()), players))
        }
        Sess::Client(c) => {
            if c.state() != ClientState::Joined {
                return None;
            }
            let (roster, cap) = c.roster();
            let mut names: Vec<String> = roster.iter().filter(|p| p.peer == kmp_net::HOST_PEER).map(|p| p.name.clone()).collect();
            names.extend(roster.iter().filter(|p| p.peer != kmp_net::HOST_PEER).map(|p| p.name.clone()));
            let players = roster.len() + 1;
            Some((steam_lobby::status_line(&names, players, cap), players))
        }
    }
}

unsafe fn menu(rt: &Runtime) -> Option<Ptr> {
    let k = rt.class(ACS, "", "Menu")?;
    if let Some(m) = rt.method(k, "get_Inst", 0) {
        if let Ok(p) = rt.invoke(m, std::ptr::null_mut(), &mut []) {
            if !p.is_null() {
                return Some(p);
            }
        }
    }
    let parent = (rt.api.il2cpp_class_get_parent)(k);
    if parent.is_null() {
        return None;
    }
    rt.get_static_field::<Ptr>(parent, "_Inst").filter(|p| !p.is_null())
}

/// One line for the player through the game's generic dialog; fallback: the game's own
/// connection-failed modal (which also resets its connection state).
unsafe fn show_message(rt: &Runtime, text: &str) -> &'static str {
    let dialog = (|| -> Result<(), String> {
        let m = menu(rt).ok_or("no Menu")?;
        let d = invoke_inst(rt, m, "get_ShowGenericDialog", &mut [])?;
        if d.is_null() {
            return Err("ShowGenericDialog null".into());
        }
        let s = rt.new_string(text);
        let mut ty: i32 = 0; // GenericDialogueType.Confirm
        let mut press: i32 = 0;
        let (mut reset, mut skip, mut wait) = (0u8, 0u8, 1u8);
        invoke_inst(
            rt,
            d,
            "Start",
            &mut [s as *mut c_void, &mut ty as *mut i32 as *mut c_void, &mut press as *mut i32 as *mut c_void, &mut reset as *mut u8 as *mut c_void, &mut skip as *mut u8 as *mut c_void, &mut wait as *mut u8 as *mut c_void],
        )
        .map(|_| ())
    })();
    match dialog {
        Ok(()) => {
            with(|s| s.c.dialogs_shown += 1);
            "dialog"
        }
        Err(e) => {
            info!("steam: generic dialog unavailable ({e}); using the connection-failed modal");
            with(|s| s.c.dialog_fallbacks += 1);
            if let Some(pm) = platform(rt) {
                // P2PSessionConnectFail_t { CSteamID remote; byte error }
                let mut ev = [0u8; 16];
                let _ = invoke_inst(rt, pm, "OnP2PSessionFailed", &mut [ev.as_mut_ptr() as *mut c_void]);
            }
            "fallback"
        }
    }
}

/// Main thread: one line for the player in the game's dialog (a join refused outside the Steam
/// flow: a ctl `join` or the second copy's auto-join), kept in `lobby.last_msg`.
pub unsafe fn tell_player(rt: &Runtime, text: &str) {
    let how = show_message(rt, text);
    with(|s| s.last_msg = format!("{text} [{how}]"));
}

/// Main-thread work, from coop::tick.
pub unsafe fn tick(rt: &Runtime) {
    if !enabled() || coop::steam_down() {
        return;
    }
    let now = tick_ms();
    // Pre-join timeout: join, the enter check decides.
    let timed_out = with(|s| match s.prejoin {
        Some((l, since, _)) if now.saturating_sub(since) > PREJOIN_TIMEOUT_MS => {
            s.c.prejoin_timeouts += 1;
            Some(l)
        }
        _ => None,
    });
    if let Some(l) = timed_out {
        info!("steam: no lobby data for {l:x} after {PREJOIN_TIMEOUT_MS} ms; joining, the enter check decides");
        join_now(rt, l);
    }
    if let Some(l) = with(|s| s.join_ready.take()) {
        join_now(rt, l);
    }
    // Message for the player (only refusals reach here: no kmp session). The refused join
    // also ends the game's "joining" state.
    if let Some(m) = with(|s| s.pending_msg.take()) {
        let idle = lock(&coop::NET).is_none();
        if idle {
            set_lobby_processing(rt, false);
        }
        let how = if idle { show_message(rt, &m) } else { "log only (in a session)" };
        with(|s| s.last_msg = format!("{m} [{how}]"));
    }
    point_game_at_synthetic_lobby(rt);
    tick_host_members(now);
    tick_client(rt, now);
    // Panel refresh when the head count changes.
    if let Some((_, players)) = status_text(false) {
        let cap = crate::config_max_players();
        let changed = with(|s| {
            let c = s.last_panel != (players, cap);
            s.last_panel = (players, cap);
            c
        });
        if changed {
            if let (Some(m), Some(pm)) = (menu(rt), platform(rt)) {
                let local = invoke_inst(rt, pm, "LocalUsername", &mut []).unwrap_or(std::ptr::null_mut());
                let r = invoke_inst(rt, m, "SetRemoteUserPanel", &mut [local as *mut c_void, rt.new_string("--") as *mut c_void]);
                if let Err(e) = r {
                    info!("steam: panel refresh failed: {e}");
                }
            }
        }
    }
}

fn tick_host_members(now: u64) {
    let due = with(|s| s.hosting.is_some() && now >= s.next_member_poll);
    if !due {
        return;
    }
    // Steam ids of peers that completed our handshake (Steam transport only).
    let joined_ids: Vec<u64> = {
        let g = lock(&coop::NET);
        match g.as_ref().map(|n| &n.sess) {
            Some(Sess::Host(h)) => match h.transport().steam() {
                Some(t) => h.peers().iter().filter_map(|p| h.conn_of(p.peer)).filter_map(|c| t.steam_id_of(c)).collect(),
                None => vec![],
            },
            _ => vec![],
        }
    };
    let actions = with(|s| {
        s.next_member_poll = now + MEMBER_POLL_MS;
        let members = s.api.as_ref().zip(s.hosting.as_ref()).map(|(a, h)| a.members(h.lobby)).unwrap_or_default();
        let h = s.hosting.as_mut().unwrap();
        for id in &joined_ids {
            h.mark_joined(*id);
        }
        h.update(&members, now)
    });
    if actions.is_empty() {
        return;
    }
    let mut refused = Vec::new();
    {
        let mut g = lock(&coop::NET);
        if let Some(Sess::Host(h)) = g.as_mut().map(|n| &mut n.sess) {
            if let Some(t) = h.transport_mut().steam_mut() {
                for a in &actions {
                    match *a {
                        MemberAction::Allow(id) => t.allow(id),
                        MemberAction::Gone(id) => t.disallow(id),
                        MemberAction::Refuse(id) => {
                            t.refuse(id);
                            refused.push(id);
                        }
                    }
                }
            }
        }
    }
    for a in &actions {
        info!("steam: lobby member {a:?}");
    }
    if !refused.is_empty() {
        with(|s| {
            s.c.members_refused += refused.len() as u64;
            if let Some(api) = s.api.as_ref() {
                for id in &refused {
                    api.close_p2p(*id);
                }
            }
        });
        for id in refused {
            info!("steam: lobby member {id:x} never completed the kmp handshake: refused (not running Crownkit?). Steam lobbies have no kick; its game gives up on its own.");
        }
    }
}

unsafe fn tick_client(rt: &Runtime, now: u64) {
    // A joiner whose session ended before the game entered: show why, leave the real lobby.
    let ended = {
        let g = lock(&coop::NET);
        match g.as_ref().map(|n| &n.sess) {
            Some(Sess::Client(c)) if c.state() == ClientState::Closed && !coop::lobby_entered() => Some((c.leave_reason(), c.roster().1, c.rejection().cloned())),
            _ => None,
        }
    };
    let joined = with(|s| s.joined);
    if let (Some((reason, cap, rejection)), true) = (ended, joined != 0) {
        lock(&coop::NET).take();
        coop::session_closed();
        let cap = (cap > 0).then_some(cap);
        let msg = match reason {
            Some(kmp_net::LeaveReason::Rejected(r)) => match &rejection {
                Some(rj) => steam_lobby::rejection_message(rj, cap),
                None => steam_lobby::reject_message(r, cap),
            },
            Some(kmp_net::LeaveReason::Timeout) => steam_lobby::reject_message(kmp_net::RejectReason::HandshakeTimeout, cap),
            other => format!("Can't join ({other:?})"),
        };
        with(|s| {
            if let Some(a) = s.api.as_mut() {
                leave_as_client(a, joined);
            }
            s.joined = 0;
        });
        set_lobby_processing(rt, false);
        info!("steam: kmp join of lobby {joined:x} ended before the game joined ({reason:?}); lobby left");
        say(msg);
    }
    let close = with(|s| {
        let due = s.close_at != 0 && now >= s.close_at;
        if due {
            s.close_at = 0;
        }
        due
    });
    if close {
        let mut g = lock(&coop::NET);
        if matches!(g.as_ref().map(|n| &n.sess), Some(Sess::Client(_))) {
            if let Some(mut n) = g.take() {
                if let Sess::Client(c) = &mut n.sess {
                    c.close();
                }
            }
            drop(g);
            coop::session_closed();
            info!("steam: kmp client session closed");
        }
    }
}

// ------------------------------------------------------------------ protocol version

/// Sets `NetworkBigBoss.NetworkProtocolVersion` (the game's handshake reads it on both sides:
/// `SendClientHandshake` sends it, `RecvClientHandshake` compares) to a modded value, so a
/// vanilla game and a modded one refuse each other in the game's own handshake.
unsafe fn set_game_protocol(rt: &Runtime, v: Option<i32>) -> Result<(i32, i32), String> {
    let k = rt.class(ACS, "", "NetworkBigBoss").ok_or("NetworkBigBoss")?;
    let f = rt.field(k, "NetworkProtocolVersion").ok_or("NetworkProtocolVersion")?;
    let m = rt.api.module;
    let init = GetProcAddress(m, c"il2cpp_runtime_class_init".as_ptr() as *const u8);
    let set = GetProcAddress(m, c"il2cpp_field_static_set_value".as_ptr() as *const u8);
    if init.is_null() || set.is_null() {
        return Err("il2cpp_runtime_class_init / il2cpp_field_static_set_value missing".into());
    }
    // Run the static constructor first, or it would put the vanilla value back later.
    std::mem::transmute::<*const c_void, unsafe extern "C" fn(Ptr)>(init)(k);
    let mut before: i32 = 0;
    (rt.api.il2cpp_field_static_get_value)(f, &mut before as *mut i32 as *mut c_void);
    if VANILLA_PROTO.load(Ordering::Relaxed) == 0 {
        VANILLA_PROTO.store(before, Ordering::Relaxed);
    }
    let vanilla = VANILLA_PROTO.load(Ordering::Relaxed);
    let mut want = v.unwrap_or(kmp_net::wire::modded_game_proto(vanilla));
    std::mem::transmute::<*const c_void, unsafe extern "C" fn(Ptr, *mut c_void)>(set)(f, &mut want as *mut i32 as *mut c_void);
    let mut after: i32 = 0;
    (rt.api.il2cpp_field_static_get_value)(f, &mut after as *mut i32 as *mut c_void);
    GAME_PROTO.store(after, Ordering::Relaxed);
    Ok((before, after))
}

// ------------------------------------------------------------------ install

/// Installs the Steam-flow hooks (from coop::install, after the seam). All or nothing: a
/// partial Steam flow could put a modded player into a vanilla lobby.
pub unsafe fn install(rt: &Runtime) -> Vec<String> {
    struct H {
        image: &'static str,
        ns: &'static str,
        class: &'static str,
        method: &'static str,
        argc: i32,
        hook: usize,
        slot: &'static AtomicUsize,
    }
    let sw = |class, method, argc, hook: usize, slot| H { image: STEAMWORKS, ns: "Steamworks", class, method, argc, hook, slot };
    let gm = |class, method, argc, hook: usize, slot| H { image: ACS, ns: "", class, method, argc, hook, slot };
    let specs = [
        sw("SteamMatchmaking", "CreateLobby", 2, h_create as *const () as usize, &T_CREATE),
        sw("SteamMatchmaking", "JoinLobby", 1, h_join as *const () as usize, &T_JOIN),
        sw("SteamMatchmaking", "InviteUserToLobby", 2, h_invite as *const () as usize, &T_INVITE),
        sw("SteamFriends", "ActivateGameOverlayInviteDialog", 1, h_overlay as *const () as usize, &T_OVERLAY),
        gm("SteamPlatformManager", "OnLobbyCreated", 1, h_created as *const () as usize, &T_CREATED),
        gm("SteamPlatformManager", "OnLobbyEntered", 1, h_entered as *const () as usize, &T_ENTERED),
        gm("SteamPlatformManager", "OnLobbyDataUpdated", 1, h_data as *const () as usize, &T_DATA),
        gm("SteamPlatformManager", "OnP2PSessionRequested", 1, h_p2preq as *const () as usize, &T_P2PREQ),
        gm("Menu", "SetRemoteUserPanel", 2, h_panel as *const () as usize, &T_PANEL),
        gm("SteamPlatformManager", "OnP2PSessionFailed", 1, h_p2pfail as *const () as usize, &T_P2PFAIL),
    ];
    // Resolve everything first; hook only if all resolve.
    let mut ptrs = Vec::new();
    for s in specs.iter() {
        let p = rt.class(s.image, s.ns, s.class).and_then(|k| rt.method(k, s.method, s.argc)).and_then(|m| rt.method_pointer(m)).filter(|p| rt.in_module(*p));
        match p {
            Some(p) => ptrs.push(p),
            None => {
                error!("steam: {}.{}/{} not found; Steam lobby flow OFF", s.class, s.method, s.argc);
                return vec![];
            }
        }
    }
    let mut report = Vec::new();
    for (s, p) in specs.iter().zip(ptrs) {
        match crate::detour::hook(p, crate::mods::MULTIPLAYER, s.hook, s.slot) {
            Ok(h) => {
                let line = format!("{}.{} at GameAssembly+0x{:X} (stole {})", s.class, s.method, p - rt.base, h.stolen);
                info!("steam: hooked {line}");
                report.push(line);
            }
            Err(e) => {
                // Hooks already in place pass through (their state never leaves "not hosting").
                error!("steam: cannot hook {}.{}: {e}; Steam lobby flow OFF, protocol version left vanilla", s.class, s.method);
                return report;
            }
        }
    }
    match set_game_protocol(rt, None) {
        Ok((b, a)) => {
            info!("steam: NetworkBigBoss.NetworkProtocolVersion {b} -> {a} (0x{a:08X}); vanilla games fail the game's own handshake with us");
            report.push(format!("NetworkProtocolVersion {b} -> {a}"));
        }
        Err(e) => {
            error!("steam: NetworkProtocolVersion not set: {e}; Steam lobby flow OFF");
            return report;
        }
    }
    *lock(&ST) = Some(State::default());
    if crate::second_copy() {
        // Hooks stay in place as a guard; the lobby flow itself never runs here.
        GUARD.store(true, Ordering::Release);
        info!("steam: second copy: lobby flow OFF, guard ON (no real lobby is created, joined or left by this process)");
        report.push("steam guard (second copy)".into());
    } else {
        INSTALLED.store(true, Ordering::Release);
    }
    register_commands();
    report
}

// ------------------------------------------------------------------ ctl (test drivers)

fn err(e: impl Into<String>) -> Json {
    Json::obj().with("ok", false).with("error", e.into())
}

fn register_commands() {
    for c in [
        Command { name: "steamhost", main_thread: true, handler: cmd_steamhost, help: "{transport?: steam|udp, port?}: host through the game's own SteamPlatformManager.CreateLobby (real Steam lobby; udp = test transport swap)" },
        Command { name: "steamjoin", main_thread: true, handler: cmd_steamjoin, help: "{lobby (hex or dec), simulate?}: join through the game's JoinLobbyFromBoot (simulate: run OnLobbyEntered for it directly)" },
        Command { name: "steamleave", main_thread: true, handler: cmd_steamleave, help: "the game's own NetworkBigBoss.Disconnect (quit to menu; leaves the lobby through LeaveActiveLobby)" },
        Command { name: "lobby", main_thread: true, handler: cmd_lobby, help: "{lobby?}: read our lobby back from Steam (owner, member limit, members, tags) + Steam-flow counters" },
        Command { name: "protover", main_thread: true, handler: cmd_protover, help: "{v?}: NetworkBigBoss.NetworkProtocolVersion (get, or set for an isolation test)" },
        Command { name: "steamcheck", main_thread: true, handler: cmd_steamcheck, help: "load the ISteamNetworkingMessages flat API, self-check the message layout (no packet sent)" },
        Command { name: "invitetest", main_thread: true, handler: cmd_invitetest, help: "SteamPlatformManager.InviteUser(0): proves the synthetic->real lobby translation (invitee 0 = nobody)" },
    ] {
        ctl::register(c);
    }
}

fn parse_id(req: &Json, key: &str) -> Option<u64> {
    if let Some(n) = req.num(key).filter(|n| *n > 0.0 && *n < 9.0e15) {
        return Some(n as u64);
    }
    let s = req.str(key)?.trim();
    match s.strip_prefix("0x") {
        Some(h) => u64::from_str_radix(h, 16).ok(),
        None => s.parse::<u64>().ok(),
    }
}

fn cmd_steamhost(req: &Json) -> Json {
    let Some(sh) = crate::shared() else { return err("runtime not up") };
    if !enabled() {
        return err("Steam lobby flow not installed");
    }
    if lock(&coop::NET).is_some() {
        return err("a kmp session already exists");
    }
    let udp = req.str("transport") == Some("udp");
    if udp && !test_run() {
        return err("transport udp is for test profiles only");
    }
    let port = req.num("port").unwrap_or(47310.0) as u16;
    with(|s| s.test_udp = udp.then_some(port));
    unsafe {
        let Some(pm) = platform(&sh.rt) else { return err("SteamPlatformManager.Inst null") };
        // The menu's hosting routine runs with the router's NetworkBigBoss reference set; this
        // driver skips the menu, so set it the way coop `host` does when it is missing.
        let mut boss_set = false;
        if let Some(r) = coop::router(&sh.rt) {
            if sh.rt.get_field::<Ptr>(r, "_boss").filter(|p| !p.is_null()).is_none() {
                if let (Some(b), Some(a)) = (coop::static_obj(&sh.rt, "NetworkBigBoss", "get_Instance"), field_addr(&sh.rt, r, "_boss")) {
                    std::ptr::write_unaligned(a as *mut Ptr, b);
                    boss_set = true;
                }
            }
        }
        let r = invoke_inst(&sh.rt, pm, "CreateLobby", &mut []);
        info!("steam: steamhost: router _boss was null, set: {boss_set}");
        info!("steam: steamhost: SteamPlatformManager.CreateLobby() -> {r:?} (transport {})", if udp { "udp" } else { "steam" });
        Json::obj().with("create_lobby", format!("{r:?}")).with("transport", if udp { "udp" } else { "steam" })
    }
}

fn cmd_steamjoin(req: &Json) -> Json {
    let Some(sh) = crate::shared() else { return err("runtime not up") };
    if !enabled() {
        return err("Steam lobby flow not installed");
    }
    let Some(lobby) = parse_id(req, "lobby") else { return err("lobby id (hex 0x... or decimal string) required") };
    let simulate = req.bool("simulate").unwrap_or(false);
    unsafe {
        let Some(pm) = platform(&sh.rt) else { return err("SteamPlatformManager.Inst null") };
        if simulate {
            // The callback Steam would deliver after a successful JoinLobby.
            let mut ev = [0u8; 24];
            ev[0..8].copy_from_slice(&lobby.to_le_bytes());
            let resp = req.num("response").unwrap_or(1.0) as u32;
            ev[16..20].copy_from_slice(&resp.to_le_bytes());
            let r = invoke_inst(&sh.rt, pm, "OnLobbyEntered", &mut [ev.as_mut_ptr() as *mut c_void]);
            return Json::obj().with("simulated_enter", format!("{r:?}")).with("lobby", format!("{lobby:x}"));
        }
        let mut id = lobby;
        let r = invoke_inst(&sh.rt, pm, "JoinLobbyFromBoot", &mut [&mut id as *mut u64 as *mut c_void]);
        Json::obj().with("join_lobby_from_boot", format!("{r:?}")).with("lobby", format!("{lobby:x}"))
    }
}

fn cmd_steamleave(_: &Json) -> Json {
    let Some(sh) = crate::shared() else { return err("runtime not up") };
    unsafe {
        // What the game's quit-to-menu does: NetworkBigBoss.Disconnect -> UNetRouter.Disconnect
        // -> SteamPlatformManager.LeaveActiveLobby -> LeaveLobby(synthetic) -> our leave.
        let Some(b) = coop::static_obj(&sh.rt, "NetworkBigBoss", "get_Instance") else { return err("NetworkBigBoss null") };
        let r = invoke_inst(&sh.rt, b, "Disconnect", &mut [std::ptr::null_mut()]);
        Json::obj().with("game_disconnect", format!("{r:?}"))
    }
}

fn cmd_lobby(req: &Json) -> Json {
    let Some(sh) = crate::shared() else { return err("runtime not up") };
    let rt = &sh.rt;
    let mut j = Json::obj()
        .with("guard", guard())
        .with("guard_counts", GUARD_COUNTS.iter().map(|c| Json::from(c.load(Ordering::Relaxed))).collect::<Vec<_>>())
        .with("installed", enabled()).with("game_protocol", GAME_PROTO.load(Ordering::Relaxed)).with("vanilla_protocol", VANILLA_PROTO.load(Ordering::Relaxed));
    let hits: Vec<Json> = HIT_NAMES.iter().zip(HITS.iter()).map(|(n, c)| Json::obj().with("name", *n).with("calls", c.load(Ordering::Relaxed))).collect();
    j.set("hook_hits", hits);
    let want = parse_id(req, "lobby");
    with(|s| {
        ensure_api(s);
        let lobby = want.or(s.hosting.as_ref().map(|h| h.lobby)).or((s.joined != 0).then_some(s.joined));
        j.set("hosting", s.hosting.as_ref().map(|h| format!("{:x}", h.lobby)));
        j.set("hosting_members_seen", s.hosting.as_ref().map(|h| h.member_count() as i64));
        j.set("hosting_refused", s.hosting.as_ref().map(|h| h.refused_count() as i64));
        j.set("joined", (s.joined != 0).then(|| format!("{:x}", s.joined)));
        j.set("prejoin", s.prejoin.map(|p| format!("{:x}", p.0)));
        j.set("last_msg", s.last_msg.clone());
        j.set("last_invite", s.last_invite.map(|(a, b)| format!("{a:x} -> {b:x}")));
        let c = &s.c;
        j.set(
            "counters",
            Json::obj()
                .with("lobbies_created", c.lobbies_created)
                .with("create_cap_raised", c.create_cap_raised)
                .with("prejoin_refused", c.prejoin_refused)
                .with("prejoin_timeouts", c.prejoin_timeouts)
                .with("enter_refused", c.enter_refused)
                .with("enter_connected", c.enter_connected)
                .with("vanilla_p2p_refused", c.vanilla_p2p_refused)
                .with("vanilla_p2p_failures_ignored", c.vanilla_p2p_failures_ignored)
                .with("members_refused", c.members_refused)
                .with("invites_translated", c.invites_translated)
                .with("invites_dropped", c.invites_dropped)
                .with("panel_rewrites", c.panel_rewrites)
                .with("dialogs_shown", c.dialogs_shown)
                .with("dialog_fallbacks", c.dialog_fallbacks),
        );
        if let (Some(l), Some(a)) = (lobby, s.api.as_ref()) {
            let mut tags = Json::obj();
            for k in [steam_lobby::key::MOD, steam_lobby::key::PROTO, steam_lobby::key::BUILD, steam_lobby::key::VER, steam_lobby::key::GPROTO, steam_lobby::key::CAP, steam_lobby::key::MODS, steam_lobby::key::UDP] {
                tags.set(k, a.get_data(l, k));
            }
            j.set(
                "steam",
                Json::obj()
                    .with("lobby", format!("{l:x}"))
                    .with("owner", format!("{:x}", a.owner(l)))
                    .with("me", format!("{:x}", a.local_user()))
                    .with("member_limit", a.member_limit(l))
                    .with("members", a.members(l).iter().map(|m| Json::from(format!("{m:x}"))).collect::<Vec<_>>())
                    .with("tags", tags),
            );
        }
    });
    unsafe {
        if let Some(pm) = platform(rt) {
            let mut p = Json::obj();
            for f in ["inLobby", "lobbyHost", "LobbyProcessing"] {
                p.set(f, get_bool(rt, pm, f));
            }
            p.set("activeLobbyID", field_addr(rt, pm, "activeLobbyID").map(|a| format!("{:x}", std::ptr::read_unaligned(a as *const u64))));
            j.set("platform", p);
        }
    }
    j.set("status_line", status_text(false).map(|s| s.0));
    {
        let g = lock(&coop::NET);
        if let Some(n) = g.as_ref() {
            let t = match &n.sess {
                Sess::Host(h) => h.transport().kind(),
                Sess::Client(c) => c.transport().kind(),
            };
            j.set("transport", t);
            let st = match &n.sess {
                Sess::Host(h) => h.transport().steam().map(|t| t.stats().clone()),
                Sess::Client(c) => c.transport().steam().map(|t| t.stats().clone()),
            };
            if let Some(st) = st {
                j.set("steam_transport", format!("{st:?}"));
            }
        }
    }
    j
}

fn cmd_protover(req: &Json) -> Json {
    let Some(sh) = crate::shared() else { return err("runtime not up") };
    unsafe {
        match req.num("v") {
            Some(v) => match set_game_protocol(&sh.rt, Some(v as i32)) {
                Ok((b, a)) => Json::obj().with("before", b).with("after", a),
                Err(e) => err(e),
            },
            None => Json::obj().with("value", GAME_PROTO.load(Ordering::Relaxed)).with("vanilla", VANILLA_PROTO.load(Ordering::Relaxed)),
        }
    }
}

fn cmd_steamcheck(_: &Json) -> Json {
    match SteamApi::load() {
        Ok(api) => {
            let lc = api.layout_self_check(1234);
            Json::obj()
                .with("loaded", true)
                .with("local_steam_id", api.local_steam_id().map(|i| format!("{i:x}")))
                .with("session_request_callback", api.callback_registered)
                .with("send_buffer_raised", api.send_buffer_raised)
                .with("layout_self_check", format!("{lc:?} (size_ok, data_nonnull, identity_ok)"))
        }
        Err(e) => err(format!("{e}")),
    }
}

fn cmd_invitetest(_: &Json) -> Json {
    let Some(sh) = crate::shared() else { return err("runtime not up") };
    unsafe {
        let Some(pm) = platform(&sh.rt) else { return err("SteamPlatformManager.Inst null") };
        let mut who: u64 = 0;
        let r = invoke_inst(&sh.rt, pm, "InviteUser", &mut [&mut who as *mut u64 as *mut c_void]);
        let last = with(|s| s.last_invite);
        Json::obj().with("invite_user", format!("{r:?}")).with("translated", last.map(|(a, b)| format!("{a:x} -> {b:x}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lobby_ids_parse_hex_and_decimal() {
        let j = Json::obj().with("lobby", "0x186000012345678");
        assert_eq!(parse_id(&j, "lobby"), Some(0x186000012345678));
        let j = Json::obj().with("lobby", "109775241010521720");
        assert_eq!(parse_id(&j, "lobby"), Some(109775241010521720));
        assert_eq!(parse_id(&Json::obj().with("lobby", "zz"), "lobby"), None);
    }

    #[test]
    fn only_real_id_p2p_failures_are_swallowed() {
        let real = 0x0110_0001_04b3_ad90;
        assert!(swallow_p2p_failure(true, real));
        assert!(!swallow_p2p_failure(false, real), "flow off: vanilla behaviour");
        assert!(!swallow_p2p_failure(true, 0), "0 is our own fallback modal");
        assert!(!swallow_p2p_failure(true, 0x0110_0001_7E00_0002), "a kmp peer's failure reaches the game");
    }

    #[test]
    fn synthetic_lobby_without_a_real_one_is_dropped() {
        *lock(&ST) = Some(State::default());
        assert_eq!(real_lobby_for(coop::FAKE_LOBBY), None);
        assert_eq!(real_lobby_for(0x0186_0000_0000_0042), Some(0x0186_0000_0000_0042));
        with(|s| s.joined = 0x0186_0000_0000_0077);
        assert_eq!(real_lobby_for(coop::FAKE_LOBBY), Some(0x0186_0000_0000_0077));
        with(|s| s.hosting = Some(HostLobby::new(0x0186_0000_0000_0099, 1, 4, true)));
        assert_eq!(real_lobby_for(coop::FAKE_LOBBY), Some(0x0186_0000_0000_0099));
    }
}
