//! Config defaults (DIFFICULTY.md §9.1), the tier ladder (§6) and the fitted tables
//! (`E_ref`, `e_N`; DIFFICULTY-SIM.md). Every number is a provisional default, to be refit
//! from telemetry (§9).

/// The six-step ladder (§6). Index = `[director] tier`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TierId {
    Dusk = 0,
    Nightfall = 1,
    Gloam = 2,
    Blackwater = 3,
    HollowMoon = 4,
    LastLight = 5,
}

impl TierId {
    pub const ALL: [TierId; 6] = [
        TierId::Dusk,
        TierId::Nightfall,
        TierId::Gloam,
        TierId::Blackwater,
        TierId::HollowMoon,
        TierId::LastLight,
    ];

    pub fn from_index(i: usize) -> Option<TierId> {
        Self::ALL.get(i).copied()
    }

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn name(self) -> &'static str {
        LADDER[self.index()].name
    }

    /// The step above, if any.
    pub fn next(self) -> Option<TierId> {
        Self::from_index(self.index() + 1)
    }
}

/// One ladder step (§6). Each step keeps every rule below it; the fields here are already
/// cumulative (a Last Light value includes everything from Dusk up).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tier {
    pub id: TierId,
    pub name: &'static str,
    /// The one rule this step adds, in words.
    pub rule: &'static str,
    /// Pressure slope on top of `E_ref`: `S_tier(n) = kappa * E_ref(n) * g^(n-1)`.
    pub g: f64,
    pub k_up: f64,
    /// The knee of the follow curve (not a clamp; `k_tail` keeps paying above it).
    pub ceil: f64,
    pub floor: f64,
    /// Share of the wave that may become elites.
    pub elite_share: f64,
    /// Modifiers an elite may roll (3 = the Last Light champion).
    pub max_mods: u8,
    /// Share of TrollWeak/ToughTroll blueprints that may be converted to variants.
    pub convert_max: f64,
    pub surge_every: u32,
    /// First run night elites may appear.
    pub elites_from_n: u32,
    /// Bank cap, x T (1.5; 2.0 at Last Light, §4.2).
    pub bank_cap: f64,
    /// Farm and hunt payout multiplier (Blackwater+: 0.8, min 1 coin).
    pub farm_payout: f64,
    /// Merchant payout multiplier (Blackwater+: 0.75).
    pub merchant_payout: f64,
    /// Draft: extra reroll price (Blackwater+: +1).
    pub reroll_extra: u32,
    /// Draft: coins paid for a skip (3; Blackwater 1; Last Light 0).
    pub skip_pay: u32,
    /// Draft: share of screens that offer a Greedmark (0.20; Blackwater+ 0.35).
    pub greedmark_share: f64,
    /// Draft: Gem pity on (off at Last Light).
    pub gem_pity: bool,
    /// Surges may come from both sides (Hollow Moon+).
    pub both_sides_surge: bool,
    /// Behaviour kinds come this many nights earlier (Hollow Moon+: 6).
    pub behaviour_shift: u32,
    /// Vanilla bosses (never BossWithStealer) start this many levels up (Last Light: 1).
    pub boss_start_levels: u8,
    /// Day length multiplier on `secondsPerInGameHour` (Last Light: 0.85).
    pub day_length: f64,
    /// Minimum run nights between two stress-relief Quiet nights (0 = no limit; Last Light 12).
    pub relief_cooldown: u32,
    /// `tier_volume` in the vanilla count product (§7): 1.0 at every step.
    pub tier_volume: f64,
}

const fn base(id: TierId, name: &'static str, rule: &'static str) -> Tier {
    Tier {
        id,
        name,
        rule,
        g: 1.0015,
        k_up: 0.5,
        ceil: 1.35,
        floor: 0.85,
        elite_share: 0.10,
        max_mods: 1,
        convert_max: 0.35,
        surge_every: 6,
        elites_from_n: 6,
        bank_cap: 1.5,
        farm_payout: 1.0,
        merchant_payout: 1.0,
        reroll_extra: 0,
        skip_pay: 3,
        greedmark_share: 0.20,
        gem_pity: true,
        both_sides_surge: false,
        behaviour_shift: 0,
        boss_start_levels: 0,
        day_length: 1.0,
        relief_cooldown: 0,
        tier_volume: 1.0,
    }
}

/// The ladder, DIFFICULTY.md §6 (values from DIFFICULTY-SIM's CAL fit).
pub const LADDER: [Tier; 6] = {
    let dusk = base(TierId::Dusk, "Dusk", "Base: VeryHard dials; the director on; elites from n 6");
    let mut nightfall = dusk;
    nightfall.id = TierId::Nightfall;
    nightfall.name = "Nightfall";
    nightfall.rule = "Slope: the schedule grows faster";
    nightfall.g = 1.0030;
    let mut gloam = nightfall;
    gloam.id = TierId::Gloam;
    gloam.name = "Gloam";
    gloam.rule = "Quality: 2-modifier elites, elites from n 4; Flameproof, Mending, Dusk Runner";
    gloam.g = 1.0038;
    gloam.k_up = 0.6;
    gloam.ceil = 1.4;
    gloam.floor = 0.87;
    gloam.elite_share = 0.18;
    gloam.max_mods = 2;
    gloam.convert_max = 0.45;
    gloam.elites_from_n = 4;
    let mut blackwater = gloam;
    blackwater.id = TierId::Blackwater;
    blackwater.name = "Blackwater";
    blackwater.rule = "Economy squeeze: payouts x0.8, merchant x0.75; dearer draft";
    blackwater.g = 1.0045;
    blackwater.k_up = 0.65;
    blackwater.floor = 0.88;
    blackwater.surge_every = 5;
    blackwater.farm_payout = 0.8;
    blackwater.merchant_payout = 0.75;
    blackwater.reroll_extra = 1;
    blackwater.skip_pay = 1;
    blackwater.greedmark_share = 0.35;
    let mut hollow = blackwater;
    hollow.id = TierId::HollowMoon;
    hollow.name = "Hollow Moon";
    hollow.rule = "Behaviour: both-sides Surges; behaviour kinds 6 nights earlier; Bannerbearer";
    hollow.g = 1.0050;
    hollow.k_up = 0.7;
    hollow.ceil = 1.45;
    hollow.floor = 0.9;
    hollow.elite_share = 0.25;
    hollow.convert_max = 0.55;
    hollow.surge_every = 4;
    hollow.both_sides_surge = true;
    hollow.behaviour_shift = 6;
    let mut last = hollow;
    last.id = TierId::LastLight;
    last.name = "Last Light";
    last.rule = "Endgame: champions; bosses +1 level; day x0.85; bank cap 2.0; relief once per 12 nights";
    last.g = 1.0052;
    last.k_up = 0.75;
    last.ceil = 1.5;
    last.floor = 0.92;
    last.elite_share = 0.30;
    last.max_mods = 3;
    last.convert_max = 0.60;
    last.bank_cap = 2.0;
    last.gem_pity = false;
    last.skip_pay = 0;
    last.boss_start_levels = 1;
    last.day_length = 0.85;
    last.relief_cooldown = 12;
    [dusk, nightfall, gloam, blackwater, hollow, last]
};

pub fn tier(id: TierId) -> &'static Tier {
    &LADDER[id.index()]
}

/// Unlock rule (§6): clearing island `unlock_island` (default 3) on a step unlocks the next one.
/// `best_island_cleared[t]` is the highest island cleared on step t (0 = none). Dusk is always
/// unlocked.
pub fn is_unlocked(id: TierId, best_island_cleared: &[u32; 6], unlock_island: u32) -> bool {
    match id.index() {
        0 => true,
        i => best_island_cleared[i - 1] >= unlock_island,
    }
}

/// `E_ref(n)`: DIFFICULTY-SIM's fitted table (the tier-0 reference crew's smoothed P_lag at
/// N=2, over a 30-island reign with every writ kept), index = run night, 1..=540; past the
/// end it grows at the slope of its last island ([`e_ref_lookup`]). Bit-exact copy of the sim's
/// fit (crates/kmp-director/tests/fixtures/sim_eref.txt).
pub const E_REF_DEFAULT: [f64; 541] = [
    0.0, 5.0, 10.064888874500978, 13.8319742142955,
    17.17528018572873, 22.63962425799813, 28.263895841388653, 34.570817871881644,
    41.312245521996175, 48.3480790446874, 56.26490889736283, 64.6850979155734,
    74.10460446222064, 83.50368959330413, 92.32634741578067, 98.67459587593547,
    103.97185181621552, 108.71575976803108, 113.17199592815626, 116.81758101284635,
    120.06319734714351, 122.37274883025673, 124.97062915960035, 128.5678632793921,
    134.91223418134965, 142.7154339146513, 151.33745415150028, 160.37608561480573,
    170.78184152274864, 181.89317579129317, 194.59083497610501, 207.3934059961556,
    219.45826116003414, 227.76237184201221, 234.05502572596754, 239.33211807788055,
    244.17649769510328, 247.72961864141175, 250.69344090147519, 252.1609686959388,
    253.71102402264134, 256.28876010715936, 262.83733601345943, 271.6747178418488,
    281.733193231078, 292.35397574060215, 304.28392410879553, 316.8451087026531,
    330.94132642691244, 345.0419021785841, 358.22579788834105, 366.32542930448693,
    371.88531073489116, 376.187814380826, 380.0005204741799, 382.63319457120787,
    384.78898832647894, 385.5032792423455, 386.3040210509573, 388.1706691689909,
    395.2697485519322, 405.056125739597, 416.2478796990853, 428.0344558149045,
    441.127991324947, 454.80116891537574, 470.0813524744052, 485.43499410377103,
    499.87950289093556, 507.9299235627581, 512.5853280769511, 515.5789516305482,
    517.948775874536, 519.0978691688996, 519.8085530213222, 519.8085530213222,
    519.8085530213222, 519.8085530213222, 525.4382401875084, 535.8245161738572,
    547.997420379676, 560.868808673418, 575.0557464201006, 589.7418759549588,
    606.0430312201069, 622.4151068730284, 637.8107917092674, 645.5072926842442,
    649.16185980198, 650.8385424476551, 651.786337811566, 651.786337811566,
    651.786337811566, 651.786337811566, 651.786337811566, 651.786337811566,
    651.786337811566, 662.2559196969646, 675.0596936657075, 688.6562039767587,
    703.5984287686356, 719.0134514988292, 736.0845607283658, 753.2684857172818,
    769.3586518628822, 776.5445276882646, 779.1094670399029, 779.2842952676099,
    779.2842952676099, 779.2842952676099, 779.2842952676099, 779.2842952676099,
    779.2842952676099, 779.2842952676099, 779.2842952676099, 780.7454807250924,
    793.9602922366271, 808.391356017175, 824.1806277889065, 840.2175686089166,
    857.1009757952413, 873.6795177976023, 888.9743651770664, 894.9179809899241,
    896.0382882275045, 896.0382882275045, 896.0382882275045, 896.0382882275045,
    896.0382882275045, 896.0382882275045, 896.0382882275045, 896.0382882275045,
    896.0382882275045, 898.259462671344, 914.0115156358056, 930.7635991747941,
    948.7045478386628, 966.759886649464, 985.4282869213498, 1002.3995961679713,
    1016.7397580739689, 1021.3414534067225, 1021.3414534067225, 1021.3414534067225,
    1021.3414534067225, 1021.3414534067225, 1021.3414534067225, 1021.3414534067225,
    1021.3414534067225, 1021.3414534067225, 1021.3414534067225, 1021.3414534067225,
    1030.1772305470784, 1045.4442921895024, 1061.562618104882, 1077.2748803744516,
    1092.832743168167, 1107.1292008315843, 1119.428113489931, 1121.955954754982,
    1121.955954754982, 1121.955954754982, 1121.955954754982, 1121.955954754982,
    1121.955954754982, 1121.955954754982, 1121.955954754982, 1121.955954754982,
    1121.955954754982, 1121.955954754982, 1126.2901490626332, 1141.39379309464,
    1156.9356973834192, 1171.588670898441, 1185.7683643654136, 1198.8931888162729,
    1209.8497413181788, 1211.4993942752792, 1211.4993942752792, 1211.4993942752792,
    1211.4993942752792, 1211.4993942752792, 1211.4993942752792, 1211.4993942752792,
    1211.4993942752792, 1211.4993942752792, 1211.4993942752792, 1211.4993942752792,
    1217.008193341629, 1232.3787908450993, 1247.675304018069, 1261.740376124424,
    1275.3404114263674, 1287.8643427578672, 1298.6039185232362, 1299.6007932665493,
    1299.6007932665493, 1299.6007932665493, 1299.6007932665493, 1299.6007932665493,
    1299.6007932665493, 1299.6007932665493, 1299.6007932665493, 1299.6007932665493,
    1299.6007932665493, 1299.6007932665493, 1307.9453435279345, 1323.2411435586025,
    1338.1427180409974, 1351.6385879975555, 1364.690603553651, 1376.6387759863371,
    1386.7541543130142, 1387.062287595156, 1387.062287595156, 1387.062287595156,
    1387.062287595156, 1387.062287595156, 1387.062287595156, 1387.062287595156,
    1387.062287595156, 1387.062287595156, 1387.062287595156, 1398.6597693746307,
    1414.5476564763976, 1429.769409924008, 1444.2900664514245, 1457.3790450078004,
    1469.9666201845594, 1481.3857685911964, 1490.4523326025164, 1490.4523326025164,
    1490.4523326025164, 1490.4523326025164, 1490.4523326025164, 1490.4523326025164,
    1490.4523326025164, 1490.4523326025164, 1490.4523326025164, 1490.4523326025164,
    1490.4523326025164, 1490.4523326025164, 1503.9669395342253, 1518.7237946009145,
    1532.8358869401427, 1545.5347968637902, 1558.1967047679802, 1569.0972933928178,
    1577.5925924430767, 1577.5925924430767, 1577.5925924430767, 1577.5925924430767,
    1577.5925924430767, 1577.5925924430767, 1577.5925924430767, 1577.5925924430767,
    1577.5925924430767, 1577.5925924430767, 1577.5925924430767, 1577.5925924430767,
    1592.5055073544613, 1607.2282077284112, 1620.9394265407823, 1633.2068075480347,
    1644.8849947058907, 1655.2704553854137, 1663.621897013139, 1663.621897013139,
    1663.621897013139, 1663.621897013139, 1663.621897013139, 1663.621897013139,
    1663.621897013139, 1663.621897013139, 1663.621897013139, 1663.621897013139,
    1663.621897013139, 1666.672124306457, 1682.027376065489, 1696.1613910586598,
    1709.3737792782692, 1721.1432032582452, 1732.2817219740036, 1742.0695948138286,
    1749.7586279101029, 1749.7586279101029, 1749.7586279101029, 1749.7586279101029,
    1749.7586279101029, 1749.7586279101029, 1749.7586279101029, 1749.7586279101029,
    1749.7586279101029, 1749.7586279101029, 1749.7586279101029, 1755.20715291773,
    1770.3265705393148, 1784.095360763133, 1796.9576447088223, 1808.3404953772015,
    1819.0319212376467, 1828.3044612345677, 1835.6170025389417, 1835.6170025389417,
    1835.6170025389417, 1835.6170025389417, 1835.6170025389417, 1835.6170025389417,
    1835.6170025389417, 1835.6170025389417, 1835.6170025389417, 1835.6170025389417,
    1835.6170025389417, 1844.046206918304, 1858.786919081683, 1872.1878214054514,
    1884.6979717633355, 1895.692630114502, 1905.9355277857078, 1914.6915451994018,
    1921.2646688817122, 1921.2646688817122, 1921.2646688817122, 1921.2646688817122,
    1921.2646688817122, 1921.2646688817122, 1921.2646688817122, 1921.2646688817122,
    1921.2646688817122, 1921.2646688817122, 1921.2646688817122, 1931.4570775045104,
    1946.1582526482732, 1959.236765747719, 1971.5947673478258, 1982.3251210398646,
    1992.703367105861, 2001.0261159892007, 2007.382142647191, 2007.382142647191,
    2007.382142647191, 2007.382142647191, 2007.382142647191, 2007.382142647191,
    2007.382142647191, 2007.382142647191, 2007.382142647191, 2007.382142647191,
    2007.382142647191, 2018.30563575339, 2033.1520198383816, 2046.1861318403514,
    2058.160844578587, 2068.447599537096, 2077.8119071818787, 2085.9191855158206,
    2092.655996520683, 2092.655996520683, 2092.655996520683, 2092.655996520683,
    2092.655996520683, 2092.655996520683, 2092.655996520683, 2092.655996520683,
    2092.655996520683, 2092.655996520683, 2092.655996520683, 2106.435497092128,
    2120.805784178597, 2133.455364917134, 2145.047637833459, 2154.9089192881956,
    2163.7841413624055, 2171.6490983987296, 2178.266334566177, 2178.266334566177,
    2178.266334566177, 2178.266334566177, 2178.266334566177, 2178.266334566177,
    2178.266334566177, 2178.266334566177, 2178.266334566177, 2178.266334566177,
    2179.382027241008, 2193.936446265546, 2208.0427650281267, 2220.438506461739,
    2231.7383311730528, 2241.2438673667366, 2249.6945388219538, 2257.3489562849977,
    2263.8621970546587, 2263.8621970546587, 2263.8621970546587, 2263.8621970546587,
    2263.8621970546587, 2263.8621970546587, 2263.8621970546587, 2263.8621970546587,
    2263.8621970546587, 2263.8621970546587, 2266.4309581110874, 2280.906253492337,
    2294.7966943804413, 2306.9532132957197, 2317.958456759981, 2327.0977352068912,
    2335.366612129556, 2342.9310649777617, 2349.4001010293127, 2349.4001010293127,
    2349.4001010293127, 2349.4001010293127, 2349.4001010293127, 2349.4001010293127,
    2349.4001010293127, 2349.4001010293127, 2349.4001010293127, 2349.4001010293127,
    2353.9404356121568, 2368.314257154764, 2381.7895552111318, 2393.771339045319,
    2404.524474302765, 2413.3291225592006, 2421.431980198433, 2428.9143772933294,
    2434.8485496630424, 2434.8485496630424, 2434.8485496630424, 2434.8485496630424,
    2434.8485496630424, 2434.8485496630424, 2434.8485496630424, 2434.8485496630424,
    2434.8485496630424, 2434.8485496630424, 2440.2545587785703, 2454.709691557544,
    2468.2087548887575, 2479.8965570430278, 2490.5162323764753, 2499.071244546952,
    2507.050102785676, 2514.47104741393, 2520.3742335815296, 2520.3742335815296,
    2520.3742335815296, 2520.3742335815296, 2520.3742335815296, 2520.3742335815296,
    2520.3742335815296, 2520.3742335815296, 2520.3742335815296, 2520.3742335815296,
    2527.5898534840817, 2541.8212048158425, 2555.0315323922023, 2566.4435926625865,
    2576.751659270767, 2584.933303202364, 2593.226849230897, 2600.5157055838304,
    2606.352591826858, 2606.352591826858, 2606.352591826858, 2606.352591826858,
    2606.352591826858, 2606.352591826858, 2606.352591826858, 2606.352591826858,
    2606.352591826858, 2606.352591826858, 2613.4765740627936, 2628.0363830358706,
    2641.384309110781, 2652.7486336716315, 2662.6621217906923, 2670.4296365467912,
    2678.016755854538, 2685.243199664805, 2691.5456960905913, 2691.5456960905913,
    2691.5456960905913, 2691.5456960905913, 2691.5456960905913, 2691.5456960905913,
    2691.5456960905913, 2691.5456960905913, 2691.5456960905913, 2691.5456960905913,
    2700.735704113051, 2714.975514449662, 2727.9357993763942, 2738.9601644363174,
    2748.513793004001, 2756.1018607375004, 2763.5999641970666, 2770.782384743989,
    2777.0632898873027, 2777.0632898873027, 2777.0632898873027, 2777.0632898873027,
    2777.0632898873027, 2777.0632898873027, 2777.0632898873027, 2777.0632898873027,
    2777.0632898873027, 2777.0632898873027, 2787.142358394434, 2801.1292627565867,
    2814.0419935567998, 2824.923162821603, 2834.242087316522, 2841.7132947353475,
    2849.1534004495315, 2856.3070585485366, 2862.573852469665, 2862.573852469665,
    2862.573852469665, 2862.573852469665, 2862.573852469665, 2862.573852469665,
    2862.573852469665, 2862.573852469665, 2862.573852469665, 2862.573852469665,
    2873.592480144422, 2887.493966827189, 2900.276667022279, 2910.9619002515924,
    2920.008234823008, 2927.3436550380156, 2934.715625726009, 2941.834570125988,
    2948.082967129176, 2951.3863644290996, 2954.0253794635314, 2956.6036160231274,
    2959.6526589188597,
];

/// `E_ref(n)` for a crew whose card power is not measured (Coinfall absent or off): the table
/// from before the long-reign refit (commit ee72f46's parent), index = run night, 1..=80. It is
/// the fit for a 7-writ hand, so it levels off at night 80 instead of following writs kept all
/// reign. Bit-exact copy of that table. Use [`E_REF_NO_CARD`] (flat after night 80) for lookups.
pub const E_REF_NO_CARD_NIGHTS: [f64; 81] = [
    0.0, 5.0, 10.064888874500978, 13.8319742142955,
    17.17528018572873, 22.63962425799813, 28.263895841388653, 34.570817871881644,
    41.312245521996175, 48.3480790446874, 56.26490889736283, 64.6850979155734,
    74.10460446222064, 83.50368959330413, 92.32634741578067, 98.67459587593547,
    103.97185181621552, 108.71575976803108, 113.17199592815626, 116.81758101284635,
    120.06319734714351, 122.37532412560758, 124.64902496556344, 127.32527989881106,
    132.44551357617974, 138.4377517266743, 144.9501698127098, 151.72751189057533,
    159.36344833809744, 167.4470113439434, 176.5517569468585, 185.80419043026666,
    194.77399211384912, 200.22156771039715, 203.77626512291442, 206.37572856268807,
    208.57246429457913, 209.9254377268464, 210.91725570897754, 210.9648638630281,
    210.9648638630281, 211.3832292918074, 215.49497412898748, 221.60753086682118,
    228.79829236813288, 236.4837875436993, 244.87051350357135, 253.5817575564504,
    263.09283590560585, 272.6662124973487, 281.8552591256805, 286.233769573754,
    288.27816691309897, 289.1645009433245, 289.604924124643, 289.604924124643,
    289.604924124643, 289.604924124643, 289.604924124643, 289.604924124643,
    290.3317904911239, 296.8360150179556, 304.59516930509886, 312.8830130531434,
    321.8038788558115, 330.9680562874098, 340.9134431901411, 351.0891967533464,
    361.0191446633136, 364.8849296228329, 365.650586486547, 365.650586486547,
    365.650586486547, 365.650586486547, 365.650586486547, 365.650586486547,
    365.650586486547, 365.650586486547, 365.650586486547, 365.650586486547,
    365.650586486547,
];

/// [`E_REF_NO_CARD_NIGHTS`] padded flat to the long table's length: nights 81..=540 repeat
/// night 80, so [`e_ref_lookup`]'s tail slope is 0 and E_ref stays flat past night 80 for good
/// (the lookup before the refit). With `n_cap` 80 the slope `g^(n-1)` stops there too, so a
/// director whose crew has no measured card power plans past night 80 as it did on night 80.
pub const E_REF_NO_CARD: [f64; 541] = {
    let mut t = [E_REF_NO_CARD_NIGHTS[80]; 541];
    let mut i = 0;
    while i < E_REF_NO_CARD_NIGHTS.len() {
        t[i] = E_REF_NO_CARD_NIGHTS[i];
        i += 1;
    }
    t
};

/// Which `E_ref` curve the live director plans against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ERefCurve {
    /// No card power measured (Coinfall absent or off): [`E_REF_NO_CARD`], flat after night 80.
    NoCard,
    /// Card power measured: [`E_REF_DEFAULT`], the long-reign fit that keeps growing.
    Long,
}

impl ERefCurve {
    /// The curve for a crew: the long table only once card power is actually measured. A crew
    /// whose `P_card` reads 0 because nothing measures it would otherwise sit on the follow
    /// floor while `E_ref` keeps climbing, and its threat would grow without bound.
    pub fn for_card(card_measured: bool) -> ERefCurve {
        if card_measured {
            ERefCurve::Long
        } else {
            ERefCurve::NoCard
        }
    }

    pub fn table(self) -> &'static [f64] {
        match self {
            ERefCurve::NoCard => &E_REF_NO_CARD,
            ERefCurve::Long => &E_REF_DEFAULT,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            ERefCurve::NoCard => "no_card",
            ERefCurve::Long => "long",
        }
    }
}

/// Nights in the last stretch of the E_ref table whose slope continues past its end: one island.
pub const E_REF_TAIL_SPAN: usize = 18;

/// Lookup: `n` below 1 reads night 1; past the last entry E_ref keeps growing at the slope of
/// the table's last island (a long reign keeps gaining writs, AUGMENTS §2.5), never flat.
pub fn e_ref_lookup(table: &[f64], n: u32) -> f64 {
    let last = table.len().saturating_sub(1).max(1);
    let n = n as usize;
    if n > last && last > E_REF_TAIL_SPAN {
        let slope = table[last] - table[last - E_REF_TAIL_SPAN];
        return table[last] + (n - last) as f64 * slope / E_REF_TAIL_SPAN as f64;
    }
    table[n.clamp(1, last)]
}

/// The one headcount curve (§3.3): `1 + 0.23 (N-2)` for N >= 2, 0.69 solo (the fit with every
/// writ kept for the reign; it was 0.72). Uncapped.
pub fn e_n_default(players: u32) -> f64 {
    if players >= 2 {
        1.0 + 0.23 * (players as f64 - 2.0)
    } else {
        0.69
    }
}

/// `[director]` config (§9.1), host side.
#[derive(Clone, Debug, PartialEq)]
pub struct DirectorConfig {
    pub enabled: bool,
    pub tier: TierId,
    pub kappa: f64,
    pub par: f64,
    pub n_cap: u32,
    pub rd_floor: f64,
    pub q_floor: f64,
    pub k_dn: f64,
    pub k_tail: f64,
    pub ceil_hard: f64,
    pub ema_alpha: f64,
    pub cap_total: f64,
    pub entity_cap: u32,
    pub stress_hi: f64,
    /// Bank cap override (x T). `None` = the tier's own value (1.5, Last Light 2.0).
    pub bank_cap: Option<f64>,
    /// Re-apply the bank cap against each night's T before planning, so the bank never sits
    /// above `bank_cap x T` even when T falls (after a landing). The Python sim caps only when
    /// it adds to the bank; the sim parity config turns this off.
    pub bank_cap_each_night: bool,
    pub surge_mult: f64,
    pub surge_spend: f64,
    pub spend_std: f64,
    /// Share of D a Quiet night spends (§4.2: 0.6).
    pub spend_quiet: f64,
    pub quiet_mult: f64,
    /// `m_night` on a blood moon (§4.1: 1.25 on top of the vanilla boss wave).
    pub blood_mult: f64,
    /// A Surge also fires on the first night the bank reaches this x T (§4.1: 1.2).
    pub bank_surge_at: f64,
    /// `D_max` = this x T (§3.2: 3).
    pub d_max_mult: f64,
    /// Seeded +-1 night jitter on the Surge interval (§4.1). The sim parity config turns it off.
    pub surge_jitter: bool,
    /// Two high-stress nights in a row push the next Surge back one night (§4.3).
    pub stress_delay: bool,
    /// Many-Crowned Toll `m_night` multiplier (§4.1).
    pub toll_mult: f64,
    pub seed: u64,
    /// Island to clear on a step to unlock the next (§6: 3).
    pub unlock_island: u32,
}

impl Default for DirectorConfig {
    fn default() -> Self {
        DirectorConfig {
            enabled: true,
            tier: TierId::Dusk,
            kappa: 1.10,
            par: 0.8,
            n_cap: 80,
            rd_floor: 0.8,
            q_floor: 0.15,
            k_dn: 0.25,
            k_tail: 0.25,
            ceil_hard: 2.0,
            ema_alpha: 0.5,
            cap_total: 3.0,
            entity_cap: 160,
            stress_hi: 12.0,
            bank_cap: None,
            bank_cap_each_night: true,
            surge_mult: 1.0,
            surge_spend: 0.25,
            spend_std: 0.95,
            spend_quiet: 0.6,
            quiet_mult: 0.75,
            blood_mult: 1.25,
            bank_surge_at: 1.2,
            d_max_mult: 3.0,
            surge_jitter: true,
            stress_delay: true,
            toll_mult: 1.15,
            seed: 0,
            unlock_island: 3,
        }
    }
}

impl DirectorConfig {
    pub fn bank_cap_for(&self, t: &Tier) -> f64 {
        self.bank_cap.unwrap_or(t.bank_cap)
    }
}
