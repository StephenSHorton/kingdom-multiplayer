"""Validate Crownkit content packs (docs/design/PACKS.md).

Schema-level gate for packs/<id>/ (repo source) and mods/<id>/ (exported) folders: the manifest,
the content entries, the Mint spec sources the validator can check without art (timing, emit
points, references, fire rate), the TOML subset the in-game parser reads, and any PNGs that
exist. It is not the pixel critic set: palette, near-copy hashes, body_map coverage and the 1x
size budget are Mint's critics (SPRITE-STUDIO S6) and need the catalog.

    python -I tools/validate_packs.py [PACK_DIR ...] [--strict] [--json]
    python -I tools/validate_packs.py --self-test

With no PACK_DIR it checks every folder under packs/. Exit 0 = no errors. --strict also turns
unresolved values (probe:...) into errors, as an export must. Standard library only.
"""
import argparse
import json
import math
import os
import re
import shutil
import struct
import sys
import tempfile
import tomllib
import zlib
from fractions import Fraction

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

# SteedType names 0-45 (research/STEED-PREFABS.md section 1). INVALID and Total are not steeds.
STEED_TYPES = frozenset(
    "Bear P1Griffin Lizard Reindeer Spookyhorse Stag Unicorn P1Warhorse P1Default P2Default "
    "HorseStamina HorseBurst HorseFast P1Wolf Trap Barrier Bloodstained P2Wolf P2Griffin "
    "P2Warhorse P2Stag Gullinbursti Sleipnir Reindeer_Norselands CatCart Kelpie DayNight "
    "P2Kelpie P2Reindeer_Norselands Hippocampus Cerberus Spider TheChariotDay TheChariotNight "
    "Pegasus Donkey MolossianHound Chimera RainbowPony Camel Crocodile LargeBlackCat Scarab "
    "Scorpion ChariotEgypt SkeletonHorse".split())
PROBE_VALUES = {"probe:spit_ability"}
# Steed colour fields a pack may set ([look]); each feeds one _Recolor channel (STEED-PREFABS 9).
LOOK_COLOURS = ("coat_color", "mane_color", "coat_color2")
HEX_COLOUR = re.compile(r"#[0-9a-f]{6}")

ID_RE = re.compile(r"^[a-z][a-z0-9_-]{0,47}$")
KEY_RE = re.compile(r"^[a-z][a-z0-9_]{0,47}$")
SEMVER_RE = re.compile(r"^\d+\.\d+\.\d+$")
VERREQ_RE = re.compile(r"^(>=|=)\d+\.\d+\.\d+$")
BARE_KEY_RE = re.compile(r"^[A-Za-z0-9_-]+$")

# Ids are derived from the sorted (mod id, content key) list on every peer (ECOSYSTEM 2.5.3),
# never written in a pack.
RESERVED_KEYS = {"steed_type", "steedtype", "net_id", "netid", "sync_id", "syncid", "pool_id",
                 "prefab_path", "fixed_id", "type_id"}

MANIFEST_REQUIRED = {"id": str, "name": str, "version": str, "api": int, "kind": str,
                     "multiplayer": str}
MANIFEST_OPTIONAL = {"dev": bool, "affects_gameplay": bool, "dependencies": dict,
                     "provides": list, "contract": str, "hooks_replace": list}
CODE_ONLY = ("provides", "contract", "hooks_replace")
MULTIPLAYER = ("client_required", "host_only", "local_only")
API_VERSIONS = (1,)

# Steed fields a pack may scale (multipliers of the base prefab's value) or set (bools).
STEED_STAT_MULS = {"walk_speed", "run_speed", "forest_speed_multiplier", "walk_stamina_rate",
                   "run_stamina_rate", "glide_stamina_rate", "stand_stamina_rate",
                   "reserve_stamina", "rearing_duration", "rearing_cooldown", "eat_duration",
                   "well_fed_duration", "tired_duration", "wander_range"}
STEED_STAT_BOOLS = {"can_eat", "only_eats_at_night", "attracts_deer"}
PROJECTILE_BASES = ("arrow", "fire_arrow")
PROJECTILE_STATS = {"hit_damage": int, "perfect_damage_multiplier": int, "speed_px": int,
                    "can_bounce": bool}
# The loader's limits (gun.rs parse_projectile): outside them the whole pack is refused.
PROJECTILE_RANGES = {"hit_damage": (0, 1000), "speed_px": (32, 2048)}
MOUNTS = ("rider_offset_anchor", "passenger")
SUPPORTED_TYPES = ("steed", "projectile")
LATER_TYPES = ("critter", "enemy", "effect", "building")

ABILITY_KINDS = ("mounted_gun",)
# Required sequences per weapon (SPRITE-STUDIO 2.5): name -> loops?
WEAPONS = {
    "chain_gun": {"rest": True, "spin_up": False, "fire": True, "spin_down": False,
                  "overheat": True},
    "artillery": {"rest": True, "brace": False, "fire": False, "reload": False},
    "missile_rack": {"rest": True, "rack_raise": False, "launch": False, "rack_lower": False,
                     "reload": False},
}
FIRE_SEQUENCE = {"chain_gun": "fire", "artillery": "fire", "missile_rack": "launch"}
FIRE_ROLE = {"chain_gun": "muzzle", "artillery": "shell", "missile_rack": "exhaust"}
EMIT_ROLES = ("muzzle", "exhaust", "shell", "vent", "flash")
# Key intervals are whole multiples of the game's own frame times (SPRITE-STUDIO 2.5).
TICK_HZ = (4, 6, 8, 10, 12, 15, 30, 60)
ASSET_KINDS = ("weapon_layer", "projectile", "effect", "body")
MAX_CANVAS = 256


class Report:
    def __init__(self):
        self.items = []

    def err(self, path, msg):
        self.items.append(("error", path, msg))

    def warn(self, path, msg):
        self.items.append(("warn", path, msg))

    @property
    def errors(self):
        return [i for i in self.items if i[0] == "error"]

    @property
    def warnings(self):
        return [i for i in self.items if i[0] == "warn"]


def rel(path):
    try:
        return os.path.relpath(path, ROOT).replace("\\", "/")
    except ValueError:
        return path.replace("\\", "/")


# ---------------------------------------------------------------- TOML subset

def lint_subset(text, path, rep, allow_int_arrays):
    """The in-game parser (crates/kmp-loader/src/config.rs) reads one key = value per line,
    [section] headers, double-quoted strings and single-line string arrays. Mint sources may
    also hold single-line integer arrays (points, sizes, key ticks)."""
    ok = True
    for n, raw in enumerate(text.splitlines(), 1):
        line = _strip_comment(raw).strip()
        if not line:
            continue
        where = f"{path}:{n}"
        if line.startswith("[["):
            rep.err(where, "arrays of tables ([[...]]) are not in the pack TOML subset")
            ok = False
            continue
        if line.startswith("["):
            if not line.endswith("]") or not all(BARE_KEY_RE.match(p) for p in line[1:-1].split(".")):
                rep.err(where, "bad section header")
                ok = False
            continue
        if "=" not in line:
            rep.err(where, "expected key = value on one line")
            ok = False
            continue
        key, val = (s.strip() for s in line.split("=", 1))
        if not BARE_KEY_RE.match(key):
            rep.err(where, f"key '{key}' must be a bare key (no dots or quotes)")
            ok = False
        if '"""' in val or "'''" in val:
            rep.err(where, "multi-line strings are not in the pack TOML subset")
            ok = False
        elif val.startswith("'"):
            rep.err(where, "use double-quoted strings")
            ok = False
        elif "{" in _outside_strings(val):
            rep.err(where, "inline tables are not in the pack TOML subset")
            ok = False
        elif "\\" in val:
            rep.err(where, "escapes (backslashes) are not in the pack TOML subset")
            ok = False
        elif not val.startswith("[") and not _scalar_ok(val):
            rep.err(where, "value must be true, false, a double-quoted string, a decimal integer "
                           "or a finite float written with a '.' (the in-game parser's scalars)")
            ok = False
        elif val.startswith("["):
            if not val.endswith("]"):
                rep.err(where, "arrays must open and close on one line")
                ok = False
                continue
            items = [p.strip() for p in val[1:-1].split(",") if p.strip()]
            strs = all(p.startswith('"') and p.endswith('"') for p in items)
            ints = all(re.fullmatch(r"-?\d+", p) for p in items)
            if not (strs or (allow_int_arrays and ints)):
                kinds = "strings or integers" if allow_int_arrays else "strings"
                rep.err(where, f"arrays here may only hold {kinds}")
                ok = False
    return ok


INT_RE = re.compile(r"^[+-]?\d[\d_]*$")
FLOAT_RE = re.compile(r"^[+-]?\d[\d_]*\.\d[\d_]*([eE][+-]?\d+)?$")


def _scalar_ok(val):
    """Mirrors parse_value in crates/kmp-loader/src/config.rs: bool, quoted string, decimal
    integer, or a finite float that contains a '.' (so no hex, no 1e3, no inf or nan)."""
    if val in ("true", "false"):
        return True
    if len(val) >= 2 and val[0] == '"' and val[-1] == '"' and '"' not in val[1:-1]:
        return True
    return bool(INT_RE.match(val) or FLOAT_RE.match(val))


def _strip_comment(s):
    in_str = False
    for i, c in enumerate(s):
        if c == '"':
            in_str = not in_str
        elif c == "#" and not in_str:
            return s[:i]
    return s


def _outside_strings(s):
    out, in_str = [], False
    for c in s:
        if c == '"':
            in_str = not in_str
        elif not in_str:
            out.append(c)
    return "".join(out)


def load_toml(path, rep, allow_int_arrays):
    try:
        with open(path, "rb") as f:
            raw = f.read()
    except OSError as e:
        rep.err(rel(path), f"cannot read: {e}")
        return None
    try:
        text = raw.decode("utf-8")
    except UnicodeDecodeError:
        rep.err(rel(path), "not UTF-8")
        return None
    if not lint_subset(text, rel(path), rep, allow_int_arrays):
        return None
    try:
        data = tomllib.loads(text)
    except tomllib.TOMLDecodeError as e:
        rep.err(rel(path), f"TOML: {e}")
        return None
    _check_reserved(data, rel(path), rep)
    return data


def _check_reserved(node, path, rep, prefix=""):
    if isinstance(node, dict):
        for k, v in node.items():
            if k.lower() in RESERVED_KEYS:
                rep.err(path, f"'{prefix}{k}': ids are assigned from the sorted (mod id, content "
                              f"key) list, never written in a pack (ECOSYSTEM 2.5.3)")
            _check_reserved(v, path, rep, f"{prefix}{k}.")


# ---------------------------------------------------------------- field helpers

def _get(table, key, typ, path, rep, where, required=True):
    if not isinstance(table, dict):
        rep.err(path, f"[{where}] must be a table")
        return None
    if key not in table:
        if required:
            rep.err(path, f"[{where}] missing '{key}'")
        return None
    v = table[key]
    if typ is float:
        ok = isinstance(v, (int, float)) and not isinstance(v, bool) and math.isfinite(v)
    elif typ is int:
        ok = isinstance(v, int) and not isinstance(v, bool)
    else:
        ok = isinstance(v, typ)
    if not ok:
        rep.err(path, f"[{where}] '{key}' must be {typ.__name__}")
        return None
    return v


def _unknown(table, allowed, path, rep, where):
    if isinstance(table, dict):
        for k in table:
            if k not in allowed:
                rep.err(path, f"[{where}] unknown field '{k}'")


def _exact(v):
    """A TOML number as an exact fraction (floats by their decimal spelling)."""
    return Fraction(v) if isinstance(v, int) else Fraction(repr(v))


def _int_pair(v, path, rep, what, positive=False):
    if not (isinstance(v, list) and len(v) == 2 and all(isinstance(x, int) and not isinstance(x, bool) for x in v)):
        rep.err(path, f"{what} must be two whole numbers")
        return None
    if positive and (v[0] <= 0 or v[1] <= 0):
        rep.err(path, f"{what} must be positive")
        return None
    return v


# ---------------------------------------------------------------- manifest

def check_manifest(pack, rep):
    path = os.path.join(pack, "mod.toml")
    if not os.path.isfile(path):
        rep.err(rel(pack), "missing mod.toml")
        return None
    m = load_toml(path, rep, allow_int_arrays=False)
    if m is None:
        return None
    p = rel(path)
    for k in m:
        if k not in MANIFEST_REQUIRED and k not in MANIFEST_OPTIONAL:
            rep.err(p, f"unknown manifest field '{k}' (ECOSYSTEM 2.7 set only)")
    for k, t in MANIFEST_REQUIRED.items():
        if k not in m:
            rep.err(p, f"missing '{k}'")
        elif not isinstance(m[k], t) or isinstance(m[k], bool) != (t is bool):
            rep.err(p, f"'{k}' must be {t.__name__}")
    for k, t in MANIFEST_OPTIONAL.items():
        if k in m and not isinstance(m[k], t):
            rep.err(p, f"'{k}' must be {t.__name__}")
    mid = m.get("id")
    if isinstance(mid, str):
        if not ID_RE.match(mid):
            rep.err(p, f"id '{mid}' must match {ID_RE.pattern}")
        if os.path.basename(os.path.normpath(pack)) != mid:
            rep.err(p, f"id '{mid}' must equal the pack folder name")
    if isinstance(m.get("version"), str) and not SEMVER_RE.match(m["version"]):
        rep.err(p, "version must be MAJOR.MINOR.PATCH")
    if isinstance(m.get("api"), int) and m["api"] not in API_VERSIONS:
        rep.err(p, f"api {m['api']} is not supported (supported: {API_VERSIONS})")
    if "kind" in m and m["kind"] != "data":
        rep.err(p, "a content pack has kind = \"data\" (code mods are compiled in, ECOSYSTEM 2.1)")
    if m.get("kind") == "data":
        for k in CODE_ONLY:
            if k in m:
                rep.err(p, f"'{k}' is for code mods only")
    if "multiplayer" in m and m["multiplayer"] not in MULTIPLAYER:
        rep.err(p, f"multiplayer must be one of {', '.join(MULTIPLAYER)}")
    deps = m.get("dependencies", {})
    if isinstance(deps, dict):
        for dep, req in deps.items():
            if not ID_RE.match(dep):
                rep.err(p, f"dependency id '{dep}' must match {ID_RE.pattern}")
            if not (isinstance(req, str) and VERREQ_RE.match(req)):
                rep.err(p, f"dependency '{dep}' needs \">=X.Y.Z\" or \"=X.Y.Z\"")
    return m


# ---------------------------------------------------------------- Mint spec sources

def check_spec(pack, ref, rep, want_kind):
    """Checks a src/ spec named by a content entry; returns (spec, sequences) or None."""
    path = os.path.normpath(os.path.join(pack, ref))
    p = rel(path)
    if not ref.startswith("src/") or not ref.endswith(".toml") or ".." in ref.replace("\\", "/").split("/"):
        rep.err(p, f"spec reference '{ref}' must be a src/*.toml path inside the pack")
        return None
    if not os.path.isfile(path):
        rep.err(p, "spec file is missing")
        return None
    s = load_toml(path, rep, allow_int_arrays=True)
    if s is None:
        return None
    _unknown(s, {"asset", "references", "runtime", "sequence", "emit", "review", "body_map",
                 "parts", "palette", "targets", "patches", "rig"}, p, rep, "spec")
    a = s.get("asset")
    if not isinstance(a, dict):
        rep.err(p, "missing [asset]")
        return None
    _unknown(a, {"id", "kind", "ppu", "canvas", "pivot", "mount", "donor"}, p, rep, "asset")
    aid = _get(a, "id", str, p, rep, "asset")
    if aid is not None and os.path.splitext(os.path.basename(path))[0] != aid:
        rep.err(p, f"asset id '{aid}' must equal the file name")
    kind = _get(a, "kind", str, p, rep, "asset")
    if kind is not None and kind not in ASSET_KINDS:
        rep.err(p, f"asset kind must be one of {', '.join(ASSET_KINDS)}")
    if kind is not None and want_kind and kind != want_kind:
        rep.err(p, f"asset kind is '{kind}', the entry needs '{want_kind}'")
    ppu = _get(a, "ppu", int, p, rep, "asset")
    if ppu is not None and ppu != 32:
        rep.err(p, "ppu must be 32 (the game's pixel scale, CLAUDE.md)")
    canvas = _int_pair(a.get("canvas"), p, rep, "[asset] canvas", positive=True)
    if canvas and max(canvas) > MAX_CANVAS:
        rep.err(p, f"[asset] canvas larger than {MAX_CANVAS} px")
    pivot = _int_pair(a.get("pivot"), p, rep, "[asset] pivot")
    if canvas and pivot and not (0 <= pivot[0] < canvas[0] and 0 <= pivot[1] < canvas[1]):
        rep.err(p, "[asset] pivot must lie inside the canvas")
    if kind == "weapon_layer":
        mount = _get(a, "mount", str, p, rep, "asset")
        if mount is not None and mount not in MOUNTS:
            rep.err(p, f"[asset] mount must be one of {', '.join(MOUNTS)}")
    donor = a.get("donor")
    if donor is None:
        refs = s.get("references")
        if not isinstance(refs, dict):
            rep.err(p, "an asset with no donor needs [references] (SPRITE-STUDIO 2.4)")
        else:
            _unknown(refs, {"scale", "colour", "motion"}, p, rep, "references")
            for role in ("scale", "colour", "motion"):
                v = refs.get(role)
                if not (isinstance(v, list) and v and all(isinstance(x, str) and x for x in v)):
                    rep.err(p, f"[references] needs at least one '{role}' reference")
            for x in refs.get("motion", []) if isinstance(refs.get("motion"), list) else []:
                if isinstance(x, str) and not re.fullmatch(r"(code|clip):[^@\s]+(@[a-z]+)?", x):
                    rep.err(p, f"motion reference '{x}' must be code:<name>[@role] or clip:<name>[@role]")
    elif not isinstance(donor, str) or not donor:
        rep.err(p, "[asset] donor must be a name")
    rt = s.get("runtime")
    if isinstance(rt, dict):
        _unknown(rt, {"recolour", "sorting"}, p, rep, "runtime")
        if "recolour" in rt and rt["recolour"] != "off":
            rep.err(p, "[runtime] recolour must be \"off\" until the recolour key rule is decoded (decision 24)")
    for bad in ("filter", "mipmaps", "filter_mode"):
        for tbl in (a, rt or {}):
            if bad in tbl:
                rep.err(p, f"'{bad}' is not settable: sprites are point-filtered with no mipmaps")
    emits = check_emits(s.get("emit", {}), p, rep)
    seqs = check_sequences(s.get("sequence"), emits, p, rep)
    return {"path": path, "spec": s, "kind": kind, "canvas": canvas, "pivot": pivot,
            "sequences": seqs, "emits": emits}


def check_emits(table, p, rep):
    out = {}
    if not isinstance(table, dict):
        rep.err(p, "[emit] must hold [emit.<name>] tables")
        return out
    for name, e in table.items():
        w = f"emit.{name}"
        if not KEY_RE.match(name):
            rep.err(p, f"emit name '{name}' must match {KEY_RE.pattern}")
        if not isinstance(e, dict):
            rep.err(p, f"[{w}] must be a table")
            continue
        _unknown(e, {"role", "part", "at", "dir"}, p, rep, w)
        role = _get(e, "role", str, p, rep, w)
        if role is not None and role not in EMIT_ROLES:
            rep.err(p, f"[{w}] role must be one of {', '.join(EMIT_ROLES)}")
        _get(e, "part", str, p, rep, w)
        _int_pair(e.get("at"), p, rep, f"[{w}] at")
        d = _int_pair(e.get("dir"), p, rep, f"[{w}] dir")
        if d and d == [0, 0]:
            rep.err(p, f"[{w}] dir must not be (0, 0)")
        out[name] = role
    return out


def check_sequences(table, emits, p, rep):
    out = {}
    if not isinstance(table, dict) or not table:
        rep.err(p, "needs at least one [sequence.<state>]")
        return out
    for name, sq in table.items():
        w = f"sequence.{name}"
        if not isinstance(sq, dict):
            rep.err(p, f"[{w}] must be a table")
            continue
        _unknown(sq, {"loop", "tick_hz", "length_ticks", "keys", "emit"}, p, rep, w)
        loop = _get(sq, "loop", bool, p, rep, w)
        hz = _get(sq, "tick_hz", int, p, rep, w)
        if hz is not None and hz not in TICK_HZ:
            rep.err(p, f"[{w}] tick_hz {hz} is not a game frame rate ({', '.join(map(str, TICK_HZ))})")
        length = _get(sq, "length_ticks", int, p, rep, w)
        if length is not None and length <= 0:
            rep.err(p, f"[{w}] length_ticks must be positive")
        keys = sq.get("keys")
        if not (isinstance(keys, list) and keys and all(isinstance(k, int) and not isinstance(k, bool) for k in keys)):
            rep.err(p, f"[{w}] keys must be a non-empty list of whole ticks")
            continue
        if keys[0] != 0:
            rep.err(p, f"[{w}] the first key must be at tick 0")
        if any(b <= a for a, b in zip(keys, keys[1:])):
            rep.err(p, f"[{w}] keys must strictly increase")
        if length is not None and keys[-1] >= length:
            rep.err(p, f"[{w}] every key must be before length_ticks")
        em = sq.get("emit", [""] * len(keys))
        if not (isinstance(em, list) and len(em) == len(keys) and all(isinstance(x, str) for x in em)):
            rep.err(p, f"[{w}] emit must list one name (or \"\") per key")
            em = [""] * len(keys)
        for x in em:
            if x and x not in emits:
                rep.err(p, f"[{w}] emit '{x}' is not a defined [emit.{x}]")
        out[name] = {"loop": loop, "hz": hz, "length": length, "keys": keys, "emit": em}
    return out


# ---------------------------------------------------------------- content entries

def check_entry(pack, path, rep, strict):
    e = load_toml(path, rep, allow_int_arrays=False)
    if e is None:
        return None
    p = rel(path)
    entry = e.get("entry")
    if not isinstance(entry, dict):
        rep.err(p, "missing [entry]")
        return None
    _unknown(entry, {"key", "type", "name"}, p, rep, "entry")
    key = _get(entry, "key", str, p, rep, "entry")
    if key is not None:
        if not KEY_RE.match(key):
            rep.err(p, f"content key '{key}' must match {KEY_RE.pattern}")
        if os.path.splitext(os.path.basename(path))[0] != key:
            rep.err(p, f"content key '{key}' must equal the file name")
    typ = _get(entry, "type", str, p, rep, "entry")
    _get(entry, "name", str, p, rep, "entry")
    if typ in LATER_TYPES:
        rep.err(p, f"type '{typ}' is not in the pack schema yet (ECOSYSTEM mods 5-7)")
        return None
    if typ is not None and typ not in SUPPORTED_TYPES:
        rep.err(p, f"type must be one of {', '.join(SUPPORTED_TYPES)}")
        return None
    info = {"key": key, "type": typ, "path": path, "data": e}
    if typ == "steed":
        _unknown(e, {"entry", "base", "look", "stats", "power", "ability"}, p, rep, "steed file")
        check_steed(pack, e, p, rep, strict, info)
    elif typ == "projectile":
        _unknown(e, {"entry", "base", "look", "stats"}, p, rep, "projectile file")
        check_projectile(pack, e, p, rep, info)
    return info


def _steed_name(v, p, rep, where, strict, allow_probe):
    if v in STEED_TYPES:
        return
    if allow_probe and v in PROBE_VALUES:
        (rep.err if strict else rep.warn)(p, f"{where} = \"{v}\" is unresolved (a live probe picks it)")
        return
    rep.err(p, f"{where} must be a SteedType name (research/STEED-PREFABS.md section 1)")


def check_steed(pack, e, p, rep, strict, info):
    base = e.get("base")
    _unknown(base, {"prefab"}, p, rep, "base")
    prefab = _get(base, "prefab", str, p, rep, "base")
    if prefab is not None:
        _steed_name(prefab, p, rep, "[base] prefab", strict, allow_probe=True)
    look = e.get("look")
    _unknown(look, {"body", "weapon_layer", "mount", "weapon_recolour", "recolor_to_coat_of_arms"} | set(LOOK_COLOURS), p, rep, "look")
    body = _get(look, "body", str, p, rep, "look")
    if body is not None:
        _steed_name(body, p, rep, "[look] body", strict, allow_probe=False)
    # Body recolour (decision 19; key rule in research/STEED-PREFABS.md section 9): the Steed's own
    # colour fields, written on the clone before Awake hands them to the renderer.
    if isinstance(look, dict):
        for k in LOOK_COLOURS:
            v = look.get(k)
            if v is not None and not (isinstance(v, str) and HEX_COLOUR.fullmatch(v)):
                rep.err(p, f"[look] {k} must be a colour \"#rrggbb\" (taken from the game's own colours)")
        coa = look.get("recolor_to_coat_of_arms")
        if coa is not None and not isinstance(coa, bool):
            rep.err(p, "[look] recolor_to_coat_of_arms must be true or false")
    layer = _get(look, "weapon_layer", str, p, rep, "look", required=False)
    if layer is not None:
        mount = _get(look, "mount", str, p, rep, "look")
        if mount is not None and mount not in MOUNTS:
            rep.err(p, f"[look] mount must be one of {', '.join(MOUNTS)}")
        rc = _get(look, "weapon_recolour", str, p, rep, "look")
        if rc is not None and rc != "off":
            rep.err(p, "[look] weapon_recolour must be \"off\" until the recolour key rule is decoded (decision 24)")
        spec = check_spec(pack, layer, rep, "weapon_layer")
        info["layer"] = spec
        if spec and mount and isinstance(spec["spec"].get("asset"), dict):
            if spec["spec"]["asset"].get("mount") not in (None, mount):
                rep.err(p, "[look] mount differs from the weapon layer's [asset] mount")
    stats = e.get("stats", {})
    if isinstance(stats, dict):
        for k, v in stats.items():
            if k in STEED_STAT_MULS:
                if not (isinstance(v, (int, float)) and not isinstance(v, bool) and 0 < v <= 10):
                    rep.err(p, f"[stats] {k} is a multiplier of the base value: a number in (0, 10]")
            elif k in STEED_STAT_BOOLS:
                if not isinstance(v, bool):
                    rep.err(p, f"[stats] {k} must be true or false")
            else:
                rep.err(p, f"[stats] '{k}' is not a tunable steed field")
    else:
        rep.err(p, "[stats] must be a table")
    power = e.get("power")
    _unknown(power, {"power_weight"}, p, rep, "power")
    pw = _get(power, "power_weight", float, p, rep, "power")
    if pw is not None and pw < 0:
        rep.err(p, "[power] power_weight must be >= 0")
    ab = e.get("ability")
    if ab is not None:
        check_ability(ab, p, rep, info)


def check_ability(ab, p, rep, info):
    if not isinstance(ab, dict):
        rep.err(p, "[ability] must be a table")
        return
    kind = _get(ab, "kind", str, p, rep, "ability")
    if kind is None:
        return
    if kind not in ABILITY_KINDS:
        rep.err(p, f"ability kind '{kind}' is not a first-party kind ({', '.join(ABILITY_KINDS)})")
        return
    _unknown(ab, {"kind", "weapon", "projectile", "fire_rate", "range_px", "overheat_after_s",
                  "cool_s", "reload_s", "splash_px"}, p, rep, "ability")
    weapon = _get(ab, "weapon", str, p, rep, "ability")
    if weapon is not None and weapon not in WEAPONS:
        rep.err(p, f"weapon must be one of {', '.join(WEAPONS)}")
        weapon = None
    info["projectile_ref"] = _get(ab, "projectile", str, p, rep, "ability")
    rate = _get(ab, "fire_rate", float, p, rep, "ability")
    if rate is not None and not 0 < rate <= 60:
        rep.err(p, "[ability] fire_rate must be positive, at most 60")
        rate = None
    rng = _get(ab, "range_px", int, p, rep, "ability")
    if rng is not None and not 0 < rng <= 2048:
        rep.err(p, "[ability] range_px must be positive, at most 2048")
    if weapon == "chain_gun":
        for k in ("overheat_after_s", "cool_s"):
            v = _get(ab, k, float, p, rep, "ability")
            if v is not None and not 0 < v <= 600:
                rep.err(p, f"[ability] {k} must be positive, at most 600")
    if "layer" not in info:
        rep.err(p, "a mounted_gun steed needs [look] weapon_layer")
        return
    spec = info["layer"]
    if not spec or weapon is None:
        return
    sp = rel(spec["path"])
    seqs = spec["sequences"]
    for name, loops in WEAPONS[weapon].items():
        if name not in seqs:
            rep.err(sp, f"{weapon} needs [sequence.{name}] (SPRITE-STUDIO 2.5)")
        elif seqs[name]["loop"] is not None and seqs[name]["loop"] != loops:
            rep.err(sp, f"[sequence.{name}] loop must be {str(loops).lower()} for {weapon}")
    fire = seqs.get(FIRE_SEQUENCE[weapon])
    if not fire:
        return
    fired = [x for x in fire["emit"] if x]
    if not fired:
        rep.err(sp, f"[sequence.{FIRE_SEQUENCE[weapon]}] has no emit key")
        return
    for x in fired:
        if spec["emits"].get(x) not in (None, FIRE_ROLE[weapon]):
            rep.err(sp, f"fire key emits '{x}', which is not a {FIRE_ROLE[weapon]} point")
    if weapon == "chain_gun":
        repeats = any(a == b for a, b in zip(fired, fired[1:] + fired[:1]))
        if len(set(fired)) != 2 or repeats:
            rep.err(sp, "chain_gun fire must alternate between two muzzle points (SPRITE-STUDIO 2.5)")
    if rate is not None and fire["hz"] and fire["length"]:
        if fire["loop"]:
            actual = Fraction(len(fired) * fire["hz"], fire["length"])
            if actual != _exact(rate):
                rep.err(p, f"[ability] fire_rate {rate} differs from the fire sequence's "
                           f"{len(fired)} emit keys per {fire['length']} ticks at {fire['hz']} Hz "
                           f"= {actual} per second (decision 25)")
        else:
            rep.warn(p, "fire sequence is one-shot: fire_rate is not cross-checked")


def check_projectile(pack, e, p, rep, info):
    base = e.get("base")
    _unknown(base, {"prefab"}, p, rep, "base")
    prefab = _get(base, "prefab", str, p, rep, "base")
    if prefab is not None and prefab not in PROJECTILE_BASES:
        rep.err(p, f"[base] prefab must be one of {', '.join(PROJECTILE_BASES)}")
    look = e.get("look")
    _unknown(look, {"sprite", "impact"}, p, rep, "look")
    sprite = _get(look, "sprite", str, p, rep, "look")
    if sprite is not None:
        info["layer"] = check_spec(pack, sprite, rep, "projectile")
    if isinstance(look, dict) and "impact" in look:
        impact = _get(look, "impact", str, p, rep, "look")
        if impact is not None:
            info["impact"] = check_spec(pack, impact, rep, "effect")
            seqs = (info["impact"] or {}).get("sequences") or {}
            if any(q["loop"] for q in seqs.values()):
                rep.err(p, "[look] impact must play once (loop = false)")
    stats = e.get("stats", {})
    if isinstance(stats, dict):
        for k, v in stats.items():
            t = PROJECTILE_STATS.get(k)
            if t is None:
                rep.err(p, f"[stats] '{k}' is not a tunable projectile field")
            elif not isinstance(v, t) or (t is int and (isinstance(v, bool) or v < 0)):
                rep.err(p, f"[stats] {k} must be {'a whole number >= 0' if t is int else 'true or false'}")
            elif k in PROJECTILE_RANGES and not PROJECTILE_RANGES[k][0] <= v <= PROJECTILE_RANGES[k][1]:
                rep.err(p, f"[stats] {k} must be in {PROJECTILE_RANGES[k][0]}..{PROJECTILE_RANGES[k][1]}")


# ---------------------------------------------------------------- PNG

def read_png(path):
    """Returns (width, height, colour type, bit depth, rows of RGBA tuples or None)."""
    with open(path, "rb") as f:
        data = f.read()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError("not a PNG")
    pos, ihdr, idat = 8, None, b""
    while pos < len(data):
        n, typ = struct.unpack(">I4s", data[pos:pos + 8])
        if pos + 12 + n > len(data):
            raise ValueError(f"truncated {typ.decode('latin-1')} chunk")
        body = data[pos + 8:pos + 8 + n]
        if zlib.crc32(typ + body) != struct.unpack(">I", data[pos + 8 + n:pos + 12 + n])[0]:
            raise ValueError(f"bad CRC in {typ.decode('latin-1')}")
        if typ == b"IHDR":
            ihdr = struct.unpack(">IIBBBBB", body)
        elif typ == b"IDAT":
            idat += body
        elif typ == b"IEND":
            break
        pos += 12 + n
    if not ihdr:
        raise ValueError("no IHDR")
    w, h, depth, ctype, _, _, interlace = ihdr
    if w == 0 or h == 0:
        raise ValueError("zero width or height")
    if ctype != 6 or depth != 8 or interlace:
        return w, h, ctype, depth, None
    raw = zlib.decompress(idat)
    stride, rows, prev = w * 4, [], bytearray(w * 4)
    if len(raw) < h * (stride + 1):
        raise ValueError(f"image data holds {len(raw)} bytes, {w}x{h} RGBA needs {h * (stride + 1)}")
    for y in range(h):
        ft, line = raw[y * (stride + 1)], bytearray(raw[y * (stride + 1) + 1:(y + 1) * (stride + 1)])
        for i in range(stride):
            a = line[i - 4] if i >= 4 else 0
            b = prev[i]
            c = prev[i - 4] if i >= 4 else 0
            if ft == 1:
                line[i] = (line[i] + a) & 255
            elif ft == 2:
                line[i] = (line[i] + b) & 255
            elif ft == 3:
                line[i] = (line[i] + (a + b) // 2) & 255
            elif ft == 4:
                pa, pb, pc = abs(b - c), abs(a - c), abs(a + b - 2 * c)
                line[i] = (line[i] + (a if pa <= pb and pa <= pc else b if pb <= pc else c)) & 255
            elif ft != 0:
                raise ValueError(f"bad filter {ft}")
        rows.append([tuple(line[i:i + 4]) for i in range(0, stride, 4)])
        prev = line
    return w, h, ctype, depth, rows


def sheet_size(canvas, rows):
    """Template sheet size: one cell per key, 1 px gutters (gen_steed_sheet.py layout)."""
    cols = max(rows) if rows else 0
    return cols * (canvas[0] + 1) + 1, len(rows) * (canvas[1] + 1) + 1


def check_pngs(pack, specs, rep):
    sdir = os.path.join(pack, "sprites")
    if not os.path.isdir(sdir):
        return
    for name in sorted(os.listdir(sdir)):
        path = os.path.join(sdir, name)
        p = rel(path)
        if not name.lower().endswith(".png"):
            rep.err(p, "sprites/ holds PNGs only")
            continue
        try:
            w, h, ctype, depth, rows = read_png(path)
        except (ValueError, zlib.error, struct.error) as e:
            rep.err(p, f"bad PNG: {e}")
            continue
        if rows is None:
            rep.err(p, f"must be 8-bit RGBA, non-interlaced (colour type {ctype}, depth {depth})")
            continue
        partial = sum(1 for r in rows for px in r if px[3] not in (0, 255))
        if partial:
            rep.err(p, f"{partial} pixels with partial alpha (anti-aliasing is not pixel art)")
        spec = specs.get(os.path.splitext(name)[0])
        if spec is None:
            rep.err(p, "no content entry uses an asset of this name (sprites/<asset id>.png)")
        elif spec["canvas"] and spec["sequences"]:
            want = sheet_size(spec["canvas"], [len(s["keys"]) for s in spec["sequences"].values()])
            if (w, h) != want:
                rep.err(p, f"size {w}x{h} does not match its spec's frame map {want[0]}x{want[1]}")


# ---------------------------------------------------------------- pack

def check_pack(pack, rep, strict=False):
    pack = os.path.abspath(pack)
    if not os.path.isdir(pack):
        rep.err(rel(pack), "not a folder")
        return
    for name in sorted(os.listdir(pack)):
        if name not in ("mod.toml", "content", "src", "sprites", "README.md"):
            rep.err(rel(os.path.join(pack, name)), "not part of the pack layout (PACKS.md section 1)")
    m = check_manifest(pack, rep)
    cdir = os.path.join(pack, "content")
    if not os.path.isdir(cdir):
        rep.err(rel(pack), "missing content/")
        return
    entries = []
    for name in sorted(os.listdir(cdir)):
        path = os.path.join(cdir, name)
        if not name.endswith(".toml"):
            rep.err(rel(path), "content/ holds .toml entries only")
            continue
        info = check_entry(pack, path, rep, strict)
        if info:
            entries.append(info)
    if not entries:
        rep.err(rel(cdir), "no content entries")
    keys = {}
    for info in entries:
        if info["key"] in keys:
            rep.err(rel(info["path"]), f"content key '{info['key']}' also used by {rel(keys[info['key']])}")
        keys[info["key"]] = info["path"]
    types = {i["key"]: i["type"] for i in entries}
    for info in entries:
        ref = info.get("projectile_ref")
        if ref is not None and types.get(ref) != "projectile":
            rep.err(rel(info["path"]), f"[ability] projectile '{ref}' is not a projectile entry in this pack")
    specs = {}
    for spec in [i.get(k) for i in entries for k in ("layer", "impact")]:
        if spec:
            aid = spec["spec"]["asset"].get("id")
            if aid in specs:
                rep.err(rel(spec["path"]), f"asset '{aid}' is used by two entries")
            specs[aid] = spec
    src = os.path.join(pack, "src")
    if os.path.isdir(src):
        for name in sorted(os.listdir(src)):
            if name.endswith(".toml") and os.path.splitext(name)[0] not in specs:
                rep.warn(rel(os.path.join(src, name)), "spec not referenced by any content entry")
            elif not name.endswith(".toml"):
                rep.err(rel(os.path.join(src, name)), "src/ holds .toml specs only (rendered PNGs are not committed, decision 22)")
    check_pngs(pack, specs, rep)
    return m


def default_packs():
    base = os.path.join(ROOT, "packs")
    if not os.path.isdir(base):
        return []
    return [os.path.join(base, d) for d in sorted(os.listdir(base)) if os.path.isdir(os.path.join(base, d))]


# ---------------------------------------------------------------- self-test

def _png_bytes(w, h, raw):
    def chunk(t, b):
        return struct.pack(">I", len(b)) + t + b + struct.pack(">I", zlib.crc32(t + b))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


def _write_png(path, w, h, pixels):
    raw = b"".join(b"\x00" + bytes(c for px in pixels[y * w:(y + 1) * w] for c in px) for y in range(h))
    with open(path, "wb") as f:
        f.write(_png_bytes(w, h, raw))


def _load_sheet_tool():
    """Loads tools/gen_steed_sheet.py by path (python -I leaves the script folder off sys.path)."""
    import importlib.util
    spec = importlib.util.spec_from_file_location(
        "gen_steed_sheet", os.path.join(os.path.dirname(os.path.abspath(__file__)), "gen_steed_sheet.py"))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def _edit(path, old, new):
    with open(path, encoding="utf-8") as f:
        text = f.read()
    if old not in text:
        raise AssertionError(f"self-test fixture text not found in {path}: {old!r}")
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        f.write(text.replace(old, new, 1))


def self_test():
    example = os.path.join(ROOT, "packs", "steeds-extra")
    if not os.path.isdir(example):
        print("self-test: packs/steeds-extra is missing")
        return 1
    W = "content/chaingun.toml"
    S = "src/chaingun_weapon.toml"
    B = "content/chaingun_bullet.toml"
    M = "mod.toml"
    G = "content/grey_warhorse.toml"
    cases = [
        # (name, edits [(file, old, new)], extra action, strict, expect errors?, message fragment)
        ("example pack passes", [], None, False, False, None),
        ("strict passes the example", [], None, True, False, None),
        ("strict refuses probe", [(W, 'prefab = "P1Warhorse"', 'prefab = "probe:spit_ability"')], None, True, True, "unresolved"),
        ("probe is a warning", [(W, 'prefab = "P1Warhorse"', 'prefab = "probe:spit_ability"')], None, False, False, None),
        ("bad recolour value", [(G, 'coat_color = "#979cab"', 'coat_color = "grey"')], None, False, True, "#rrggbb"),
        ("upper-case hex refused", [(G, 'coat_color = "#979cab"', 'coat_color = "#979CAB"')], None, False, True, "#rrggbb"),
        ("unknown look key", [(G, 'coat_color = "#979cab"', 'coat_colour = "#979cab"')], None, False, True, "unknown"),
        ("coat of arms flag type", [(G, "recolor_to_coat_of_arms = false", 'recolor_to_coat_of_arms = "no"')], None, False, True, "true or false"),
        ("fire_rate mismatch", [(W, "fire_rate = 10", "fire_rate = 12")], None, False, True, "decision 25"),
        ("fire_rate decimal exact", [(W, "fire_rate = 10", "fire_rate = 10.0")], None, False, False, None),
        ("inline table", [(W, 'body = "P1Warhorse"', 'body = { name = "P1Warhorse" }')], None, False, True, "inline tables"),
        ("array of tables", [(S, "[emit.vent]", "[[emit]]")], None, False, True, "arrays of tables"),
        ("int array in content", [(W, "range_px = 192", "range_px = [192, 200]")], None, False, True, "only hold strings"),
        ("multi-line array", [(S, "keys = [0]\n", "keys = [\n0]\n")], None, False, True, "one line"),
        ("single-quoted string", [(W, 'name = "Chain-gun steed"', "name = 'Chain-gun steed'")], None, False, True, "double-quoted"),
        ("reserved id key", [(W, "[power]\n", "[power]\nsync_id = 120\n")], None, False, True, "never written"),
        ("unknown manifest field", [(M, "dev = false", "dev = false\nwrites = true")], None, False, True, "unknown manifest field"),
        ("client_only refused", [(M, '"client_required"', '"client_only"')], None, False, True, "multiplayer must be"),
        ("data pack provides", [(M, "dev = false", 'dev = false\nprovides = ["net"]')], None, False, True, "code mods only"),
        ("id must match folder", [(M, 'id = "steeds-extra"', 'id = "steeds"')], None, False, True, "folder name"),
        ("bad version req", [(M, '">=0.1.0"', '"^0.1"')], None, False, True, "dependency"),
        ("ppu 64 refused", [(S, "ppu = 32", "ppu = 64")], None, False, True, "ppu must be 32"),
        ("filter refused", [(S, "ppu = 32", 'ppu = 32\nfilter = "bilinear"')], None, False, True, "point-filtered"),
        ("weapon recolour on", [(W, 'weapon_recolour = "off"', 'weapon_recolour = "coat_of_arms"')], None, False, True, "decision 24"),
        ("missing overheat", [(S, "[sequence.overheat]", "[sequence.overheat_old]")], None, False, True, "sequence.overheat"),
        ("loop flag wrong", [(S, "loop = false\ntick_hz = 15\nlength_ticks = 8\nkeys = [0, 2, 4, 6]\nemit = [\"\", \"\", \"\", \"\"]\n\n[sequence.fire]", "loop = true\ntick_hz = 15\nlength_ticks = 8\nkeys = [0, 2, 4, 6]\nemit = [\"\", \"\", \"\", \"\"]\n\n[sequence.fire]")], None, False, True, "loop must be false"),
        ("impact must be an effect", [(B, 'impact = "src/chaingun_impact.toml"', 'impact = "src/chaingun_bullet.toml"')], None, False, True, "the entry needs 'effect'"),
        ("impact must play once", [("src/chaingun_impact.toml", "loop = false", "loop = true")], None, False, True, "must play once"),
        ("bullet speed is whole px", [(B, "speed_px = 512", "speed_px = 512.5")], None, False, True, "whole number"),
        ("range beyond the loader's limit", [(W, "range_px = 192", "range_px = 4096")], None, False, True, "at most 2048"),
        ("bullet too slow", [(B, "speed_px = 512", "speed_px = 16")], None, False, True, "32..2048"),
        ("bullet damage too high", [(B, "hit_damage = 1", "hit_damage = 5000")], None, False, True, "0..1000"),
        ("projectile ref missing", [(W, 'projectile = "chaingun_bullet"', 'projectile = "shell"')], None, False, True, "not a projectile entry"),
        ("undefined emit", [(S, '"muzzle_r", ""]', '"muzzle_x", ""]')], None, False, True, "not a defined"),
        ("inf refused", [(W, "fire_rate = 10", "fire_rate = inf")], None, False, True, "scalars"),
        ("nan refused", [(W, "power_weight = 8", "power_weight = nan")], None, False, True, "scalars"),
        ("exponent without dot", [(W, "fire_rate = 10", "fire_rate = 1e1")], None, False, True, "scalars"),
        ("hex int refused", [(W, "range_px = 192", "range_px = 0xC0")], None, False, True, "scalars"),
        ("backslash refused", [(W, 'name = "Chain-gun steed"', 'name = "Chain\\tgun"')], None, False, True, "escapes"),
        ("tick_hz not a game rate", [(S, "tick_hz = 8", "tick_hz = 7")], None, False, True, "not a game frame rate"),
        ("keys not increasing", [(S, "keys = [0, 1, 3, 4]", "keys = [0, 3, 1, 4]")], None, False, True, "strictly increase"),
        ("key past length", [(S, "keys = [0, 4]", "keys = [0, 9]")], None, False, True, "before length_ticks"),
        ("fire not alternating", [(S, '"muzzle_l", "", "muzzle_r", ""', '"muzzle_l", "", "muzzle_l", ""')], None, False, True, "alternate"),
        ("fire emits vent", [(S, '"muzzle_r", ""]', '"vent", ""]')], None, False, True, "not a muzzle point"),
        ("critter not yet", [(B, 'type = "projectile"', 'type = "critter"')], None, False, True, "not in the pack schema yet"),
        ("unknown steed stat", [(W, "run_speed = 0.9", "hit_points = 3")], None, False, True, "not a tunable steed field"),
        ("stat multiplier range", [(W, "run_speed = 0.9", "run_speed = 0")], None, False, True, "multiplier"),
        ("bad body name", [(W, 'body = "P1Warhorse"', 'body = "Warhorse"')], None, False, True, "SteedType name"),
        ("negative power", [(W, "power_weight = 8", "power_weight = -1")], None, False, True, "power_weight"),
        ("donorless needs references", [(S, "[references]", "[references_old]")], None, False, True, "needs [references]"),
        ("emit dir zero", [(S, "dir = [0, 1]", "dir = [0, 0]")], None, False, True, "dir must not"),
        ("stray top-level file", [], "stray", False, True, "pack layout"),
        ("PNG in src refused", [], "src_png", False, True, "decision 22"),
        ("sheet PNG right size passes", [], "png_ok", False, False, None),
        ("gen_steed_sheet output passes", [], "png_gen", False, False, None),
        ("PNG with no matching asset", [], "png_stray", False, True, "no content entry"),
        ("PNG with short image data", [], "png_short", False, True, "bad PNG"),
        ("sheet PNG wrong size", [], "png_size", False, True, "does not match"),
        ("PNG partial alpha", [], "png_alpha", False, True, "partial alpha"),
        ("PNG not RGBA", [], "png_rgb", False, True, "8-bit RGBA"),
    ]
    passed = 0
    with tempfile.TemporaryDirectory(prefix="kmp-packs-") as tmp:
        for name, edits, action, strict, want_err, frag in cases:
            pack = os.path.join(tmp, "steeds-extra")
            if os.path.isdir(pack):
                shutil.rmtree(pack)
            shutil.copytree(example, pack, ignore=shutil.ignore_patterns("sprites", "*.png"))
            for f, old, new in edits:
                _edit(os.path.join(pack, f), old, new)
            with open(os.path.join(example, S), "rb") as f:
                _spec = tomllib.load(f)  # the unedited example: the sheet size the valid spec needs
            sheet_w, sheet_h = sheet_size(_spec["asset"]["canvas"], [len(q["keys"]) for q in _spec["sequence"].values()])
            if action == "stray":
                open(os.path.join(pack, "notes.txt"), "w").close()
            elif action == "src_png":
                _write_png(os.path.join(pack, "src", "x.png"), 1, 1, [(0, 0, 0, 0)])
            elif action == "png_gen":
                gen = _load_sheet_tool()
                os.makedirs(os.path.join(pack, "sprites"))
                gen.generate(os.path.join(pack, S), os.path.join(pack, "sprites", "chaingun_weapon.png"))
            elif action == "png_stray":
                os.makedirs(os.path.join(pack, "sprites"))
                _write_png(os.path.join(pack, "sprites", "cannon.png"), 1, 1, [(0, 0, 0, 0)])
            elif action == "png_short":
                os.makedirs(os.path.join(pack, "sprites"))
                with open(os.path.join(pack, "sprites", "chaingun_weapon.png"), "wb") as f:
                    f.write(_png_bytes(sheet_w, sheet_h, b"\x00" * 10))
            elif action in ("png_ok", "png_size", "png_alpha"):
                os.makedirs(os.path.join(pack, "sprites"))
                w, h = (sheet_w, sheet_h) if action != "png_size" else (sheet_w + 1, sheet_h)
                px = [(0, 0, 0, 0)] * (w * h)
                if action == "png_alpha":
                    px[0] = (10, 10, 10, 128)
                _write_png(os.path.join(pack, "sprites", "chaingun_weapon.png"), w, h, px)
            elif action == "png_rgb":
                os.makedirs(os.path.join(pack, "sprites"))
                raw = b"\x00\x00\x00\x00"

                def chunk(t, b):
                    return struct.pack(">I", len(b)) + t + b + struct.pack(">I", zlib.crc32(t + b))
                with open(os.path.join(pack, "sprites", "chaingun_weapon.png"), "wb") as f:
                    f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 1, 1, 8, 2, 0, 0, 0))
                            + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b""))
            rep = Report()
            try:
                check_pack(pack, rep, strict=strict)
            except Exception as e:  # a crash is a failed case, never a pass
                print(f"  FAIL {name}: crashed: {e!r}")
                continue
            got_err = bool(rep.errors)
            msgs = " | ".join(m for _, _, m in rep.errors)
            ok = got_err == want_err and (frag is None or frag in msgs)
            if not want_err and ok and name == "example pack passes":
                ok = len(rep.warnings) == 0
            if not want_err and ok and name == "probe is a warning":
                ok = len(rep.warnings) == 1 and "unresolved" in rep.warnings[0][2]
            passed += ok
            if not ok:
                print(f"  FAIL {name}: errors={msgs or 'none'}; warnings={[w[2] for w in rep.warnings]}")
    # The TOML subset lint must accept what the loader's own parser reads.
    rep = Report()
    lint_ok = lint_subset('a = 1\nb = "x # y"  # c\n[s]\nl = ["p", "q"]\n', "inline", rep, False)
    passed += lint_ok
    if not lint_ok:
        print(f"  FAIL subset accepts loader syntax: {rep.items}")
    total = len(cases) + 1
    print(f"self-test: {passed}/{total} passed")
    return 0 if passed == total else 1


# ---------------------------------------------------------------- main

def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("packs", nargs="*")
    ap.add_argument("--strict", action="store_true", help="unresolved probe values are errors")
    ap.add_argument("--json", action="store_true")
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args(argv)
    if a.self_test:
        return self_test()
    packs = a.packs or default_packs()
    if not packs:
        print("no packs found")
        return 1
    rep = Report()
    for p in packs:
        check_pack(p, rep, strict=a.strict)
    if a.json:
        print(json.dumps([{"level": l, "path": p, "message": m} for l, p, m in rep.items], indent=1))
    else:
        for level, path, msg in rep.items:
            print(f"{level.upper():5} {path}: {msg}")
        print(f"packs: {len(packs)}, errors: {len(rep.errors)}, warnings: {len(rep.warnings)}")
    return 1 if rep.errors else 0


if __name__ == "__main__":
    sys.exit(main())
