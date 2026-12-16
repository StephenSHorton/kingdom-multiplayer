//! Writ schema and the per-file validator (AUGMENTS §5.3, build step C1).
//!
//! A writ file is a `[card]` section plus effect sections `[effect_N]`; a `window` effect's
//! inner writes are `[effect_N_inner]` / `[effect_N_inner_M]`, a `deity` effect's fallback
//! writes are `[effect_N_fallback]` / `[effect_N_fallback_M]`.

use crate::toml::{self, Section, Value};
use std::collections::BTreeMap;
use std::fmt;

// ---------------------------------------------------------------- enums

macro_rules! named_enum {
    ($(#[$m:meta])* $name:ident { $($var:ident = $s:literal),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum $name { $($var),+ }
        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$var),+];
            pub fn name(self) -> &'static str { match self { $($name::$var => $s),+ } }
            pub fn parse(s: &str) -> Option<$name> { match s { $($s => Some($name::$var),)+ _ => None } }
            pub fn names() -> String { [$($s),+].join(", ") }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(self.name()) }
        }
    };
}

named_enum!(
    /// Copper (common), Gem (rare), Crown (gated top tier), Greedmark (trade-off extra card).
    Tier { Copper = "copper", Gem = "gem", Crown = "crown", Greedmark = "greedmark" }
);
named_enum!(
    /// P personal (owner's machine), A area (host), K kingdom (host), All (every peer).
    Scope { Personal = "personal", Area = "area", Kingdom = "kingdom", All = "all" }
);
named_enum!(
    /// Kin is the crew's Banner (docs/design/COINFALL-COOP-CARDS.md §2.9): every Kin writ is
    /// `multiplayer_only`, so a solo game never sees it.
    Banner { Yew = "yew", Sheaf = "sheaf", Bastion = "bastion", Saddle = "saddle", Camp = "camp", Bounty = "bounty", Kin = "kin" }
);
named_enum!(
    /// What a crew writ does (docs/design/COINFALL-COOP-CARDS.md §3). The loader's crew module
    /// runs it with the numbers in `crate::crew`.
    CrewKind {
        CommonPurse = "common_purse",
        RookPost = "rook_post",
        EvenKeel = "even_keel",
        HueAndCry = "hue_and_cry",
        RaiseTheRoof = "raise_the_roof",
        TwoCrownSiege = "two_crown_siege",
        ChangelingCrowns = "changeling_crowns",
        LeadRein = "lead_rein",
        RaggedRiders = "ragged_riders",
        Poorhouse = "poorhouse",
        RoyalAngler = "royal_angler",
        TornMap = "torn_map",
        PennySapling = "penny_sapling",
        Beaters = "beaters",
    }
);
named_enum!(Tag { Night = "night", Loud = "loud", Crew = "crew", Meta = "meta", Quest = "quest" });
named_enum!(
    /// The threat director's build axes (DIFFICULTY §3.4).
    Axis { Archer = "archer", Wall = "wall", Tower = "tower", Economy = "economy", Army = "army", Monarch = "monarch", Steed = "steed" }
);
named_enum!(Deity { Archer = "archer", Worker = "worker", Knight = "knight", Farmer = "farmer", Time = "time", Pike = "pike", Javelin = "javelin" });
named_enum!(SetKind { Launch = "launch", Later = "later" });
named_enum!(FieldOp { Add = "field_add", Mul = "field_mul", Set = "field_set" });
named_enum!(Currency { Coin = "coin", Gem = "gem" });
named_enum!(CapPer { Day = "day", Night = "night", Island = "island", Reign = "reign" });
named_enum!(Who { Picker = "picker", Crew = "crew", Everyone = "everyone" });
named_enum!(Tool { Bow = "bow", Hammer = "hammer", Scythe = "scythe" });
named_enum!(
    /// `no_wall_lost` (a bonus screen) or `winter` (a payout on a winter dawn), read at day_start.
    Condition { NoWallLost = "no_wall_lost", Winter = "winter" }
);
named_enum!(Season { Spring = "spring", Summer = "summer", Autumn = "autumn", Winter = "winter" });
named_enum!(
    /// Where a payout lands: at the monarch's feet or at the castle (a pile with no bag to spill).
    Place { Monarch = "monarch", Castle = "castle" }
);
named_enum!(FarmTarget { All = "all", Nearest = "nearest" });
named_enum!(
    /// Game events a writ can listen to (AUGMENTS §5.2). `picked` fires once, on the pick.
    Event {
        Picked = "picked",
        DayStart = "day_start",
        Dusk = "dusk",
        RedMoonStart = "red_moon_start",
        RedMoonClear = "red_moon_clear",
        SeasonAutumn = "season_autumn",
        SeasonWinter = "season_winter",
        SeasonSpring = "season_spring",
        PortalCrumble = "portal_crumble",
        TreeFelled = "tree_felled",
        Harvest = "harvest",
        Land = "land",
        StatuePay = "statue_pay",
        BeggarRecruited = "beggar_recruited",
    }
);
named_enum!(
    /// When a per-instance write is applied again (AUGMENTS §3 "Reapply", §5.2 reapply service).
    Reapply {
        OnEnable = "OnEnable",
        Promote = "Character.Promote",
        Upgraded = "PayableUpgrade.OnPayableUpgraded",
        Ride = "Player.Ride",
        ArrowEnable = "Arrow.OnEnable",
    }
);

impl Banner {
    /// Default threat tags per Banner (DIFFICULTY §3.4).
    pub fn default_axes(self) -> &'static [Axis] {
        match self {
            Banner::Yew => &[Axis::Archer, Axis::Tower],
            Banner::Sheaf => &[Axis::Economy],
            Banner::Bastion => &[Axis::Wall],
            Banner::Saddle => &[Axis::Monarch, Axis::Steed],
            Banner::Camp | Banner::Bounty => &[Axis::Army],
            Banner::Kin => &[Axis::Monarch],
        }
    }
}

impl Tier {
    /// Default `power_weight` (AUGMENTS §2.7).
    pub fn default_weight(self) -> u32 {
        match self {
            Tier::Copper => 3,
            Tier::Gem => 6,
            Tier::Crown => 10,
            Tier::Greedmark => 0,
        }
    }
}

// ---------------------------------------------------------------- field and cap tables

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldType {
    Float,
    Int,
    Bool,
    Ref,
    /// The game's `IntRange {min, max}`: a write moves both ends by the same amount.
    IntRange,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Host,
    Owner,
}

#[derive(Clone, Debug)]
pub struct FieldInfo {
    pub ty: FieldType,
    pub side: Side,
}

/// `class.field` -> type and side, from data/fields.txt.
#[derive(Clone, Debug, Default)]
pub struct FieldTable {
    pub fields: BTreeMap<String, FieldInfo>,
}

pub const FIELDS_TXT: &str = include_str!("../data/fields.txt");

impl FieldTable {
    pub fn builtin() -> FieldTable {
        FieldTable::parse(FIELDS_TXT).expect("data/fields.txt is valid")
    }
    pub fn parse(text: &str) -> Result<FieldTable, String> {
        let mut t = FieldTable::default();
        for (i, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let cols: Vec<&str> = line.split_whitespace().collect();
            if cols.len() != 4 {
                return Err(format!("fields.txt line {}: expected 4 columns", i + 1));
            }
            let ty = match cols[2] {
                "float" => FieldType::Float,
                "int" => FieldType::Int,
                "bool" => FieldType::Bool,
                "ref" => FieldType::Ref,
                "intrange" => FieldType::IntRange,
                o => return Err(format!("fields.txt line {}: bad type {o}", i + 1)),
            };
            let side = match cols[3] {
                "host" => Side::Host,
                "owner" => Side::Owner,
                o => return Err(format!("fields.txt line {}: bad side {o}", i + 1)),
            };
            let key = format!("{}.{}", cols[0], cols[1]);
            if t.fields.insert(key.clone(), FieldInfo { ty, side }).is_some() {
                return Err(format!("fields.txt line {}: duplicate {key}", i + 1));
            }
        }
        Ok(t)
    }
    pub fn get(&self, class: &str, field: &str) -> Option<&FieldInfo> {
        self.fields.get(&format!("{class}.{field}"))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CapKind {
    /// The sum of every writ's additions is at most this (e.g. archer cooldown reduction 35%).
    SumMax(f64),
    /// The final field value is at most this (e.g. perfect-arrow probability 0.6).
    ValueMax(f64),
    /// The product of every writ's multipliers is at least this (e.g. camp interval ×0.5).
    MulFloor(f64),
    /// The product of every writ's multipliers is at most this (speeds, ranges, durations).
    MulCeil(f64),
}

impl CapKind {
    /// Combines contributions: multipliers multiply, additions add.
    pub fn is_mul(self) -> bool {
        matches!(self, CapKind::MulFloor(_) | CapKind::MulCeil(_))
    }
    /// The neutral total (nothing held).
    pub fn neutral(self) -> f64 {
        if self.is_mul() {
            1.0
        } else {
            0.0
        }
    }
    /// The total, clipped at the bound.
    pub fn clip(self, total: f64) -> f64 {
        match self {
            CapKind::SumMax(m) | CapKind::ValueMax(m) | CapKind::MulCeil(m) => total.min(m),
            CapKind::MulFloor(f) => total.max(f),
        }
    }
    /// Whether a total is inside the bound (touching it counts as inside).
    pub fn within(self, total: f64) -> bool {
        const EPS: f64 = 1e-9;
        match self {
            CapKind::SumMax(m) | CapKind::ValueMax(m) | CapKind::MulCeil(m) => total <= m + EPS,
            CapKind::MulFloor(f) => total >= f - EPS,
        }
    }
    pub fn bound(self) -> f64 {
        match self {
            CapKind::SumMax(m) | CapKind::ValueMax(m) | CapKind::MulCeil(m) | CapKind::MulFloor(m) => m,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct CapGroup {
    pub id: &'static str,
    pub class: &'static str,
    pub field: &'static str,
    pub kind: CapKind,
}

/// Hard caps from all sources (AUGMENTS §2.5): where the game would break, or stop being
/// Kingdom. Every field a sealed writ (§2.5 "Seals") writes has one, so seals stop growing
/// there and the engine never offers a seal that would add nothing.
pub const CAP_GROUPS: &[CapGroup] = &[
    CapGroup { id: "archer_cooldown", class: "Archer", field: "_cooldownReduction", kind: CapKind::SumMax(0.35) },
    CapGroup { id: "perfect_arrow", class: "Archer", field: "perfectArrowProbability", kind: CapKind::ValueMax(0.6) },
    CapGroup { id: "camp_spawn_interval", class: "BeggarCamp", field: "spawnInterval", kind: CapKind::MulFloor(0.5) },
    CapGroup { id: "wall_bonus_hp", class: "Wall", field: "bonusHitPointsMultiplier", kind: CapKind::SumMax(0.6) },
    // Seals pass (2026-12-12). Unit counts: at most this many more than vanilla.
    CapGroup { id: "camp_size", class: "BeggarCamp", field: "maxBeggars", kind: CapKind::SumMax(4.0) },
    CapGroup { id: "farm_plots", class: "Farmhouse", field: "maxFarmlands", kind: CapKind::SumMax(3.0) },
    CapGroup { id: "pikes_per_wall", class: "Kingdom", field: "maxPikemenPerWall", kind: CapKind::SumMax(2.0) },
    CapGroup { id: "knight_followers", class: "Knight", field: "_numAdditionalChargeFollowers", kind: CapKind::SumMax(4.0) },
    CapGroup { id: "knight_archers", class: "Knight", field: "_maxArchers", kind: CapKind::SumMax(2.0) },
    CapGroup { id: "knight_damage", class: "Knight", field: "_attackDamage", kind: CapKind::SumMax(3.0) },
    CapGroup { id: "field_yield", class: "Farmland", field: "coinYield", kind: CapKind::SumMax(2.0) },
    CapGroup { id: "blessed_yield", class: "Farmland", field: "_empowerExtraCoins", kind: CapKind::SumMax(6.0) },
    CapGroup { id: "steed_reserve_chance", class: "Steed", field: "reserveProbability", kind: CapKind::SumMax(0.5) },
    // Coinfall pass 2 (COINFALL-PASS-2 V3): coin sources.
    CapGroup { id: "bush_yield", class: "ForageableBush", field: "coinYield", kind: CapKind::SumMax(2.0) },
    CapGroup { id: "rod_yield", class: "PayableFishingRod", field: "_coinYield", kind: CapKind::SumMax(2.0) },
    CapGroup { id: "boar_reward", class: "Boar", field: "killReward", kind: CapKind::MulCeil(2.0) },
    CapGroup { id: "deer_coins", class: "Deer", field: "numCoinsDropped", kind: CapKind::SumMax(4.0) },
    CapGroup { id: "chest_coins", class: "Chest", field: "currencyAmount", kind: CapKind::MulCeil(2.0) },
    // Kingdom speeds, rates and ranges.
    CapGroup { id: "archer_flee_range", class: "Archer", field: "fleeRange", kind: CapKind::MulFloor(0.45) },
    CapGroup { id: "archer_walk_speed", class: "Archer", field: "walkSpeed", kind: CapKind::MulCeil(1.6) },
    CapGroup { id: "archer_run_speed", class: "Archer", field: "runSpeed", kind: CapKind::MulCeil(1.6) },
    CapGroup { id: "tower_range", class: "Archer", field: "towerShootRange", kind: CapKind::MulCeil(1.7) },
    CapGroup { id: "farmer_farm_time", class: "Farmer", field: "_farmTime", kind: CapKind::MulFloor(0.55) },
    CapGroup { id: "farmer_forage_time", class: "Farmer", field: "_forageTime", kind: CapKind::MulFloor(0.55) },
    CapGroup { id: "worker_walk_speed", class: "Worker", field: "walkSpeed", kind: CapKind::MulCeil(1.75) },
    CapGroup { id: "worker_run_speed", class: "Worker", field: "runSpeed", kind: CapKind::MulCeil(1.75) },
    CapGroup { id: "worker_work_speed", class: "Worker", field: "workSpeedMultiplier", kind: CapKind::MulCeil(1.7) },
    CapGroup { id: "wall_repair_rate", class: "Wall", field: "repairRate", kind: CapKind::MulCeil(2.25) },
    CapGroup { id: "catapult_crank", class: "Catapult", field: "crankRate", kind: CapKind::MulCeil(1.7) },
    CapGroup { id: "ballista_reload", class: "Ballista", field: "reloadWork", kind: CapKind::MulFloor(0.45) },
    CapGroup { id: "knight_awareness", class: "Knight", field: "_awarenessRange", kind: CapKind::MulCeil(1.7) },
    CapGroup { id: "knight_slash_cooldown", class: "Knight", field: "_slashCooldown", kind: CapKind::MulFloor(0.5) },
    CapGroup { id: "knight_portal_damage", class: "Knight", field: "_portalDamage", kind: CapKind::MulCeil(3.0) },
    CapGroup { id: "bomb_roll_speed", class: "Bomb", field: "perWorkerRollSpeed", kind: CapKind::MulCeil(1.7) },
    CapGroup { id: "beggar_spot_range", class: "Beggar", field: "coinSpotRange", kind: CapKind::MulCeil(2.25) },
    CapGroup { id: "beggar_walk_speed", class: "Beggar", field: "walkSpeed", kind: CapKind::MulCeil(1.75) },
    CapGroup { id: "house_spawn_cooldown", class: "CitizenHousePayable", field: "_cooldownOfSpawning", kind: CapKind::MulFloor(0.45) },
    // A monarch's steed, purse and item of power.
    CapGroup { id: "steed_walk_stamina", class: "Steed", field: "walkStaminaRate", kind: CapKind::MulFloor(0.25) },
    CapGroup { id: "steed_run_stamina", class: "Steed", field: "runStaminaRate", kind: CapKind::MulFloor(0.25) },
    CapGroup { id: "steed_glide_stamina", class: "Steed", field: "glideStaminaRate", kind: CapKind::MulFloor(0.25) },
    CapGroup { id: "steed_stand_stamina", class: "Steed", field: "standStaminaRate", kind: CapKind::MulFloor(0.1) },
    CapGroup { id: "steed_rearing_cooldown", class: "Steed", field: "rearingCooldown", kind: CapKind::MulFloor(0.25) },
    CapGroup { id: "steed_rearing_duration", class: "Steed", field: "rearingDuration", kind: CapKind::MulCeil(3.0) },
    CapGroup { id: "steed_well_fed", class: "Steed", field: "wellFedDuration", kind: CapKind::MulCeil(4.0) },
    CapGroup { id: "steed_eat_delay", class: "Steed", field: "eatDelay", kind: CapKind::MulFloor(0.25) },
    CapGroup { id: "steed_eat_full_delay", class: "Steed", field: "eatFullStaminaDelay", kind: CapKind::MulFloor(0.25) },
    CapGroup { id: "steed_tired_duration", class: "Steed", field: "tiredDuration", kind: CapKind::MulFloor(0.25) },
    CapGroup { id: "steed_eat_duration", class: "Steed", field: "eatDuration", kind: CapKind::MulFloor(0.25) },
    CapGroup { id: "steed_reserve_stamina", class: "Steed", field: "reserveStamina", kind: CapKind::MulCeil(3.0) },
    CapGroup { id: "steed_ability_duration", class: "SteedAbility", field: "_duration", kind: CapKind::MulCeil(3.0) },
    CapGroup { id: "steed_ability_cooldown", class: "SteedAbility", field: "_cooldown", kind: CapKind::MulFloor(0.25) },
    CapGroup { id: "steed_ability_cost", class: "SteedAbility", field: "_staminaCost", kind: CapKind::MulFloor(0.2) },
    CapGroup { id: "purse_cancel_delay", class: "Player", field: "timeBeforeCancel", kind: CapKind::MulCeil(4.0) },
    CapGroup { id: "purse_coin_gap", class: "Player", field: "timeBetweenCoins", kind: CapKind::MulFloor(0.35) },
    CapGroup { id: "purse_transaction_delay", class: "Player", field: "timeBeforeTransaction", kind: CapKind::MulFloor(0.35) },
    CapGroup { id: "relic_cooldown", class: "ItemOfPower", field: "_itemCooldown", kind: CapKind::MulFloor(0.4) },
    // The game clamps a purse at 1000 coins: no writ, at any seal, adds past that (runtime
    // clamps the final value; offline the engine counts the additions).
    CapGroup { id: "wallet_capacity", class: "Wallet", field: "TotalCapacity", kind: CapKind::ValueMax(1000.0) },
];

/// Seals on a sealed generator, at its top seal (AUGMENTS §2.5): coins per day or night, and
/// coins per island, from one writ for one monarch. Gem generators are never sealed.
pub const SEAL_COINS_PER_DAY: u32 = 12;
pub const SEAL_COINS_PER_ISLAND: u32 = 30;
/// A sealed promote writ's cap at its top seal.
pub const SEAL_PROMOTE_CAP: u32 = 6;
/// Highest finite seal count a writ may print.
pub const MAX_SEALS: u32 = 12;

pub fn cap_group(id: &str) -> Option<&'static CapGroup> {
    CAP_GROUPS.iter().find(|c| c.id == id)
}

// ---------------------------------------------------------------- card model

#[derive(Clone, Debug, PartialEq)]
pub enum GateCond {
    /// `yew>=3` (the screen owner's count) or `personal:saddle>=3` (personal writs only).
    Banner { banner: Banner, min: u32, personal: bool },
    /// `statue:archer`: that god's statue is active.
    Statue(Deity),
    /// `hermit_housed`
    HermitHoused,
    /// `portal_destroyed`: a portal destroyed on this island.
    PortalDestroyed,
    /// `season:autumn,winter`: offered only in one of these seasons (COINFALL-PASS-2 C12).
    Season(Vec<Season>),
    /// `holds:ragged_riders`: a present monarch (or the kingdom) holds that writ.
    Holds(String),
}

/// Any one condition opens the gate (`a or b`).
#[derive(Clone, Debug, PartialEq)]
pub struct Gate {
    pub any: Vec<GateCond>,
}

impl Gate {
    pub fn parse(s: &str) -> Result<Gate, String> {
        let mut any = Vec::new();
        for part in s.split(" or ") {
            let p = part.trim();
            if p.is_empty() {
                return Err(format!("empty condition in gate '{s}'"));
            }
            any.push(GateCond::parse(p)?);
        }
        Ok(Gate { any })
    }
}

impl GateCond {
    fn parse(p: &str) -> Result<GateCond, String> {
        if p == "hermit_housed" {
            return Ok(GateCond::HermitHoused);
        }
        if p == "portal_destroyed" {
            return Ok(GateCond::PortalDestroyed);
        }
        if let Some(id) = p.strip_prefix("holds:") {
            if id.is_empty() || !id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') {
                return Err(format!("bad writ id '{id}' in gate"));
            }
            return Ok(GateCond::Holds(id.to_string()));
        }
        if let Some(list) = p.strip_prefix("season:") {
            let mut v = Vec::new();
            for n in list.split(',') {
                v.push(Season::parse(n.trim()).ok_or_else(|| format!("unknown season '{}' (known: {})", n.trim(), Season::names()))?);
            }
            return Ok(GateCond::Season(v));
        }
        if let Some(d) = p.strip_prefix("statue:") {
            return Deity::parse(d)
                .map(GateCond::Statue)
                .ok_or_else(|| format!("unknown deity '{d}' (known: {})", Deity::names()));
        }
        let (personal, rest) = match p.strip_prefix("personal:") {
            Some(r) => (true, r),
            None => (false, p),
        };
        let (b, n) = rest.split_once(">=").ok_or_else(|| {
            format!("bad gate condition '{p}' (use <banner>>=<n>, personal:<banner>>=<n>, statue:<deity>, season:<a,b>, holds:<writ>, hermit_housed, portal_destroyed)")
        })?;
        let banner = Banner::parse(b.trim()).ok_or_else(|| format!("unknown banner '{}' in gate", b.trim()))?;
        let min: u32 = n.trim().parse().map_err(|_| format!("bad count '{}' in gate", n.trim()))?;
        if min == 0 || min > 20 {
            return Err(format!("gate count {min} must be 1..=20"));
        }
        Ok(GateCond::Banner { banner, min, personal })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum FieldValue {
    Num(f64),
    Bool(bool),
}

#[derive(Clone, Debug, PartialEq)]
pub struct FieldWrite {
    pub op: FieldOp,
    pub class: String,
    pub field: String,
    pub value: FieldValue,
    pub cap: Option<String>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// With `per_player_add`: add this much more per player beyond `per_player_over`.
    pub per_player_over: Option<u32>,
    pub per_player_add: Option<f64>,
    /// Prefab holders written too (`Holder.farmlandPrefab`), restored on campaign exit.
    pub prefab: Vec<String>,
    pub reapply: Vec<Reapply>,
    /// A `field_add` outside its cap group, like a Banner rank (Ashen Vigil's archer cooldown).
    pub uncapped: bool,
}

/// A number per seal: one value (`5`), or one per seal (`[8, 12]`, as many as the writ's seals).
#[derive(Clone, Debug, PartialEq)]
pub struct BySeal(pub Vec<u32>);

impl BySeal {
    pub fn one(v: u32) -> BySeal {
        BySeal(vec![v])
    }
    /// At seal `s` (1-based): a single value times `s` when `linear`, else the list's entry.
    pub fn at(&self, s: u32, linear: bool) -> u32 {
        let s = s.max(1);
        match self.0.as_slice() {
            [] => 0,
            [v] => if linear { v * s } else { *v },
            l => l[(s as usize - 1).min(l.len() - 1)],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    SpawnCurrency {
        currency: Currency,
        /// One value grows with seals (x seals); a list gives each seal's amount.
        amount: BySeal,
        /// More per island of the reign (1-based): `amount + amount_per_island x island`.
        amount_per_island: BySeal,
        at: Place,
        /// Counts the cap in payouts instead of coins.
        cap_events: bool,
        /// The effect starts at this seal (a gem at the top seal); its amounts do not grow.
        from_seal: Option<u32>,
        /// Multiply by a world count (`working_farmlands`), divided by `per_divisor`.
        per: Option<String>,
        per_divisor: u32,
        cap: u32,
        cap_per: CapPer,
        cap_per_player: bool,
        divide_by_players: bool,
    },
    /// Fills the holder's purse up to `to (+ to_per_island x island)`: never pays into a full
    /// bag (COINFALL-PASS-2 V2). `when_purse_at_most`: only when the purse holds no more.
    /// `cap` counts payouts per `cap_per`.
    TopUp { to: BySeal, to_per_island: BySeal, when_purse_at_most: Option<BySeal>, cap: BySeal, cap_per: CapPer },
    /// A felled tree drops `bursts` more rolls of its own coin yield, each padded to
    /// `min_each` (the vanilla roll too); `gem_chance` per tree for a gem, at most `gem_cap` a
    /// day for the kingdom (COINFALL-PASS-2 V5).
    TreeBursts { bursts: BySeal, min_each: BySeal, gem_chance: f64, gem_cap: u32 },
    /// Coins into the holder's saddlebag stash (COINFALL-PASS-2 V4): `amount (+ per island)`,
    /// and `grow` more room first (Plunder Sack). A monarch with no stash gets `else_castle`
    /// coins at the castle instead.
    StashFill { amount: BySeal, amount_per_island: BySeal, grow: u32, else_castle: u32, cap: u32, cap_per: CapPer },
    /// Pays back `share` of the coins Greed knocked out of the holder since the last time, at
    /// most `cap + cap_per_island x island` (COINFALL-PASS-2 V7).
    Repay { share: f64, cap: u32, cap_per_island: u32 },
    /// A harvest lays `amount` coins by in the kingdom's granary (`blessed` for a blessed
    /// field), per player, up to `(cap + cap_per_island x island) x players` (V6).
    Store { amount: u32, blessed: u32, cap: u32, cap_per_island: u32 },
    /// Drops `share` of the granary at the castle.
    Release { share: f64 },
    Promote { tools: Vec<Tool>, cap: u32, cap_per: CapPer, divide_by_players: bool },
    EmpowerFarmland { target: FarmTarget },
    OpenScreen { tier: Tier, who: Who, waive_gates: bool },
}

#[derive(Clone, Debug, PartialEq)]
pub struct OnEvent {
    pub event: Event,
    pub condition: Option<Condition>,
    pub chance: Option<f64>,
    /// Fires once, at the first matching event after the pick.
    pub once: bool,
    pub action: Action,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DirectorEvent {
    /// Tonight (and the next `nights - 1` nights) is a forced Surge.
    ForcedSurge { nights: u32 },
    /// The director's `m_night` multiplier, until the end of the island.
    NightMult { mult: f64 },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    Field(FieldWrite),
    Window { open: Event, close: Event, inner: Vec<FieldWrite> },
    OnEvent(OnEvent),
    Deity { deities: Vec<Deity>, statue_buff: bool, fallback: Vec<FieldWrite> },
    Director(DirectorEvent),
    DraftRule { free_rerolls: u32, screen_size: Option<u32> },
    /// The saddlebag stash (COINFALL-PASS-2 V4): coins that would spill from a full purse go
    /// in while there is room, and refill the purse by day. `armour`: a hit on an empty purse
    /// spends that many stash coins instead of the crown, `armour_hits` times a night.
    /// `press`: overflow past the stash becomes a gem every `press` coins, `press_cap` an island.
    Stash { capacity: BySeal, armour: u32, armour_hits: u32, press: u32, press_cap: BySeal },
    /// A crew writ (docs/design/COINFALL-COOP-CARDS.md §3): monarchs acting together. Its
    /// numbers by seal live in `crate::crew`.
    Crew(CrewKind),
}

/// How often a writ may be held (AUGMENTS §2.5 "Seals"). Drawing a held sealed writ again adds
/// a seal and grows its effect; a unique writ leaves the pool once taken.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seals {
    /// Held once (the default): no duplicates for the whole crew.
    Unique,
    /// Up to `n` seals (2..=MAX_SEALS); seal `s` gives `s` times the printed effect.
    Max(u32),
    /// A standing writ: no last seal. Seal `k` adds `fade^(k-1)` of the printed effect to the
    /// writ's fields, so the field effect climbs toward `1 / (1 - fade)` times the printed one;
    /// the rest of each seal (and anything a cap group clips) spills into the writ's Banner
    /// Might (AUGMENTS §2.5), so every seal is still worth one printed effect.
    Endless { fade: f64 },
}

impl Seals {
    pub fn max(self) -> Option<u32> {
        match self {
            Seals::Unique => Some(1),
            Seals::Max(n) => Some(n),
            Seals::Endless { .. } => None,
        }
    }
    pub fn is_unique(self) -> bool {
        self == Seals::Unique
    }
    pub fn is_endless(self) -> bool {
        matches!(self, Seals::Endless { .. })
    }
    /// The field effect at `s` seals, in printed effects (0 seals = 0), before cap groups.
    pub fn strength(self, s: u32) -> f64 {
        match self {
            Seals::Unique | Seals::Max(_) => s as f64,
            Seals::Endless { fade } => (1.0 - fade.powi(s as i32)) / (1.0 - fade),
        }
    }
    /// The strength at the top seal, or the limit of a standing writ.
    pub fn top_strength(self) -> f64 {
        match self {
            Seals::Unique => 1.0,
            Seals::Max(n) => n as f64,
            Seals::Endless { fade } => 1.0 / (1.0 - fade),
        }
    }
    /// Weight of the `k`-th seal (1-based): the writ's full weight on every seal. A seal is
    /// always worth one printed effect (what its fields cannot carry spills into Might,
    /// AUGMENTS §2.5), so its bill does not fade either (§2.7).
    pub fn seal_weight(self, weight: u32, _k: u32) -> u32 {
        weight
    }
    /// Sum of the weights of seals 1..=s.
    pub fn total_weight(self, weight: u32, s: u32) -> u32 {
        (1..=s).map(|k| self.seal_weight(weight, k)).sum()
    }
}

/// One field write's contribution at `strength` printed effects: multipliers compound, additions
/// add.
pub fn contribution(w: &FieldWrite, strength: f64) -> f64 {
    let v = match w.value {
        FieldValue::Num(n) => n,
        FieldValue::Bool(_) => return 0.0,
    };
    match w.op {
        FieldOp::Mul => v.powf(strength),
        FieldOp::Add => v * strength,
        FieldOp::Set => 0.0,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub id: String,
    /// Row number in AUGMENTS §3; 0 when the file gives none.
    pub number: u32,
    pub name: String,
    pub tier: Tier,
    pub scope: Scope,
    pub banners: Vec<Banner>,
    pub tags: Vec<Tag>,
    pub text: String,
    pub set: SetKind,
    /// Resolved: the file's value, or the tier default.
    pub power_weight: u32,
    /// Resolved: the file's list, or the Banner defaults.
    pub threat_tags: Vec<Axis>,
    pub gate: Option<Gate>,
    pub excludes: Vec<String>,
    pub exclusive_group: Option<String>,
    pub multiplayer_only: bool,
    pub solo: Option<String>,
    pub seals: Seals,
    pub effects: Vec<Effect>,
}

impl Card {
    /// Every capped add/mul write (top level, window inner, deity fallback) with its group.
    pub fn capped_writes(&self) -> Vec<(&'static CapGroup, &FieldWrite)> {
        let mut out = Vec::new();
        for w in self.all_writes() {
            if w.op == FieldOp::Set {
                continue;
            }
            if let Some(g) = w.cap.as_deref().and_then(cap_group) {
                out.push((g, w));
            }
        }
        out
    }
    /// Every field write the writ makes.
    pub fn all_writes(&self) -> Vec<&FieldWrite> {
        let mut v = Vec::new();
        for e in &self.effects {
            match e {
                Effect::Field(w) => v.push(w),
                Effect::Window { inner, .. } => v.extend(inner.iter()),
                Effect::Deity { fallback, .. } => v.extend(fallback.iter()),
                _ => {}
            }
        }
        v
    }
    pub fn has_tag(&self, t: Tag) -> bool {
        self.tags.contains(&t)
    }
    pub fn has_banner(&self, b: Banner) -> bool {
        self.banners.contains(&b)
    }
    /// Draft rule writs: extra free rerolls per draft.
    pub fn free_rerolls(&self) -> u32 {
        self.effects
            .iter()
            .map(|e| if let Effect::DraftRule { free_rerolls, .. } = e { *free_rerolls } else { 0 })
            .sum()
    }
}

// ---------------------------------------------------------------- validation

#[derive(Clone, Debug, PartialEq)]
pub struct Issue {
    pub line: usize,
    pub msg: String,
}

impl fmt::Display for Issue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.msg)
    }
}

struct Ctx<'a> {
    issues: Vec<Issue>,
    fields: &'a FieldTable,
}

impl<'a> Ctx<'a> {
    fn err(&mut self, line: usize, msg: impl Into<String>) {
        self.issues.push(Issue { line, msg: msg.into() });
    }
    fn check_keys(&mut self, sec: &Section, allowed: &[&str]) {
        for e in &sec.entries {
            if !allowed.contains(&e.key.as_str()) {
                self.err(e.line, format!("[{}]: unknown key '{}' (allowed: {})", sec.name, e.key, allowed.join(", ")));
            }
        }
    }
    fn str_opt(&mut self, sec: &Section, key: &str) -> Option<String> {
        match sec.get(key) {
            None => None,
            Some(Value::Str(s)) => Some(s.clone()),
            Some(v) => {
                self.err(sec.line_of(key), format!("[{}] {key}: expected a string, got {}", sec.name, v.kind()));
                None
            }
        }
    }
    fn str_req(&mut self, sec: &Section, key: &str) -> Option<String> {
        if sec.get(key).is_none() {
            self.err(sec.line, format!("[{}]: missing '{key}'", sec.name));
            return None;
        }
        self.str_opt(sec, key)
    }
    fn enum_opt<T>(&mut self, sec: &Section, key: &str, parse: fn(&str) -> Option<T>, names: String) -> Option<T> {
        let s = self.str_opt(sec, key)?;
        let v = parse(&s);
        if v.is_none() {
            self.err(sec.line_of(key), format!("[{}] {key}: unknown '{s}' (known: {names})", sec.name));
        }
        v
    }
    fn enum_req<T>(&mut self, sec: &Section, key: &str, parse: fn(&str) -> Option<T>, names: String) -> Option<T> {
        if sec.get(key).is_none() {
            self.err(sec.line, format!("[{}]: missing '{key}'", sec.name));
            return None;
        }
        self.enum_opt(sec, key, parse, names)
    }
    /// A string or a list of strings.
    fn str_list(&mut self, sec: &Section, key: &str) -> Vec<String> {
        match sec.get(key) {
            None => Vec::new(),
            Some(Value::Str(s)) => vec![s.clone()],
            Some(Value::List(l)) => {
                let mut out = Vec::new();
                for v in l {
                    match v {
                        Value::Str(s) => out.push(s.clone()),
                        o => self.err(sec.line_of(key), format!("[{}] {key}: list items must be strings, got {}", sec.name, o.kind())),
                    }
                }
                out
            }
            Some(v) => {
                self.err(sec.line_of(key), format!("[{}] {key}: expected a string or list, got {}", sec.name, v.kind()));
                Vec::new()
            }
        }
    }
    fn enum_list<T: PartialEq>(&mut self, sec: &Section, key: &str, parse: fn(&str) -> Option<T>, names: String) -> Vec<T> {
        let mut out = Vec::new();
        for s in self.str_list(sec, key) {
            match parse(&s) {
                Some(v) if out.contains(&v) => self.err(sec.line_of(key), format!("[{}] {key}: '{s}' listed twice", sec.name)),
                Some(v) => out.push(v),
                None => self.err(sec.line_of(key), format!("[{}] {key}: unknown '{s}' (known: {names})", sec.name)),
            }
        }
        out
    }
    fn num_opt(&mut self, sec: &Section, key: &str) -> Option<f64> {
        match sec.get(key) {
            None => None,
            Some(v) => match v.as_num() {
                Some(n) => Some(n),
                None => {
                    self.err(sec.line_of(key), format!("[{}] {key}: expected a number, got {}", sec.name, v.kind()));
                    None
                }
            },
        }
    }
    fn uint_opt(&mut self, sec: &Section, key: &str) -> Option<u32> {
        match sec.get(key) {
            None => None,
            Some(Value::Int(i)) if *i >= 0 && *i <= u32::MAX as i64 => Some(*i as u32),
            Some(v) => {
                self.err(sec.line_of(key), format!("[{}] {key}: expected a whole number >= 0, got {}", sec.name, v.kind()));
                None
            }
        }
    }
    fn uncapped_here(&self, sec: &Section) -> bool {
        matches!(sec.get("uncapped"), Some(Value::Bool(true)))
    }
    /// A whole number, or a list of them (one per seal).
    fn by_seal(&mut self, sec: &Section, key: &str) -> Option<BySeal> {
        match sec.get(key) {
            None => None,
            Some(Value::Int(i)) if *i >= 0 && *i <= u32::MAX as i64 => Some(BySeal::one(*i as u32)),
            Some(Value::List(l)) if !l.is_empty() && l.iter().all(|v| matches!(v, Value::Int(i) if *i >= 0 && *i <= u32::MAX as i64)) => {
                Some(BySeal(l.iter().map(|v| if let Value::Int(i) = v { *i as u32 } else { 0 }).collect()))
            }
            Some(v) => {
                self.err(sec.line_of(key), format!("[{}] {key}: expected a whole number >= 0 or a list of them (one per seal), got {}", sec.name, v.kind()));
                None
            }
        }
    }
    fn bool_opt(&mut self, sec: &Section, key: &str) -> Option<bool> {
        match sec.get(key) {
            None => None,
            Some(Value::Bool(b)) => Some(*b),
            Some(v) => {
                self.err(sec.line_of(key), format!("[{}] {key}: expected true/false, got {}", sec.name, v.kind()));
                None
            }
        }
    }
}

const CARD_KEYS: &[&str] = &[
    "id", "number", "name", "tier", "scope", "banner", "tags", "text", "set", "power_weight", "threat_tags", "gate",
    "excludes", "exclusive_group", "multiplayer_only", "solo", "seals", "fade",
];
const FIELD_KEYS: &[&str] =
    &["verb", "class", "field", "value", "cap", "min", "max", "per_player_over", "per_player_add", "prefab", "reapply", "uncapped"];

fn is_snake_id(s: &str) -> bool {
    !s.is_empty()
        && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && s.chars().next().is_some_and(|c| c.is_ascii_lowercase())
}

/// Parses and validates one writ file. `Err` carries every problem found.
pub fn parse_card(text: &str, fields: &FieldTable) -> Result<Card, Vec<Issue>> {
    let doc = toml::parse(text).map_err(|e| vec![Issue { line: e.line, msg: e.msg }])?;
    let mut cx = Ctx { issues: Vec::new(), fields };

    let Some(cs) = doc.section("card") else {
        return Err(vec![Issue { line: 1, msg: "missing [card] section".into() }]);
    };
    cx.check_keys(cs, CARD_KEYS);
    let id = cx.str_req(cs, "id").unwrap_or_default();
    if !id.is_empty() && !is_snake_id(&id) {
        cx.err(cs.line_of("id"), format!("id '{id}' must be snake_case (a-z, 0-9, _)"));
    }
    let number = match cx.uint_opt(cs, "number") {
        Some(n) if n >= 1 => n,
        Some(_) => {
            cx.err(cs.line_of("number"), "number must be >= 1");
            0
        }
        None => 0,
    };
    let name = cx.str_req(cs, "name").unwrap_or_default();
    if name.trim().is_empty() && cs.get("name").is_some() {
        cx.err(cs.line_of("name"), "name is empty");
    }
    let text_s = cx.str_req(cs, "text").unwrap_or_default();
    if text_s.trim().is_empty() && cs.get("text").is_some() {
        cx.err(cs.line_of("text"), "text is empty");
    }
    let tier = cx.enum_req(cs, "tier", Tier::parse, Tier::names());
    let scope = cx.enum_req(cs, "scope", Scope::parse, Scope::names());
    let set = cx.enum_opt(cs, "set", SetKind::parse, SetKind::names());
    let banners = cx.enum_list(cs, "banner", Banner::parse, Banner::names());
    let tags = cx.enum_list(cs, "tags", Tag::parse, Tag::names());
    let threat_file = cx.enum_list(cs, "threat_tags", Axis::parse, Axis::names());
    let weight_file = cx.uint_opt(cs, "power_weight");
    let gate = match cx.str_opt(cs, "gate") {
        Some(g) => match Gate::parse(&g) {
            Ok(g) => Some(g),
            Err(e) => {
                cx.err(cs.line_of("gate"), format!("gate: {e}"));
                None
            }
        },
        None => None,
    };
    let excludes = cx.str_list(cs, "excludes");
    for x in &excludes {
        if !is_snake_id(x) {
            cx.err(cs.line_of("excludes"), format!("excludes: '{x}' is not a writ id"));
        }
        if *x == id {
            cx.err(cs.line_of("excludes"), "a writ cannot exclude itself");
        }
    }
    let exclusive_group = cx.str_opt(cs, "exclusive_group");
    if let Some(g) = &exclusive_group {
        if !is_snake_id(g) {
            cx.err(cs.line_of("exclusive_group"), format!("exclusive_group '{g}' must be snake_case"));
        }
    }
    let multiplayer_only = cx.bool_opt(cs, "multiplayer_only").unwrap_or(false);
    // A crew card never shows in a solo game (COINFALL-COOP-CARDS critique K3).
    if !multiplayer_only && banners.contains(&Banner::Kin) {
        cx.err(cs.line, "a Kin writ needs a crew: multiplayer_only = true");
    }
    let solo = cx.str_opt(cs, "solo");
    let fade = cx.num_opt(cs, "fade");
    let seals = match cs.get("seals") {
        None => Seals::Unique,
        Some(Value::Int(n)) if *n >= 2 && *n <= MAX_SEALS as i64 => Seals::Max(*n as u32),
        Some(Value::Str(s)) if s == "endless" => {
            let f = fade.unwrap_or(0.6);
            if !(0.3..=0.9).contains(&f) {
                cx.err(cs.line_of("fade"), "fade must be 0.3..=0.9");
            }
            Seals::Endless { fade: f }
        }
        Some(_) => {
            cx.err(cs.line_of("seals"), format!("seals: a whole number 2..={MAX_SEALS}, or \"endless\""));
            Seals::Unique
        }
    };
    if fade.is_some() && !seals.is_endless() {
        cx.err(cs.line_of("fade"), "fade goes with seals = \"endless\" only");
    }

    // ---- effect sections
    let mut tops: BTreeMap<u32, &Section> = BTreeMap::new();
    let mut subs: BTreeMap<(u32, String), Vec<(u32, &Section)>> = BTreeMap::new();
    for s in &doc.sections {
        if s.name == "card" {
            continue;
        }
        match split_effect_name(&s.name) {
            Some((n, None)) => {
                tops.insert(n, s);
            }
            Some((n, Some((role, m)))) => subs.entry((n, role)).or_default().push((m, s)),
            None => cx.err(s.line, format!("unknown section [{}] (expected [card], [effect_N], [effect_N_inner], [effect_N_fallback])", s.name)),
        }
    }
    if tops.is_empty() {
        cx.err(cs.line, "a writ needs at least one [effect_N] section");
    }
    for (i, n) in tops.keys().enumerate() {
        if *n != i as u32 + 1 {
            cx.err(tops[n].line, format!("effect sections must be numbered 1, 2, 3...; found [effect_{n}]"));
            break;
        }
    }
    for ((n, role), list) in &subs {
        if !tops.contains_key(n) {
            cx.err(list[0].1.line, format!("[effect_{n}_{role}] has no [effect_{n}]"));
        }
    }
    let mut effects = Vec::new();
    for (n, sec) in &tops {
        let take_sub = |role: &str| -> Vec<&Section> {
            let mut v = subs.get(&(*n, role.to_string())).cloned().unwrap_or_default();
            v.sort_by_key(|(m, _)| *m);
            v.into_iter().map(|(_, s)| s).collect()
        };
        let inner = take_sub("inner");
        let fallback = take_sub("fallback");
        if let Some(e) = parse_effect(&mut cx, sec, &inner, &fallback) {
            effects.push(e);
        }
    }

    // ---- cross-field rules
    let tier_v = tier.unwrap_or(Tier::Copper);
    let scope_v = scope.unwrap_or(Scope::Kingdom);
    if banners.len() > 2 {
        cx.err(cs.line_of("banner"), "at most 2 banners (a bridge writ)");
    }
    let has_director = effects.iter().any(|e| matches!(e, Effect::Director(_)));
    let has_draft_rule = effects.iter().any(|e| matches!(e, Effect::DraftRule { .. }));
    if tier.is_some() {
        match tier_v {
            Tier::Greedmark => {
                if !banners.is_empty() {
                    cx.err(cs.line_of("banner"), "a Greedmark carries no banner");
                }
                if scope_v != Scope::Kingdom {
                    cx.err(cs.line_of("scope"), "a Greedmark is kingdom scope");
                }
                if !has_director {
                    cx.err(cs.line, "a Greedmark needs a director_event effect (its price)");
                }
                if weight_file.is_some_and(|w| w != 0) {
                    cx.err(cs.line_of("power_weight"), "a Greedmark's power_weight is 0: its curse is a director event");
                }
            }
            _ => {
                if banners.is_empty() && !tags.iter().any(|t| matches!(t, Tag::Crew | Tag::Meta | Tag::Quest)) {
                    cx.err(cs.line, "a writ needs a banner (only crew, meta and quest writs may have none)");
                }
                if has_director {
                    cx.err(cs.line, "director_event is a Greedmark's price; only Greedmarks may use it");
                }
            }
        }
        // Pass 2: a Copper or Gem may carry a gate too (the season gate of Winter Stores, C12).
    }
    if has_draft_rule && !tags.contains(&Tag::Meta) {
        cx.err(cs.line, "a draft_rule writ must be tagged meta");
    }
    if let Some(sc) = scope {
        check_scope(&mut cx, cs.line, sc, &effects);
    }
    check_by_seal(&mut cx, cs.line, seals, &effects);
    if !seals.is_unique() {
        let line = cs.line_of("seals");
        check_seals(&mut cx, line, seals, tier_v, &tags, &excludes, exclusive_group.is_some(), multiplayer_only, &effects);
    }
    let power_weight = weight_file.unwrap_or(tier_v.default_weight());
    let threat_tags = if cs.get("threat_tags").is_some() {
        threat_file
    } else {
        let mut v: Vec<Axis> = Vec::new();
        for b in &banners {
            for a in b.default_axes() {
                if !v.contains(a) {
                    v.push(*a);
                }
            }
        }
        v
    };

    if !cx.issues.is_empty() {
        cx.issues.sort_by_key(|i| i.line);
        return Err(cx.issues);
    }
    Ok(Card {
        id,
        number,
        name,
        tier: tier_v,
        scope: scope_v,
        banners,
        tags,
        text: text_s,
        set: set.unwrap_or(SetKind::Later),
        power_weight,
        threat_tags,
        gate,
        excludes,
        exclusive_group,
        multiplayer_only,
        solo,
        seals,
        effects,
    })
}

/// What a sealed writ may do (AUGMENTS §2.5 "Seals"): grow numbers that have a cap group, coin
/// generators and promote caps within the seal limits, free rerolls up to 2. Switches (bools,
/// deities, screen size, bonus screens, blessed fields) never stack, nor do Crowns, Greedmarks
/// (they repeat by rule, once per island) or gem generators.
#[allow(clippy::too_many_arguments)]
fn check_seals(cx: &mut Ctx, line: usize, seals: Seals, tier: Tier, tags: &[Tag], excludes: &[String], group: bool, mp_only: bool, effects: &[Effect]) {
    let endless = seals.is_endless();
    let top = seals.top_strength();
    let top_n = seals.max().unwrap_or(0);
    match tier {
        Tier::Crown => cx.err(line, "a Crown is one of a kind: no seals"),
        Tier::Greedmark => cx.err(line, "a Greedmark repeats by rule (once per island): no seals"),
        _ => {}
    }
    if endless && (tags.contains(&Tag::Loud) || !excludes.is_empty() || group || mp_only) {
        cx.err(line, "a standing (endless) writ must always be offerable: no loud tag, excludes, exclusive_group or multiplayer_only");
    }
    let check_write = |cx: &mut Ctx, w: &FieldWrite| {
        if w.op == FieldOp::Set {
            cx.err(line, format!("{}.{}: field_set is a switch and does not stack; a sealed writ grows numbers only", w.class, w.field));
            return;
        }
        let Some(g) = w.cap.as_deref().and_then(cap_group) else {
            cx.err(line, format!("{}.{}: a sealed writ's writes each need a cap group (where the game would break)", w.class, w.field));
            return;
        };
        let at_top = contribution(w, top);
        if !g.kind.within(at_top) {
            cx.err(
                line,
                format!("{}.{}: at its top seal the writ alone gives {at_top:.3}, past cap group '{}' ({:.3}): lower the value or the seals", w.class, w.field, g.id, g.kind.bound()),
            );
        }
    };
    for e in effects {
        match e {
            Effect::Field(w) => check_write(cx, w),
            Effect::Window { inner, .. } => inner.iter().for_each(|w| check_write(cx, w)),
            Effect::Deity { .. } => cx.err(line, "a deity effect is a switch: no seals"),
            Effect::Director(_) => {}
            Effect::Crew(_) => {
                if endless {
                    cx.err(line, "a crew writ grows by numbered seals, not endless");
                }
            }
            Effect::Stash { armour, .. } => {
                if endless || *armour > 0 {
                    cx.err(line, "a stash grows by numbered seals; the armour is one of a kind");
                }
            }
            Effect::DraftRule { free_rerolls, screen_size } => {
                if endless {
                    cx.err(line, "draft_rule counts whole rerolls: seals must be a number, not endless");
                }
                if screen_size.is_some() {
                    cx.err(line, "screen_size is a maximum, not a sum: no seals");
                }
                if free_rerolls * top_n.max(1) > 2 {
                    cx.err(line, "free_rerolls × seals must be at most 2");
                }
            }
            Effect::OnEvent(o) => match &o.action {
                Action::SpawnCurrency { currency, amount, amount_per_island, cap, cap_per, cap_events, from_seal, .. } => {
                    if endless {
                        cx.err(line, "a generator pays whole coins: seals must be a number, not endless");
                    }
                    if *currency == Currency::Gem && from_seal.is_none_or(|s| s != top_n) {
                        cx.err(line, "gems stay scarce: a gem generator has no seals (or starts at the top seal: from_seal)");
                    }
                    // Island-scaled amounts are checked on island 1; their growth is the point
                    // (COINFALL-PASS-2 principle 1b), and caps count payouts.
                    let lin = from_seal.is_none();
                    let each = amount.at(top_n, lin) + amount_per_island.at(top_n, lin);
                    let limit = if *cap_per == CapPer::Island { SEAL_COINS_PER_ISLAND } else { SEAL_COINS_PER_DAY };
                    let total = if *cap_events { cap * each } else { cap * top_n };
                    if *currency == Currency::Coin && (total > limit || each > limit) {
                        cx.err(line, format!("at its top seal this generator pays up to {total} coins a {}; the seal limit is {limit}", cap_per.name()));
                    }
                }
                Action::TopUp { .. } | Action::TreeBursts { .. } | Action::StashFill { .. } | Action::Repay { .. } | Action::Store { .. } | Action::Release { .. } => {
                    if endless {
                        cx.err(line, "a top-up or a tree burst is whole coins: seals must be a number, not endless");
                    }
                }
                Action::Promote { cap, .. } => {
                    if endless {
                        cx.err(line, "promote caps are whole recruits: seals must be a number, not endless");
                    }
                    if cap * top_n > SEAL_PROMOTE_CAP {
                        cx.err(line, format!("at its top seal this promote cap is {}; the limit is {SEAL_PROMOTE_CAP}", cap * top_n));
                    }
                }
                Action::EmpowerFarmland { .. } => cx.err(line, "empower_farmland blesses one field: no seals"),
                Action::OpenScreen { .. } => cx.err(line, "bonus screens do not stack: no seals"),
            },
        }
    }
}

/// `effect_3` -> (3, None); `effect_3_inner` -> (3, Some(("inner", 1))); `effect_3_fallback_2` -> (3, Some(("fallback", 2))).
fn split_effect_name(name: &str) -> Option<(u32, Option<(String, u32)>)> {
    let rest = name.strip_prefix("effect_")?;
    let mut parts = rest.split('_');
    let n: u32 = parts.next()?.parse().ok()?;
    if n == 0 {
        return None;
    }
    let Some(role) = parts.next() else { return Some((n, None)) };
    if role != "inner" && role != "fallback" {
        return None;
    }
    let m = match parts.next() {
        None => 1,
        Some(m) => m.parse().ok().filter(|m| *m >= 1)?,
    };
    if parts.next().is_some() {
        return None;
    }
    Some((n, Some((role.to_string(), m))))
}

fn parse_effect(cx: &mut Ctx, sec: &Section, inner: &[&Section], fallback: &[&Section]) -> Option<Effect> {
    let verb = cx.str_req(sec, "verb")?;
    if verb != "window" && !inner.is_empty() {
        cx.err(inner[0].line, format!("[{}] only a window effect has inner writes", inner[0].name));
    }
    if verb != "deity" && !fallback.is_empty() {
        cx.err(fallback[0].line, format!("[{}] only a deity effect has fallback writes", fallback[0].name));
    }
    match verb.as_str() {
        "field_add" | "field_mul" | "field_set" => parse_field(cx, sec).map(Effect::Field),
        "window" => {
            cx.check_keys(sec, &["verb", "open", "close"]);
            let open = cx.enum_req(sec, "open", Event::parse, Event::names());
            let close = cx.enum_req(sec, "close", Event::parse, Event::names());
            if open.is_some() && open == close {
                cx.err(sec.line, "window: open and close must differ");
            }
            if open == Some(Event::Picked) || close == Some(Event::Picked) {
                cx.err(sec.line, "window: 'picked' cannot open or close a window");
            }
            if inner.is_empty() {
                cx.err(sec.line, format!("window [{}] needs [{}_inner] writes", sec.name, sec.name));
            }
            let writes: Vec<FieldWrite> = inner.iter().filter_map(|s| parse_inner_write(cx, s)).collect();
            Some(Effect::Window { open: open?, close: close?, inner: writes })
        }
        "on_event" => parse_on_event(cx, sec).map(Effect::OnEvent),
        "stash" => {
            cx.check_keys(sec, &["verb", "capacity", "armour", "armour_hits", "press", "press_cap"]);
            let capacity = cx.by_seal(sec, "capacity").unwrap_or(BySeal::one(0));
            if capacity.0.iter().any(|c| *c > 60) {
                cx.err(sec.line_of("capacity"), "stash: one writ holds at most 60 (the Coffer)");
            }
            let armour = cx.uint_opt(sec, "armour").unwrap_or(0);
            let armour_hits = cx.uint_opt(sec, "armour_hits").unwrap_or(0);
            if (armour > 0) != (armour_hits > 0) {
                cx.err(sec.line, "stash: armour and armour_hits (a night) go together");
            }
            let press = cx.uint_opt(sec, "press").unwrap_or(0);
            let press_cap = cx.by_seal(sec, "press_cap").unwrap_or(BySeal::one(0));
            if (press > 0) != press_cap.0.iter().any(|c| *c > 0) {
                cx.err(sec.line, "stash: press (coins a gem) and press_cap (gems an island) go together");
            }
            if press > 0 && press < 8 {
                cx.err(sec.line_of("press"), "stash: a gem costs at least 8 spilled coins");
            }
            Some(Effect::Stash { capacity, armour, armour_hits, press, press_cap })
        }
        "crew" => {
            cx.check_keys(sec, &["verb", "kind"]);
            cx.enum_req(sec, "kind", CrewKind::parse, CrewKind::names()).map(Effect::Crew)
        }
        "deity" => {
            cx.check_keys(sec, &["verb", "deities", "statue_buff"]);
            let deities = cx.enum_list(sec, "deities", Deity::parse, Deity::names());
            if deities.is_empty() {
                cx.err(sec.line, "deity: list at least one deity in 'deities'");
            }
            let statue_buff = cx.bool_opt(sec, "statue_buff").unwrap_or(false);
            if fallback.is_empty() {
                cx.err(sec.line, format!("deity [{}] needs a [{}_fallback] write (a bonus is never dead)", sec.name, sec.name));
            }
            let writes: Vec<FieldWrite> = fallback.iter().filter_map(|s| parse_inner_write(cx, s)).collect();
            Some(Effect::Deity { deities, statue_buff, fallback: writes })
        }
        "director_event" => {
            let kind = cx.str_req(sec, "kind")?;
            match kind.as_str() {
                "forced_surge" => {
                    cx.check_keys(sec, &["verb", "kind", "nights"]);
                    let nights = cx.uint_opt(sec, "nights").unwrap_or(1);
                    if !(1..=5).contains(&nights) {
                        cx.err(sec.line_of("nights"), "forced_surge: nights must be 1..=5");
                    }
                    Some(Effect::Director(DirectorEvent::ForcedSurge { nights }))
                }
                "night_mult" => {
                    cx.check_keys(sec, &["verb", "kind", "mult", "until"]);
                    let mult = cx.num_opt(sec, "mult");
                    match mult {
                        Some(m) if m > 1.0 && m <= 2.0 => {}
                        Some(_) => cx.err(sec.line_of("mult"), "night_mult: mult must be > 1.0 and <= 2.0"),
                        None => cx.err(sec.line, "night_mult: missing 'mult'"),
                    }
                    match cx.str_opt(sec, "until").as_deref() {
                        Some("island") => {}
                        _ => cx.err(sec.line_of("until"), "night_mult: until = \"island\" is required"),
                    }
                    Some(Effect::Director(DirectorEvent::NightMult { mult: mult? }))
                }
                o => {
                    cx.err(sec.line_of("kind"), format!("director_event: unknown kind '{o}' (known: forced_surge, night_mult)"));
                    None
                }
            }
        }
        "draft_rule" => {
            cx.check_keys(sec, &["verb", "free_rerolls", "screen_size"]);
            let free_rerolls = cx.uint_opt(sec, "free_rerolls").unwrap_or(0);
            let screen_size = cx.uint_opt(sec, "screen_size");
            if free_rerolls > 2 {
                cx.err(sec.line_of("free_rerolls"), "draft_rule: free_rerolls must be 0..=2");
            }
            if screen_size.is_some_and(|s| !(3..=5).contains(&s)) {
                cx.err(sec.line_of("screen_size"), "draft_rule: screen_size must be 3..=5");
            }
            if free_rerolls == 0 && screen_size.is_none() {
                cx.err(sec.line, "draft_rule: set free_rerolls or screen_size");
            }
            Some(Effect::DraftRule { free_rerolls, screen_size })
        }
        o => {
            cx.err(
                sec.line_of("verb"),
                format!("unknown verb '{o}' (known: field_add, field_mul, field_set, window, on_event, deity, director_event, draft_rule)"),
            );
            None
        }
    }
}

fn parse_inner_write(cx: &mut Ctx, sec: &Section) -> Option<FieldWrite> {
    match cx.str_req(sec, "verb").as_deref() {
        Some("field_add" | "field_mul" | "field_set") => parse_field(cx, sec),
        Some(o) => {
            cx.err(sec.line_of("verb"), format!("[{}]: inner and fallback sections take field_add/mul/set only, not '{o}'", sec.name));
            None
        }
        None => None,
    }
}

fn parse_field(cx: &mut Ctx, sec: &Section) -> Option<FieldWrite> {
    cx.check_keys(sec, FIELD_KEYS);
    let op = FieldOp::parse(&cx.str_req(sec, "verb")?)?;
    let class = cx.str_req(sec, "class");
    let field = cx.str_req(sec, "field");
    let (class, field) = (class?, field?);
    let info = cx.fields.get(&class, &field).cloned();
    let Some(info) = info else {
        cx.err(sec.line_of("field"), format!("{class}.{field} is not in the Coinfall field list (data/fields.txt)"));
        return None;
    };
    if info.ty == FieldType::Ref {
        cx.err(sec.line_of("field"), format!("{class}.{field} is a prefab holder; use it in 'prefab', not as a write"));
        return None;
    }
    let value = match sec.get("value") {
        None => {
            cx.err(sec.line, format!("[{}]: missing 'value'", sec.name));
            return None;
        }
        Some(Value::Bool(b)) => FieldValue::Bool(*b),
        Some(v) => match v.as_num() {
            Some(n) => FieldValue::Num(n),
            None => {
                cx.err(sec.line_of("value"), format!("value: expected a number or bool, got {}", v.kind()));
                return None;
            }
        },
    };
    let vline = sec.line_of("value");
    match (&value, info.ty) {
        (FieldValue::Bool(_), FieldType::Bool) => {
            if op != FieldOp::Set {
                cx.err(vline, format!("{class}.{field} is a bool: only field_set"));
            }
        }
        (FieldValue::Bool(_), _) => cx.err(vline, format!("{class}.{field} is a number; value must be a number")),
        (FieldValue::Num(_), FieldType::Bool) => cx.err(vline, format!("{class}.{field} is a bool; value must be true/false")),
        (FieldValue::Num(n), ty) => {
            if op == FieldOp::Mul && !(*n > 0.0 && *n <= 4.0) {
                cx.err(vline, "field_mul: value must be > 0 and <= 4");
            }
            if ty == FieldType::IntRange && op != FieldOp::Add {
                cx.err(vline, format!("{class}.{field} is a range: field_add only (both ends move)"));
            }
            if matches!(ty, FieldType::Int | FieldType::IntRange) && op != FieldOp::Mul && n.fract() != 0.0 {
                cx.err(vline, format!("{class}.{field} is an int: {} needs a whole value", op.name()));
            }
        }
    }
    let cap = cx.str_opt(sec, "cap");
    if let Some(c) = &cap {
        match cap_group(c) {
            None => cx.err(
                sec.line_of("cap"),
                format!("unknown cap group '{c}' (known: {})", CAP_GROUPS.iter().map(|g| g.id).collect::<Vec<_>>().join(", ")),
            ),
            Some(g) => {
                if g.class != class || g.field != field {
                    cx.err(sec.line_of("cap"), format!("cap group '{c}' covers {}.{}, not {class}.{field}", g.class, g.field));
                }
                let ok = match g.kind {
                    CapKind::SumMax(_) | CapKind::ValueMax(_) => op == FieldOp::Add,
                    CapKind::MulFloor(_) | CapKind::MulCeil(_) => op == FieldOp::Mul,
                };
                if !ok {
                    cx.err(sec.line_of("cap"), format!("cap group '{c}' does not fit {}", op.name()));
                }
                if let FieldValue::Num(n) = value {
                    let wrong_way = match g.kind {
                        CapKind::MulFloor(_) => n >= 1.0,
                        CapKind::MulCeil(_) => n <= 1.0,
                        _ => false,
                    };
                    if ok && wrong_way {
                        cx.err(vline, format!("cap group '{c}' bounds the multiplier on the other side: value {n} moves away from it"));
                    }
                }
            }
        }
    } else if let Some(g) = CAP_GROUPS.iter().find(|g| g.class == class && g.field == field).filter(|_| op != FieldOp::Set && !cx.uncapped_here(sec)) {
        cx.err(sec.line, format!("{class}.{field} is capped from all sources: add cap = \"{}\"", g.id));
    }
    let min = cx.num_opt(sec, "min");
    let max = cx.num_opt(sec, "max");
    if let (Some(a), Some(b)) = (min, max) {
        if a > b {
            cx.err(sec.line_of("min"), "min is above max");
        }
    }
    if op == FieldOp::Set && (min.is_some() || max.is_some()) {
        cx.err(sec.line, "field_set takes no min/max");
    }
    let per_player_over = cx.uint_opt(sec, "per_player_over");
    let per_player_add = cx.num_opt(sec, "per_player_add");
    if per_player_over.is_some() != per_player_add.is_some() {
        cx.err(sec.line, "per_player_over and per_player_add go together");
    }
    if per_player_add.is_some() && op != FieldOp::Add {
        cx.err(sec.line_of("per_player_add"), "per_player_add needs field_add");
    }
    if per_player_over.is_some_and(|o| o < 1) {
        cx.err(sec.line_of("per_player_over"), "per_player_over must be >= 1");
    }
    let prefab = cx.str_list(sec, "prefab");
    for p in &prefab {
        let ok = p
            .split_once('.')
            .and_then(|(c, f)| cx.fields.get(c, f))
            .is_some_and(|i| i.ty == FieldType::Ref);
        if !ok {
            cx.err(sec.line_of("prefab"), format!("prefab target '{p}' is not a prefab holder in data/fields.txt"));
        }
    }
    let reapply = cx.enum_list(sec, "reapply", Reapply::parse, Reapply::names());
    let uncapped = cx.bool_opt(sec, "uncapped").unwrap_or(false);
    if uncapped && (op != FieldOp::Add || cap.is_some()) {
        cx.err(sec.line_of("uncapped"), "uncapped is a field_add with no cap group");
    }
    Some(FieldWrite { op, class, field, value, cap, min, max, per_player_over, per_player_add, prefab, reapply, uncapped })
}

fn parse_on_event(cx: &mut Ctx, sec: &Section) -> Option<OnEvent> {
    let event = cx.enum_req(sec, "event", Event::parse, Event::names());
    let condition = cx.enum_opt(sec, "condition", Condition::parse, Condition::names());
    let chance = cx.num_opt(sec, "chance");
    if chance.is_some_and(|c| !(c > 0.0 && c <= 1.0)) {
        cx.err(sec.line_of("chance"), "chance must be > 0 and <= 1");
    }
    let once = cx.bool_opt(sec, "once").unwrap_or(false);
    let action = cx.str_req(sec, "action")?;
    let common = ["verb", "event", "condition", "chance", "once", "action"];
    let keys = |extra: &[&'static str]| -> Vec<&'static str> { common.iter().chain(extra.iter()).copied().collect() };
    let action = match action.as_str() {
        "spawn_currency" => {
            let k = keys(&[
                "currency", "amount", "amount_per_island", "at", "per", "per_divisor", "cap", "cap_per", "cap_events", "cap_per_player", "divide_by_players", "from_seal",
            ]);
            cx.check_keys(sec, &k);
            let currency = cx.enum_req(sec, "currency", Currency::parse, Currency::names());
            let amount = cx.by_seal(sec, "amount").unwrap_or(BySeal::one(0));
            if amount.0.contains(&0) {
                cx.err(sec.line_of("amount"), "spawn_currency: amount must be >= 1");
            }
            let amount_per_island = cx.by_seal(sec, "amount_per_island").unwrap_or(BySeal::one(0));
            let at = cx.enum_opt(sec, "at", Place::parse, Place::names()).unwrap_or(Place::Monarch);
            let cap_events = cx.bool_opt(sec, "cap_events").unwrap_or(false);
            let from_seal = cx.uint_opt(sec, "from_seal");
            if from_seal.is_some_and(|s| s < 2) {
                cx.err(sec.line_of("from_seal"), "from_seal must be >= 2 (seal 1 is the writ itself)");
            }
            let per = cx.str_opt(sec, "per");
            if let Some(p) = &per {
                if p != "working_farmlands" && p != "players" {
                    cx.err(sec.line_of("per"), format!("spawn_currency: unknown per '{p}' (known: working_farmlands, players)"));
                }
            }
            let per_divisor = cx.uint_opt(sec, "per_divisor").unwrap_or(1);
            if per_divisor == 0 {
                cx.err(sec.line_of("per_divisor"), "per_divisor must be >= 1");
            }
            let cap = cx.uint_opt(sec, "cap").unwrap_or(0);
            if cap == 0 {
                cx.err(sec.line, "spawn_currency: every generator needs a cap >= 1 (AUGMENTS §2.5)");
            }
            let cap_per = cx.enum_req(sec, "cap_per", CapPer::parse, CapPer::names());
            let cap_per_player = cx.bool_opt(sec, "cap_per_player").unwrap_or(false);
            let divide_by_players = cx.bool_opt(sec, "divide_by_players").unwrap_or(false);
            if cap_per_player && divide_by_players {
                cx.err(sec.line, "spawn_currency: cap_per_player and divide_by_players exclude each other");
            }
            Action::SpawnCurrency {
                currency: currency?,
                amount,
                amount_per_island,
                at,
                cap_events,
                from_seal,
                per,
                per_divisor,
                cap,
                cap_per: cap_per?,
                cap_per_player,
                divide_by_players,
            }
        }
        "top_up" => {
            cx.check_keys(sec, &keys(&["to", "to_per_island", "when_purse_at_most", "cap", "cap_per"]));
            let to = cx.by_seal(sec, "to");
            if to.is_none() {
                cx.err(sec.line, "top_up: needs 'to'");
            }
            let to_per_island = cx.by_seal(sec, "to_per_island").unwrap_or(BySeal::one(0));
            let when_purse_at_most = cx.by_seal(sec, "when_purse_at_most");
            let cap = cx.by_seal(sec, "cap").unwrap_or(BySeal::one(0));
            if cap.0.contains(&0) {
                cx.err(sec.line, "top_up: needs a cap >= 1 (payouts per cap_per)");
            }
            let cap_per = cx.enum_req(sec, "cap_per", CapPer::parse, CapPer::names());
            Action::TopUp { to: to?, to_per_island, when_purse_at_most, cap, cap_per: cap_per? }
        }
        "tree_bursts" => {
            cx.check_keys(sec, &keys(&["bursts", "min_each", "gem_chance", "gem_cap"]));
            let bursts = cx.by_seal(sec, "bursts").unwrap_or(BySeal::one(0));
            if bursts.0.iter().any(|b| *b == 0 || *b > 2) {
                cx.err(sec.line_of("bursts"), "tree_bursts: bursts must be 1 or 2 per writ");
            }
            let min_each = cx.by_seal(sec, "min_each").unwrap_or(BySeal::one(0));
            if min_each.0.iter().any(|m| *m > 3) {
                cx.err(sec.line_of("min_each"), "tree_bursts: min_each is at most 3");
            }
            let gem_chance = cx.num_opt(sec, "gem_chance").unwrap_or(0.0);
            if !(0.0..=0.25).contains(&gem_chance) {
                cx.err(sec.line_of("gem_chance"), "tree_bursts: gem_chance must be 0..0.25");
            }
            let gem_cap = cx.uint_opt(sec, "gem_cap").unwrap_or(0);
            if (gem_chance > 0.0) != (gem_cap > 0) {
                cx.err(sec.line, "tree_bursts: gem_chance and gem_cap (gems a day) go together");
            }
            Action::TreeBursts { bursts, min_each, gem_chance, gem_cap }
        }
        "stash_fill" => {
            cx.check_keys(sec, &keys(&["amount", "amount_per_island", "grow", "else_castle", "cap", "cap_per"]));
            let amount = cx.by_seal(sec, "amount").unwrap_or(BySeal::one(0));
            let amount_per_island = cx.by_seal(sec, "amount_per_island").unwrap_or(BySeal::one(0));
            let grow = cx.uint_opt(sec, "grow").unwrap_or(0);
            let else_castle = cx.uint_opt(sec, "else_castle").unwrap_or(0);
            let cap = cx.uint_opt(sec, "cap").unwrap_or(0);
            if cap == 0 {
                cx.err(sec.line, "stash_fill: needs a cap >= 1 (fills per cap_per)");
            }
            let cap_per = cx.enum_req(sec, "cap_per", CapPer::parse, CapPer::names());
            Action::StashFill { amount, amount_per_island, grow, else_castle, cap, cap_per: cap_per? }
        }
        "store" => {
            cx.check_keys(sec, &keys(&["amount", "blessed", "cap", "cap_per_island"]));
            let amount = cx.uint_opt(sec, "amount").unwrap_or(0);
            let blessed = cx.uint_opt(sec, "blessed").unwrap_or(amount);
            let cap = cx.uint_opt(sec, "cap").unwrap_or(0);
            if amount == 0 || cap == 0 {
                cx.err(sec.line, "store: needs amount >= 1 and a cap >= 1");
            }
            let cap_per_island = cx.uint_opt(sec, "cap_per_island").unwrap_or(0);
            if event.is_some_and(|e| e != Event::Harvest) {
                cx.err(sec.line_of("event"), "store fills at harvest");
            }
            Action::Store { amount, blessed, cap, cap_per_island }
        }
        "release" => {
            cx.check_keys(sec, &keys(&["share"]));
            let share = cx.num_opt(sec, "share").unwrap_or(0.0);
            if !(share > 0.0 && share <= 1.0) {
                cx.err(sec.line_of("share"), "release: share must be > 0 and <= 1");
            }
            Action::Release { share }
        }
        "repay" => {
            cx.check_keys(sec, &keys(&["share", "cap", "cap_per_island"]));
            let share = cx.num_opt(sec, "share").unwrap_or(0.0);
            if !(share > 0.0 && share <= 1.0) {
                cx.err(sec.line_of("share"), "repay: share must be > 0 and <= 1");
            }
            let cap = cx.uint_opt(sec, "cap").unwrap_or(0);
            if cap == 0 {
                cx.err(sec.line, "repay: needs a cap >= 1 (coins a day)");
            }
            let cap_per_island = cx.uint_opt(sec, "cap_per_island").unwrap_or(0);
            Action::Repay { share, cap, cap_per_island }
        }
        "promote" => {
            cx.check_keys(sec, &keys(&["tools", "cap", "cap_per", "divide_by_players"]));
            let tools = cx.enum_list(sec, "tools", Tool::parse, Tool::names());
            if tools.is_empty() {
                cx.err(sec.line, "promote: list at least one tool");
            }
            let cap = cx.uint_opt(sec, "cap").unwrap_or(0);
            if cap == 0 {
                cx.err(sec.line, "promote: needs a cap >= 1");
            }
            let cap_per = cx.enum_req(sec, "cap_per", CapPer::parse, CapPer::names());
            let divide_by_players = cx.bool_opt(sec, "divide_by_players").unwrap_or(false);
            Action::Promote { tools, cap, cap_per: cap_per?, divide_by_players }
        }
        "empower_farmland" => {
            cx.check_keys(sec, &keys(&["target"]));
            let target = cx.enum_req(sec, "target", FarmTarget::parse, FarmTarget::names())?;
            Action::EmpowerFarmland { target }
        }
        "open_screen" => {
            cx.check_keys(sec, &keys(&["tier", "who", "waive_gates"]));
            let tier = cx.enum_req(sec, "tier", Tier::parse, Tier::names());
            if tier.is_some_and(|t| t != Tier::Crown) {
                cx.err(sec.line_of("tier"), "open_screen: bonus screens are Crown screens");
            }
            let who = cx.enum_req(sec, "who", Who::parse, Who::names());
            let waive_gates = cx.bool_opt(sec, "waive_gates").unwrap_or(false);
            Action::OpenScreen { tier: tier?, who: who?, waive_gates }
        }
        o => {
            cx.err(
                sec.line_of("action"),
                format!("on_event: unknown action '{o}' (known: spawn_currency, top_up, tree_bursts, stash_fill, repay, store, release, promote, empower_farmland, open_screen)"),
            );
            return None;
        }
    };
    let event = event?;
    if event == Event::Picked && once {
        cx.err(sec.line_of("once"), "'picked' already fires once");
    }
    // The draft engine opens a later bonus screen once, at the first matching event after the
    // pick; say so in the file rather than leave `once` meaning nothing.
    if matches!(action, Action::OpenScreen { .. }) && event != Event::Picked && !once {
        cx.err(sec.line, "open_screen on a later event fires once: set once = true");
    }
    if condition.is_some() && event != Event::DayStart {
        cx.err(sec.line_of("condition"), "conditions are read at day_start only");
    }
    if condition == Some(Condition::Winter) && matches!(action, Action::OpenScreen { .. }) {
        cx.err(sec.line_of("condition"), "winter gates a payout, not a bonus screen");
    }
    if matches!(action, Action::Repay { .. }) && event != Event::DayStart {
        cx.err(sec.line_of("action"), "repay pays at day_start");
    }
    if matches!(action, Action::TreeBursts { .. }) && event != Event::TreeFelled {
        cx.err(sec.line_of("action"), "tree_bursts listens to tree_felled");
    }
    Some(OnEvent { event, condition, chance, once, action })
}

/// Lists by seal have one entry per seal; a top-up never fills past the comfortable bag
/// (COINFALL-PASS-2 C5).
pub const TOP_UP_MAX: u32 = 40;
fn check_by_seal(cx: &mut Ctx, line: usize, seals: Seals, effects: &[Effect]) {
    let n = seals.max().unwrap_or(1);
    let mut lists: Vec<(&str, &BySeal)> = Vec::new();
    for e in effects {
        let Effect::OnEvent(o) = e else { continue };
        match &o.action {
            Action::SpawnCurrency { amount, amount_per_island, from_seal, .. } => {
                lists.extend([("amount", amount), ("amount_per_island", amount_per_island)]);
                if from_seal.is_some_and(|s| s > n) {
                    cx.err(line, format!("from_seal is past the writ's {n} seals"));
                }
            }
            Action::TopUp { to, to_per_island, when_purse_at_most, cap, .. } => {
                lists.extend([("to", to), ("to_per_island", to_per_island), ("cap", cap)]);
                if let Some(m) = when_purse_at_most {
                    lists.push(("when_purse_at_most", m));
                }
                for s in 1..=n {
                    // Island 5 is where the doc reads a scaled top-up.
                    let v = to.at(s, false) + 5 * to_per_island.at(s, false);
                    if v > TOP_UP_MAX {
                        cx.err(line, format!("top_up at seal {s} fills to {v} on island 5; a top-up never passes {TOP_UP_MAX} (the comfortable bag)"));
                    }
                }
            }
            Action::TreeBursts { bursts, min_each, .. } => lists.extend([("bursts", bursts), ("min_each", min_each)]),
            Action::StashFill { amount, amount_per_island, .. } => lists.extend([("amount", amount), ("amount_per_island", amount_per_island)]),
            _ => {}
        }
    }
    for e in effects {
        if let Effect::Stash { capacity, press_cap, .. } = e {
            lists.extend([("capacity", capacity), ("press_cap", press_cap)]);
        }
    }
    for (k, l) in lists {
        if l.0.len() > 1 && l.0.len() as u32 != n {
            cx.err(line, format!("{k}: a list by seal needs {n} entries, one per seal"));
        }
    }
}

/// Scope must match the side each verb runs on (AUGMENTS §5.3).
fn check_scope(cx: &mut Ctx, line: usize, scope: Scope, effects: &[Effect]) {
    let mut writes: Vec<&FieldWrite> = Vec::new();
    for e in effects {
        match e {
            Effect::Field(w) => writes.push(w),
            Effect::Window { inner, .. } => writes.extend(inner.iter()),
            Effect::Deity { fallback, .. } => {
                writes.extend(fallback.iter());
                if scope != Scope::All {
                    cx.err(line, "a deity effect changes what every peer reads: scope must be all");
                }
            }
            Effect::OnEvent(o) => {
                if matches!(o.action, Action::TreeBursts { .. } | Action::Store { .. } | Action::Release { .. }) && !matches!(scope, Scope::Kingdom | Scope::All) {
                    cx.err(line, "tree_bursts and the granary are the kingdom's: scope kingdom");
                }
                let host_action = matches!(o.action, Action::SpawnCurrency { .. } | Action::Promote { .. } | Action::EmpowerFarmland { .. });
                if host_action && scope == Scope::Personal {
                    cx.err(line, "spawn_currency / promote / empower_farmland run on the host: not in a personal writ");
                }
                if let Action::SpawnCurrency { cap_per_player, divide_by_players, .. } = o.action {
                    if matches!(scope, Scope::Kingdom | Scope::All) && !cap_per_player && !divide_by_players {
                        cx.err(line, "a kingdom-wide generator's cap must be divided by the player count (divide_by_players = true) or be per player (cap_per_player = true)");
                    }
                }
            }
            Effect::Stash { .. } => {
                if !matches!(scope, Scope::Personal | Scope::All) {
                    cx.err(line, "a stash is the monarch's own: scope personal or all");
                }
            }
            Effect::Director(_) | Effect::DraftRule { .. } | Effect::Crew(_) => {}
        }
    }
    for w in writes {
        let side = cx.fields.get(&w.class, &w.field).map(|i| i.side);
        match (scope, side) {
            (Scope::Personal, Some(Side::Host)) => {
                cx.err(line, format!("{}.{} is applied on the host; a personal writ writes owner-side fields only", w.class, w.field))
            }
            (Scope::Kingdom | Scope::Area, Some(Side::Owner)) => cx.err(
                line,
                format!("{}.{} belongs to a monarch's machine; a kingdom or area writ cannot write it", w.class, w.field),
            ),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ft() -> FieldTable {
        FieldTable::builtin()
    }

    const GOOD: &str = r#"
[card]
id = "test_writ"
number = 900
name = "Test Writ"
tier = "gem"
scope = "kingdom"
banner = "yew"
tags = ["night"]
text = "Under a red sky, arrows burn."
set = "later"

[effect_1]
verb = "window"
open = "red_moon_start"
close = "red_moon_clear"

[effect_1_inner]
verb = "field_set"
class = "Arrow"
field = "isFireArrow"
value = true
reapply = "Arrow.OnEnable"

[effect_1_inner_2]
verb = "field_set"
class = "Arrow"
field = "damageTicks"
value = 3
"#;

    #[test]
    fn good_card_parses_with_defaults() {
        let c = parse_card(GOOD, &ft()).unwrap();
        assert_eq!(c.tier, Tier::Gem);
        assert_eq!(c.power_weight, 6);
        assert_eq!(c.threat_tags, vec![Axis::Archer, Axis::Tower]);
        let Effect::Window { inner, .. } = &c.effects[0] else { panic!() };
        assert_eq!(inner.len(), 2);
        assert_eq!(inner[0].reapply, vec![Reapply::ArrowEnable]);
    }

    fn expect_err(src: &str, needle: &str) {
        match parse_card(src, &ft()) {
            Ok(_) => panic!("expected an error containing '{needle}'"),
            Err(issues) => assert!(
                issues.iter().any(|i| i.msg.contains(needle)),
                "no issue contains '{needle}': {issues:?}"
            ),
        }
    }

    #[test]
    fn rejects_unknown_verb_field_and_key() {
        expect_err(&GOOD.replace("verb = \"window\"", "verb = \"summon\""), "unknown verb 'summon'");
        expect_err(&GOOD.replace("isFireArrow", "isLaser"), "Arrow.isLaser is not in the Coinfall field list");
        expect_err(&GOOD.replace("set = \"later\"", "set = \"later\"\ncolour = \"red\""), "unknown key 'colour'");
        expect_err(&GOOD.replace("[effect_1_inner_2]", "[effect_1_extra]"), "unknown section [effect_1_extra]");
        expect_err(&GOOD.replace("tier = \"gem\"", "tier = \"prismatic\""), "unknown 'prismatic'");
    }

    #[test]
    fn rejects_wrong_value_types() {
        expect_err(&GOOD.replace("value = true", "value = 2"), "is a bool; value must be true/false");
        expect_err(&GOOD.replace("value = 3", "value = 2.5"), "is an int");
        expect_err(&GOOD.replace("verb = \"field_set\"\nclass = \"Arrow\"\nfield = \"isFireArrow\"", "verb = \"field_mul\"\nclass = \"Arrow\"\nfield = \"isFireArrow\""), "only field_set");
    }

    const FIELD: &str = r#"
[card]
id = "t"
number = 901
name = "T"
tier = "copper"
scope = "kingdom"
banner = "yew"
text = "x"
set = "later"

[effect_1]
verb = "field_add"
class = "Archer"
field = "_cooldownReduction"
value = 0.15
cap = "archer_cooldown"
"#;

    #[test]
    fn seals_parse_and_scale() {
        let two = FIELD.replace("set = \"later\"", "set = \"later\"\nseals = 2");
        let c = parse_card(&two, &ft()).unwrap();
        assert_eq!(c.seals, Seals::Max(2));
        assert_eq!((c.seals.strength(2), c.seals.top_strength()), (2.0, 2.0));
        assert_eq!(c.seals.total_weight(3, 2), 6);
        let e = parse_card(&FIELD.replace("set = \"later\"", "set = \"later\"\nseals = \"endless\"\nfade = 0.5").replace("0.15", "0.1"), &ft()).unwrap();
        assert_eq!(e.seals, Seals::Endless { fade: 0.5 });
        assert!((e.seals.top_strength() - 2.0).abs() < 1e-12);
        assert!((e.seals.strength(3) - 1.75).abs() < 1e-12);
        assert_eq!(parse_card(FIELD, &ft()).unwrap().seals, Seals::Unique);
        expect_err(&FIELD.replace("set = \"later\"", "set = \"later\"\nseals = 1"), "seals: a whole number 2..=12");
        expect_err(&FIELD.replace("set = \"later\"", "set = \"later\"\nseals = 13"), "seals: a whole number 2..=12");
        expect_err(&FIELD.replace("set = \"later\"", "set = \"later\"\nfade = 0.5"), "fade goes with seals");
        expect_err(&FIELD.replace("set = \"later\"", "set = \"later\"\nseals = \"endless\"\nfade = 0.95"), "fade must be 0.3..=0.9");
    }

    #[test]
    fn seals_respect_cap_groups() {
        // 0.15 × 3 = 0.45 is past archer_cooldown's 0.35; 0.15 × 2 fits.
        expect_err(&FIELD.replace("set = \"later\"", "set = \"later\"\nseals = 3"), "past cap group 'archer_cooldown'");
        // A standing writ at its limit: 0.15 / (1 - 0.6) = 0.375, past 0.35.
        expect_err(&FIELD.replace("set = \"later\"", "set = \"later\"\nseals = \"endless\""), "past cap group 'archer_cooldown'");
        // A sealed write needs a cap group.
        let p = FIELD
            .replace("set = \"later\"", "set = \"later\"\nseals = 2")
            .replace("class = \"Archer\"", "class = \"Steed\"")
            .replace("_cooldownReduction", "walkSpeed")
            .replace("field_add", "field_mul")
            .replace("0.15", "1.1")
            .replace("scope = \"kingdom\"", "scope = \"personal\"")
            .replace("banner = \"yew\"", "banner = \"saddle\"")
            .replace("cap = \"archer_cooldown\"\n", "");
        expect_err(&p, "each need a cap group");
        // A multiplier that moves away from its group's bound.
        let w = FIELD
            .replace("class = \"Archer\"", "class = \"Beggar\"")
            .replace("_cooldownReduction", "walkSpeed")
            .replace("field_add", "field_mul")
            .replace("0.15", "0.9")
            .replace("archer_cooldown", "beggar_walk_speed");
        expect_err(&w, "on the other side");
        assert!(parse_card(&w.replace("0.9", "1.2"), &ft()).is_ok());
        expect_err(&w.replace("0.9", "1.2").replace("set = \"later\"", "set = \"later\"\nseals = 4"), "past cap group 'beggar_walk_speed'");
    }

    #[test]
    fn switches_and_special_tiers_never_seal() {
        let set = r#"
[card]
id = "s"
name = "S"
tier = "gem"
scope = "kingdom"
banner = "yew"
text = "x"
seals = 2

[effect_1]
verb = "field_set"
class = "Arrow"
field = "canBounce"
value = true
"#;
        expect_err(set, "field_set is a switch");
        let crown = FIELD.replace("tier = \"copper\"", "tier = \"crown\"").replace("set = \"later\"", "set = \"later\"\nseals = 2");
        expect_err(&crown, "a Crown is one of a kind");
        let gm = r#"
[card]
id = "g"
name = "G"
tier = "greedmark"
scope = "kingdom"
text = "x"
seals = 2

[effect_1]
verb = "director_event"
kind = "forced_surge"
"#;
        expect_err(gm, "a Greedmark repeats by rule");
        let gen = r#"
[card]
id = "c"
name = "C"
tier = "copper"
scope = "area"
banner = "sheaf"
text = "x"
seals = 3

[effect_1]
verb = "on_event"
event = "day_start"
action = "spawn_currency"
currency = "coin"
amount = 1
cap = 5
cap_per = "day"
cap_per_player = true
"#;
        expect_err(gen, "the seal limit is 12");
        assert!(parse_card(&gen.replace("cap = 5", "cap = 4"), &ft()).is_ok());
        expect_err(&gen.replace("currency = \"coin\"", "currency = \"gem\""), "gems stay scarce");
        expect_err(&gen.replace("seals = 3", "seals = \"endless\""), "not endless");
        let rule = r#"
[card]
id = "r"
name = "R"
tier = "copper"
scope = "personal"
tags = "meta"
text = "x"
seals = 3

[effect_1]
verb = "draft_rule"
free_rerolls = 1
"#;
        expect_err(rule, "free_rerolls × seals must be at most 2");
        assert!(parse_card(&rule.replace("seals = 3", "seals = 2"), &ft()).is_ok());
        expect_err(&rule.replace("free_rerolls = 1", "screen_size = 4").replace("seals = 3", "seals = 2"), "screen_size is a maximum");
        // A standing writ must always be offerable.
        let st = FIELD.replace("0.15", "0.1").replace("set = \"later\"", "set = \"later\"\nseals = \"endless\"\nfade = 0.5\nexcludes = \"other\"");
        expect_err(&st, "must always be offerable");
    }

    #[test]
    fn field_set_on_a_capped_field_needs_no_cap() {
        // A switch overrides the value; it is not a stacking source.
        let s = FIELD.replace("field = \"_cooldownReduction\"", "field = \"fleeRange\"").replace("field_add", "field_set").replace("0.15", "0").replace("cap = \"archer_cooldown\"\n", "");
        assert!(parse_card(&s, &ft()).is_ok(), "{:?}", parse_card(&s, &ft()).err());
    }

    #[test]
    fn caps_are_checked() {
        assert!(parse_card(FIELD, &ft()).is_ok());
        expect_err(&FIELD.replace("cap = \"archer_cooldown\"\n", ""), "capped from all sources");
        expect_err(&FIELD.replace("archer_cooldown", "nope"), "unknown cap group 'nope'");
        expect_err(&FIELD.replace("cap = \"archer_cooldown\"", "cap = \"perfect_arrow\""), "covers Archer.perfectArrowProbability");
        expect_err(&FIELD.replace("field_add", "field_mul").replace("0.15", "1.2"), "does not fit field_mul");
    }

    #[test]
    fn scope_sides_are_checked() {
        expect_err(&FIELD.replace("scope = \"kingdom\"", "scope = \"personal\""), "a personal writ writes owner-side fields only");
        let p = FIELD
            .replace("class = \"Archer\"", "class = \"Steed\"")
            .replace("_cooldownReduction", "walkSpeed")
            .replace("cap = \"archer_cooldown\"\n", "");
        expect_err(&p, "a kingdom or area writ cannot write it");
        assert!(parse_card(&p.replace("scope = \"kingdom\"", "scope = \"personal\""), &ft()).is_ok());
    }

    #[test]
    fn gates_are_checked() {
        let crown = FIELD.replace("tier = \"copper\"", "tier = \"crown\"\ngate = \"yew>=3 or statue:archer\"");
        let c = parse_card(&crown, &ft()).unwrap();
        assert_eq!(
            c.gate.unwrap().any,
            vec![GateCond::Banner { banner: Banner::Yew, min: 3, personal: false }, GateCond::Statue(Deity::Archer)]
        );
        assert_eq!(c.power_weight, 10);
        // Pass 2: a Copper may carry a gate (the season gate of Winter Stores, critique C12).
        let c = parse_card(&FIELD.replace("tier = \"copper\"", "tier = \"copper\"\ngate = \"season:autumn,winter\""), &ft()).unwrap();
        assert_eq!(c.gate.unwrap().any, vec![GateCond::Season(vec![Season::Autumn, Season::Winter])]);
        expect_err(&FIELD.replace("tier = \"copper\"", "tier = \"copper\"\ngate = \"season:monsoon\""), "unknown season");
        expect_err(&crown.replace("statue:archer", "statue:dragon"), "unknown deity 'dragon'");
        expect_err(&crown.replace("yew>=3", "yew>3"), "bad gate condition");
        expect_err(&crown.replace("yew>=3", "yew>=0"), "must be 1..=20");
        assert_eq!(
            Gate::parse("personal:saddle>=3").unwrap().any,
            vec![GateCond::Banner { banner: Banner::Saddle, min: 3, personal: true }]
        );
        assert!(Gate::parse("hermit_housed or portal_destroyed").is_ok());
        assert!(Gate::parse("yew>=3 or ").is_err());
    }

    #[test]
    fn greedmark_rules() {
        let g = r#"
[card]
id = "g"
number = 902
name = "G"
tier = "greedmark"
scope = "kingdom"
text = "x"
set = "later"

[effect_1]
verb = "director_event"
kind = "forced_surge"
nights = 2
"#;
        let c = parse_card(g, &ft()).unwrap();
        assert_eq!(c.power_weight, 0);
        assert_eq!(c.effects, vec![Effect::Director(DirectorEvent::ForcedSurge { nights: 2 })]);
        expect_err(&g.replace("scope = \"kingdom\"", "scope = \"kingdom\"\nbanner = \"yew\""), "carries no banner");
        expect_err(&g.replace("scope = \"kingdom\"", "scope = \"kingdom\"\npower_weight = 4"), "power_weight is 0");
        expect_err(&g.replace("tier = \"greedmark\"", "tier = \"gem\"\nbanner = \"yew\""), "only Greedmarks may use it");
        expect_err(&FIELD.replace("tier = \"copper\"", "tier = \"greedmark\"").replace("banner = \"yew\"\n", ""), "needs a director_event");
        expect_err(&g.replace("forced_surge", "flood"), "unknown kind 'flood'");
    }

    #[test]
    fn generators_need_caps_and_player_division() {
        let src = r#"
[card]
id = "gen"
number = 903
name = "Gen"
tier = "copper"
scope = "kingdom"
banner = "bounty"
text = "x"
set = "later"

[effect_1]
verb = "on_event"
event = "day_start"
action = "spawn_currency"
currency = "coin"
amount = 1
cap = 6
cap_per = "day"
divide_by_players = true
"#;
        assert!(parse_card(src, &ft()).is_ok());
        expect_err(&src.replace("divide_by_players = true\n", ""), "divided by the player count");
        expect_err(&src.replace("cap = 6\n", ""), "needs a cap");
        expect_err(&src.replace("scope = \"kingdom\"", "scope = \"personal\""), "run on the host");
        expect_err(&src.replace("event = \"day_start\"", "event = \"picked\"\ncondition = \"no_wall_lost\""), "read at day_start only");
        let later_screen = src.replace(
            "action = \"spawn_currency\"\ncurrency = \"coin\"\namount = 1\ncap = 6\ncap_per = \"day\"\ndivide_by_players = true\n",
            "action = \"open_screen\"\ntier = \"crown\"\nwho = \"crew\"\n",
        );
        expect_err(&later_screen, "set once = true");
        assert!(parse_card(&later_screen.replace("who = \"crew\"", "who = \"crew\"\nonce = true"), &ft()).is_ok());
    }

    #[test]
    fn effect_numbering_and_window_rules() {
        expect_err(&FIELD.replace("[effect_1]", "[effect_2]"), "numbered 1, 2, 3");
        expect_err(&GOOD.replace("[effect_1_inner]", "[effect_1_fallback]"), "only a deity effect has fallback writes");
        let no_inner = GOOD.split("[effect_1_inner]").next().unwrap().to_string();
        expect_err(&no_inner, "needs [effect_1_inner] writes");
    }

    #[test]
    fn deity_needs_all_scope_and_fallback() {
        let src = r#"
[card]
id = "d"
number = 904
name = "D"
tier = "crown"
scope = "all"
banner = "bastion"
text = "x"
set = "later"

[effect_1]
verb = "deity"
deities = ["knight", "pike"]
statue_buff = true

[effect_1_fallback]
verb = "field_mul"
class = "Knight"
field = "_slashCooldown"
value = 0.8
cap = "knight_slash_cooldown"
"#;
        assert!(parse_card(src, &ft()).is_ok());
        expect_err(&src.replace("scope = \"all\"", "scope = \"kingdom\""), "scope must be all");
        expect_err(src.split("[effect_1_fallback]").next().unwrap(), "needs a [effect_1_fallback] write");
    }

    /// The writ example in AUGMENTS §5.3 validates as written.
    #[test]
    fn augments_example_validates() {
        let doc = include_str!("../../../docs/design/AUGMENTS.md").replace("\r\n", "\n");
        let start = doc.find("```toml\n[card]").expect("AUGMENTS §5.3 has a ```toml writ example") + "```toml\n".len();
        let len = doc[start..].find("```").unwrap();
        let c = parse_card(&doc[start..start + len], &ft()).expect("the AUGMENTS example validates");
        assert_eq!((c.id.as_str(), c.number, c.set, c.power_weight), ("red_sky_embers", 0, SetKind::Later, 6));
    }

    #[test]
    fn effect_name_split() {
        assert_eq!(split_effect_name("effect_3"), Some((3, None)));
        assert_eq!(split_effect_name("effect_3_inner"), Some((3, Some(("inner".into(), 1)))));
        assert_eq!(split_effect_name("effect_3_fallback_2"), Some((3, Some(("fallback".into(), 2)))));
        assert_eq!(split_effect_name("effect_0"), None);
        assert_eq!(split_effect_name("effect_1_inner_0"), None);
        assert_eq!(split_effect_name("effects"), None);
    }

    #[test]
    fn builtin_field_table_loads() {
        let t = ft();
        assert!(t.get("Archer", "_cooldownReduction").is_some());
        assert_eq!(t.get("Player", "timeBetweenCoins").unwrap().side, Side::Owner);
        for g in CAP_GROUPS {
            assert!(t.get(g.class, g.field).is_some(), "cap group {} names a field we do not list", g.id);
        }
        assert!(FieldTable::parse("A b float host\nA b int host\n").is_err());
        assert!(FieldTable::parse("A b vec host\n").is_err());
    }

    /// Every listed class.field exists in the game's own dump with the listed type (names and
    /// types only), when the dump is reachable: KMP_DUMP, or a dump/ folder in this checkout or
    /// any folder above it (an agent worktree sits inside the main checkout, which has dump/).
    #[test]
    fn fields_exist_in_dump() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let sub = "cpp2il-diffable-cs/DiffableCs/Assembly-CSharp";
        let dir = match std::env::var_os("KMP_DUMP") {
            Some(d) => std::path::PathBuf::from(d).join(sub),
            None => root
                .canonicalize()
                .unwrap_or(root.clone())
                .ancestors()
                .map(|a| a.join("dump").join(sub))
                .find(|d| d.is_dir())
                .unwrap_or_else(|| root.join("dump").join(sub)),
        };
        if !dir.is_dir() {
            eprintln!("fields_exist_in_dump: no dump at {} (set KMP_DUMP); skipped", dir.display());
            return;
        }
        let mut missing = Vec::new();
        for (key, info) in &ft().fields {
            let (class, field) = key.split_once('.').unwrap();
            let text = std::fs::read_to_string(dir.join(format!("{class}.cs"))).unwrap_or_default();
            let needle = format!(" {field}; //Field offset");
            let Some(line) = text.lines().find(|l| l.contains(&needle)) else {
                missing.push(key.clone());
                continue;
            };
            let ty_ok = match info.ty {
                FieldType::Float => line.contains(&format!(" float {field};")),
                FieldType::Int => line.contains(&format!(" int {field};")),
                FieldType::Bool => line.contains(&format!(" bool {field};")),
                FieldType::Ref => true,
                FieldType::IntRange => line.contains(&format!(" IntRange {field};")),
            };
            if !ty_ok {
                missing.push(format!("{key} (type differs from fields.txt: {})", line.trim()));
            }
        }
        assert!(missing.is_empty(), "not in the dump: {missing:?}");
    }
}
