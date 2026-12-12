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
    519.8085530213222, 519.8085530213222, 525.4761659299292, 535.9186540253702,
    548.1857466545425, 561.1914644567719, 575.5555959118469, 590.468753603148,
    607.0612347269839, 623.7974799629787, 639.6238189889013, 647.630661853771,
    651.552460781247, 653.4926809538721, 654.7240484032591, 654.7240484032591,
    654.7240484032591, 654.7240484032591, 654.7240484032591, 654.7240484032591,
    656.7003190677185, 668.0950360039657, 681.6467140099118, 696.0314173293505,
    711.7997513776182, 728.0740286158477, 746.1042217011816, 764.3589805053866,
    781.6541191531729, 789.8102604973632, 793.2481202236763, 794.4170207934162,
    794.6382586207715, 794.6382586207715, 794.6382586207715, 794.6382586207715,
    794.6382586207715, 794.6382586207715, 794.6382586207715, 804.7354478813802,
    819.4905649550284, 835.6324572195743, 853.419194785468, 871.7617467371903,
    891.0017535821758, 909.9352728505623, 927.4745598976897, 935.4795984785319,
    938.3751670660537, 938.825529566253, 938.825529566253, 938.825529566253,
    938.825529566253, 938.825529566253, 938.825529566253, 938.825529566253,
    939.1343055235118, 954.4785273633946, 972.5473203824354, 991.9324744300916,
    1012.7034861533289, 1033.6362038278357, 1055.1624065740289, 1075.3559811832915,
    1094.1075563001018, 1102.2427348194606, 1104.953752540453, 1105.0833633838806,
    1105.0833633838806, 1105.0833633838806, 1105.0833633838806, 1105.0833633838806,
    1105.0833633838806, 1105.0833633838806, 1105.0833633838806, 1118.432165145878,
    1136.3550460617096, 1155.5109064294766, 1175.922496306609, 1196.2851159467034,
    1217.0059457666005, 1237.1686999139852, 1255.6267685172975, 1262.843186077743,
    1264.357663447477, 1264.357663447477, 1264.357663447477, 1264.357663447477,
    1264.357663447477, 1264.357663447477, 1264.357663447477, 1264.357663447477,
    1264.357663447477, 1274.2932998726894, 1293.0913012320545, 1312.930630402294,
    1333.8513491365338, 1354.501074213717, 1375.28273097628, 1395.4153614856498,
    1414.5124348591662, 1421.3926491044363, 1422.3731591019414, 1422.3731591019414,
    1422.3731591019414, 1422.3731591019414, 1422.3731591019414, 1422.3731591019414,
    1422.3731591019414, 1422.3731591019414, 1422.3731591019414, 1436.1813232426616,
    1456.4149386992467, 1477.815826238406, 1500.2579759829637, 1522.238383916002,
    1544.1022831144496, 1565.2009364658488, 1584.3531546691702, 1590.6506094429353,
    1590.6506094429353, 1590.6506094429353, 1590.6506094429353, 1590.6506094429353,
    1590.6506094429353, 1590.6506094429353, 1590.6506094429353, 1590.6506094429353,
    1590.6506094429353, 1598.6916500244301, 1619.8374642033266, 1641.8546723425334,
    1664.6773874156027, 1686.7691186288996, 1708.4809281134158, 1729.4170218963827,
    1749.6231391069427, 1755.9787892506363, 1756.6903994217698, 1756.6903994217698,
    1756.6903994217698, 1756.6903994217698, 1756.6903994217698, 1756.6903994217698,
    1756.6903994217698, 1756.6903994217698, 1760.1469585520895, 1780.0211019620674,
    1802.6566747244703, 1826.0045963282928, 1849.9610972646115, 1872.898852114334,
    1895.1689358713147, 1916.8056233506509, 1937.875065041836, 1944.1048664134698,
    1944.1048664134698, 1944.1048664134698, 1944.1048664134698, 1944.1048664134698,
    1944.1048664134698, 1944.1048664134698, 1944.1048664134698, 1944.1048664134698,
    1944.1048664134698, 1954.9103133336057, 1978.6631450310529, 2003.6091225684759,
    2029.2900112434243, 2053.819095668631, 2077.699119399198, 2101.022245182674,
    2122.4458973230035, 2128.0587680647395, 2128.0587680647395, 2128.0587680647395,
    2128.0587680647395, 2128.0587680647395, 2128.0587680647395, 2128.0587680647395,
    2128.0587680647395, 2128.0587680647395, 2128.0587680647395, 2128.0587680647395,
    2151.8144254795907, 2177.1834882260146, 2202.978649162386, 2227.399537720327,
    2251.1085246197417, 2274.3257006036406, 2297.24822782198, 2303.113535064741,
    2303.113535064741, 2303.113535064741, 2303.113535064741, 2303.113535064741,
    2303.113535064741, 2303.113535064741, 2303.113535064741, 2303.113535064741,
    2303.113535064741, 2303.113535064741, 2327.739842614647, 2354.460641420625,
    2381.4589617435395, 2407.0483328104065, 2431.789935423408, 2456.0515646424665,
    2480.124521259482, 2485.9535779299695, 2485.9535779299695, 2485.9535779299695,
    2485.9535779299695, 2485.9535779299695, 2485.9535779299695, 2485.9535779299695,
    2485.9535779299695, 2485.9535779299695, 2485.9535779299695, 2489.2389680328565,
    2516.976240474967, 2545.973621601545, 2575.400825017347, 2603.4756453788,
    2630.5813188326915, 2657.2214498075396, 2681.744915368819, 2686.8368097843977,
    2686.8368097843977, 2686.8368097843977, 2686.8368097843977, 2686.8368097843977,
    2686.8368097843977, 2686.8368097843977, 2686.8368097843977, 2686.8368097843977,
    2686.8368097843977, 2686.8368097843977, 2700.29848218176, 2729.701373232887,
    2760.139408768867, 2789.338014124287, 2820.0712735083466, 2850.107915250641,
    2877.8157536793688, 2882.1745002306393, 2882.1745002306393, 2882.1745002306393,
    2882.1745002306393, 2882.1745002306393, 2882.1745002306393, 2882.1745002306393,
    2882.1745002306393, 2882.1745002306393, 2882.1745002306393, 2882.1745002306393,
    2882.1745002306393, 2911.5040284935385, 2942.3404951280922, 2971.5134889275896,
    2999.3401516973204, 3026.7330186643353, 3054.3013037125575, 3059.730207903772,
    3059.730207903772, 3059.730207903772, 3059.730207903772, 3059.730207903772,
    3059.730207903772, 3059.730207903772, 3059.730207903772, 3059.730207903772,
    3059.730207903772, 3059.730207903772, 3074.426114612346, 3106.280665646502,
    3138.6167841505653, 3169.153054669517, 3198.1275151545296, 3226.655368717828,
    3255.4746126599734, 3260.7093682574014, 3260.7093682574014, 3260.7093682574014,
    3260.7093682574014, 3260.7093682574014, 3260.7093682574014, 3260.7093682574014,
    3260.7093682574014, 3260.7093682574014, 3260.7093682574014, 3260.7093682574014,
    3282.2917565450557, 3317.491937496227, 3353.430660437054, 3387.4808261547787,
    3419.7397966999465, 3451.5263295389072, 3480.7617225201607, 3484.943998736922,
    3484.943998736922, 3484.943998736922, 3484.943998736922, 3484.943998736922,
    3484.943998736922, 3484.943998736922, 3484.943998736922, 3484.943998736922,
    3484.943998736922, 3484.943998736922, 3484.943998736922, 3515.631023669695,
    3552.742633998722, 3588.1682080903793, 3625.3621729621855, 3661.82293677791,
    3695.4881826461788, 3698.8667175744945, 3698.8667175744945, 3698.8667175744945,
    3698.8667175744945, 3698.8667175744945, 3698.8667175744945, 3698.8667175744945,
    3698.8667175744945, 3698.8667175744945, 3698.8667175744945, 3698.8667175744945,
    3698.8667175744945, 3712.0455659899244, 3749.216808581686, 3783.9501591482904,
    3816.326055398974, 3848.180569825965, 3880.689684574334, 3884.9900276993994,
    3884.9900276993994, 3884.9900276993994, 3884.9900276993994, 3884.9900276993994,
    3884.9900276993994, 3884.9900276993994, 3884.9900276993994, 3884.9900276993994,
    3884.9900276993994, 3884.9900276993994, 3884.9900276993994, 3916.57065682541,
    3955.3247891125075, 3991.5093491050907, 4025.14229135936, 4058.312925990125,
    4092.3296530414755, 4096.55610968831, 4096.55610968831, 4096.55610968831,
    4096.55610968831, 4096.55610968831, 4096.55610968831, 4096.55610968831,
    4096.55610968831, 4096.55610968831, 4096.55610968831, 4096.55610968831,
    4096.55610968831, 4126.565610334593, 4167.107337967018, 4204.8252976282465,
    4239.6701792816975, 4273.99333546427, 4309.272609181797, 4313.092311290999,
    4313.092311290999, 4313.092311290999, 4313.092311290999, 4313.092311290999,
    4313.092311290999, 4313.092311290999, 4313.092311290999, 4313.092311290999,
    4313.092311290999, 4313.092311290999, 4313.092311290999, 4357.135952910761,
    4402.686697697339, 4445.442347728089, 4485.181750573964, 4524.479623234798,
    4560.586879534438, 4563.462806629153, 4563.462806629153, 4563.462806629153,
    4563.462806629153, 4563.462806629153, 4563.462806629153, 4563.462806629153,
    4563.462806629153, 4563.462806629153, 4563.462806629153, 4563.462806629153,
    4563.462806629153, 4569.094681175168, 4616.887463426435, 4661.73564686135,
    4703.284468508833, 4744.338787066814, 4782.029110149433, 4784.7502909308005,
    4784.7502909308005, 4784.7502909308005, 4784.7502909308005, 4784.7502909308005,
    4784.7502909308005, 4784.7502909308005, 4784.7502909308005, 4784.7502909308005,
    4784.7502909308005, 4784.7502909308005, 4784.7502909308005, 4788.070729122781,
    4837.050864582536, 4883.369243675685, 4926.345429063831, 4968.941212131711,
    5008.076142664635, 5010.493849651112, 5010.493849651112, 5010.493849651112,
    5010.493849651112, 5010.493849651112, 5010.493849651112, 5010.493849651112,
    5010.493849651112, 5010.493849651112, 5010.493849651112, 5010.493849651112,
    5010.493849651112, 5018.676415857229, 5067.141335112995, 5111.705024692023,
    5152.144731700832, 5192.002002183749, 5233.484732950878, 5236.070507760277,
    5236.070507760277, 5236.070507760277, 5236.070507760277, 5236.070507760277,
    5236.070507760277, 5236.070507760277, 5236.070507760277, 5236.070507760277,
    5236.070507760277, 5236.070507760277, 5236.070507760277, 5241.698784087826,
    5292.137938627747, 5338.374069783227, 5380.084169232838, 5421.073738924762,
    5463.687030178756, 5487.294522126461, 5509.8545520596435, 5531.106295505189,
    5550.52137782471,
];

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

/// The one headcount curve (§3.3): `1 + 0.23 (N-2)` for N >= 2, 0.72 solo. Uncapped.
pub fn e_n_default(players: u32) -> f64 {
    if players >= 2 {
        1.0 + 0.23 * (players as f64 - 2.0)
    } else {
        0.72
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
            n_cap: 100,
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
