//! A folder of writ files: load, validate each file, then check the set as a whole.

use crate::card::{contribution, parse_card, Banner, Card, FieldTable, Scope, SetKind, Tier};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;

#[derive(Clone, Debug, PartialEq)]
pub struct PackIssue {
    pub file: String,
    pub line: usize,
    pub msg: String,
}

impl fmt::Display for PackIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}", self.file, self.line, self.msg)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Pack {
    /// Sorted by id.
    pub cards: Vec<Card>,
    pub errors: Vec<PackIssue>,
    /// Not fatal: e.g. an exclusion naming a writ that is not in this pack yet.
    pub warnings: Vec<PackIssue>,
}

impl Pack {
    pub fn is_ok(&self) -> bool {
        self.errors.is_empty()
    }
    pub fn card(&self, id: &str) -> Option<&Card> {
        self.cards.iter().find(|c| c.id == id)
    }
}

/// Loads every `*.toml` in `dir`. A file that fails validation is reported and left out.
pub fn load_dir(dir: &Path, fields: &FieldTable) -> std::io::Result<Pack> {
    let mut names: Vec<String> = Vec::new();
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let name = e.file_name().to_string_lossy().into_owned();
        if name.ends_with(".toml") && e.file_type()?.is_file() {
            names.push(name);
        }
    }
    names.sort();
    let mut files = Vec::new();
    for n in names {
        let text = std::fs::read_to_string(dir.join(&n))?;
        files.push((n, text));
    }
    Ok(load_texts(&files, fields))
}

/// Validates `(file name, text)` pairs as one pack.
pub fn load_texts(files: &[(String, String)], fields: &FieldTable) -> Pack {
    let mut pack = Pack::default();
    let mut file_of: BTreeMap<String, String> = BTreeMap::new();
    let mut numbers: BTreeMap<u32, String> = BTreeMap::new();
    for (name, text) in files {
        match parse_card(text, fields) {
            Err(issues) => {
                for i in issues {
                    pack.errors.push(PackIssue { file: name.clone(), line: i.line, msg: i.msg });
                }
            }
            Ok(card) => {
                let stem = name.strip_suffix(".toml").unwrap_or(name);
                if stem != card.id {
                    pack.errors.push(PackIssue {
                        file: name.clone(),
                        line: 1,
                        msg: format!("file name must be <id>.toml ({}.toml)", card.id),
                    });
                }
                if let Some(other) = file_of.get(&card.id) {
                    pack.errors.push(PackIssue { file: name.clone(), line: 1, msg: format!("duplicate id '{}' (also in {other})", card.id) });
                    continue;
                }
                if let Some(other) = numbers.get(&card.number).filter(|_| card.number != 0) {
                    pack.errors.push(PackIssue {
                        file: name.clone(),
                        line: 1,
                        msg: format!("duplicate number {} (also {other})", card.number),
                    });
                }
                numbers.insert(card.number, card.id.clone());
                file_of.insert(card.id.clone(), name.clone());
                pack.cards.push(card);
            }
        }
    }
    pack.cards.sort_by(|a, b| a.id.cmp(&b.id));
    let ids: BTreeSet<&str> = pack.cards.iter().map(|c| c.id.as_str()).collect();
    let standing: BTreeSet<&str> = pack.cards.iter().filter(|c| c.seals.is_endless()).map(|c| c.id.as_str()).collect();
    for c in &pack.cards {
        for x in &c.excludes {
            // Exclusions work both ways: a writ that excludes a standing writ would hide it once
            // held, and "never an empty screen" rests on standing writs always being offerable.
            if standing.contains(x.as_str()) {
                pack.errors.push(PackIssue {
                    file: file_of[&c.id].clone(),
                    line: 1,
                    msg: format!("excludes standing writ '{x}': a standing writ must always be offerable (AUGMENTS §2.5)"),
                });
            }
            if !ids.contains(x.as_str()) {
                pack.warnings.push(PackIssue {
                    file: file_of[&c.id].clone(),
                    line: 1,
                    msg: format!("excludes '{x}', which is not in this pack (kept for when it arrives)"),
                });
            }
        }
    }
    check_standing_groups(&mut pack, &file_of);
    pack
}

/// A standing (endless) writ must never hit a cap: every cap group it writes has to hold every
/// writ in the pack at its top seal (a standing writ at its limit), or its later seals would
/// one day add nothing and stop being offered (AUGMENTS §2.5).
fn check_standing_groups(pack: &mut Pack, file_of: &BTreeMap<String, String>) {
    let mut errs = Vec::new();
    for c in pack.cards.iter().filter(|c| c.seals.is_endless()) {
        let mut seen = BTreeSet::new();
        for (g, _) in c.capped_writes() {
            if !seen.insert(g.id) {
                continue;
            }
            let mut total = g.kind.neutral();
            for d in &pack.cards {
                for (g2, w2) in d.capped_writes() {
                    if g2.id == g.id {
                        let x = contribution(w2, d.seals.top_strength());
                        total = if g.kind.is_mul() { total * x } else { total + x };
                    }
                }
            }
            if !g.kind.within(total) {
                errs.push(PackIssue {
                    file: file_of[&c.id].clone(),
                    line: 1,
                    msg: format!(
                        "standing writ: cap group '{}' can bind (every writ at its top seal gives {total:.3}, bound {:.3}); a standing writ's groups must never bind",
                        g.id,
                        g.kind.bound()
                    ),
                });
            }
        }
    }
    pack.errors.extend(errs);
}

/// Standing writs that can always fill a screen (AUGMENTS §2.5 "Never an empty screen"): at
/// least `SCREEN` Copper or Gem standing writs for the personal screens (personal or area
/// scope) and as many for the crew screen (kingdom or all scope), in the drafted set. With them
/// every regular screen, and every Crown screen's Gem/Copper fill, always has three cards.
pub const STANDING_PER_SCREEN: usize = 3;

pub fn standing_supply(cards: &[Card], set: Option<SetKind>) -> (usize, usize) {
    let ok = |c: &&Card| set.is_none_or(|s| c.set == s) && c.seals.is_endless() && matches!(c.tier, Tier::Copper | Tier::Gem);
    let personal = cards.iter().filter(ok).filter(|c| matches!(c.scope, Scope::Personal | Scope::Area)).count();
    let crew = cards.iter().filter(ok).filter(|c| matches!(c.scope, Scope::Kingdom | Scope::All)).count();
    (personal, crew)
}

/// Problems with [`standing_supply`]; empty when screens can never run dry.
pub fn standing_supply_issues(cards: &[Card], set: Option<SetKind>) -> Vec<String> {
    let (p, k) = standing_supply(cards, set);
    let mut v = Vec::new();
    if p < STANDING_PER_SCREEN {
        v.push(format!("only {p} standing personal/area writs (need {STANDING_PER_SCREEN}): personal screens can run dry"));
    }
    if k < STANDING_PER_SCREEN {
        v.push(format!("only {k} standing kingdom/all writs (need {STANDING_PER_SCREEN}): crew screens can run dry"));
    }
    v
}

/// Counts for the launch-set shape check (AUGMENTS §3.9).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SetSummary {
    pub total: usize,
    pub by_banner: BTreeMap<Banner, usize>,
    pub greedmarks: usize,
    pub crowns: usize,
    pub personal: usize,
    pub by_tier: BTreeMap<Tier, usize>,
}

pub fn summarize(cards: &[Card], set: SetKind) -> SetSummary {
    let mut s = SetSummary::default();
    for c in cards.iter().filter(|c| c.set == set) {
        s.total += 1;
        *s.by_tier.entry(c.tier).or_default() += 1;
        if c.tier == Tier::Greedmark {
            s.greedmarks += 1;
        }
        if c.tier == Tier::Crown {
            s.crowns += 1;
        }
        if c.scope == Scope::Personal {
            s.personal += 1;
        }
        // A bridge writ is booked under its first banner here, as the AUGMENTS tally does.
        if let Some(b) = c.banners.first() {
            *s.by_banner.entry(*b).or_default() += 1;
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(id: &str, number: u32, extra: &str) -> String {
        format!(
            "[card]\nid = \"{id}\"\nnumber = {number}\nname = \"N\"\ntier = \"copper\"\nscope = \"kingdom\"\nbanner = \"camp\"\ntext = \"t\"\nset = \"later\"\n{extra}\n[effect_1]\nverb = \"field_add\"\nclass = \"BeggarCamp\"\nfield = \"maxBeggars\"\nvalue = 1\ncap = \"camp_size\"\n"
        )
    }

    fn walker(id: &str, scope: &str, value: f64, seals: &str) -> String {
        let (class, banner) = if scope == "kingdom" { ("Beggar", "camp") } else { ("Steed", "saddle") };
        let (field, cap) = if scope == "kingdom" { ("walkSpeed", "beggar_walk_speed") } else { ("wellFedDuration", "steed_well_fed") };
        format!(
            "[card]\nid = \"{id}\"\nname = \"N\"\ntier = \"copper\"\nscope = \"{scope}\"\nbanner = \"{banner}\"\ntext = \"t\"\nset = \"launch\"\n{seals}\n[effect_1]\nverb = \"field_mul\"\nclass = \"{class}\"\nfield = \"{field}\"\nvalue = {value}\ncap = \"{cap}\"\n"
        )
    }

    #[test]
    fn a_standing_writs_groups_never_bind() {
        let ft = FieldTable::builtin();
        // 1.2 standing at fade 0.6: limit 1.2^2.5 = 1.58, under 1.75. Alone it is fine.
        let st = ("a.toml".to_string(), walker("a", "kingdom", 1.2, "seals = \"endless\""));
        assert!(load_texts(std::slice::from_ref(&st), &ft).is_ok());
        // A second writ on the group at 2 seals (1.1^2 = 1.21) takes the pack total to 1.91.
        let other = ("b.toml".to_string(), walker("b", "kingdom", 1.1, "seals = 2"));
        let p = load_texts(&[st.clone(), other], &ft);
        assert!(p.errors.iter().any(|e| e.file == "a.toml" && e.msg.contains("can bind")), "{:?}", p.errors);
        // A unique 1.05 still fits (1.58 × 1.05 = 1.66).
        let small = ("b.toml".to_string(), walker("b", "kingdom", 1.05, ""));
        assert!(load_texts(&[st, small], &ft).is_ok());
    }

    #[test]
    fn no_writ_may_exclude_a_standing_writ() {
        let ft = FieldTable::builtin();
        let st = ("a.toml".to_string(), walker("a", "kingdom", 1.1, "seals = \"endless\"\nfade = 0.3"));
        let ex = ("b.toml".to_string(), walker("b", "personal", 1.1, "excludes = [\"a\"]"));
        let p = load_texts(&[st.clone(), ex], &ft);
        assert!(p.errors.iter().any(|e| e.file == "b.toml" && e.msg.contains("excludes standing writ 'a'")), "{:?}", p.errors);
        let ok = ("b.toml".to_string(), walker("b", "personal", 1.1, ""));
        assert!(load_texts(&[st, ok], &ft).is_ok());
    }

    #[test]
    fn standing_supply_counts_each_screen_class() {
        let ft = FieldTable::builtin();
        let mut files = Vec::new();
        for i in 0..3 {
            files.push((format!("p{i}.toml"), walker(&format!("p{i}"), "personal", 1.1, "seals = \"endless\"\nfade = 0.3")));
        }
        files.push(("k0.toml".to_string(), walker("k0", "kingdom", 1.05, "seals = \"endless\"\nfade = 0.3")));
        let p = load_texts(&files, &ft);
        assert!(p.is_ok(), "{:?}", p.errors);
        assert_eq!(standing_supply(&p.cards, Some(SetKind::Launch)), (3, 1));
        let issues = standing_supply_issues(&p.cards, Some(SetKind::Launch));
        assert_eq!(issues.len(), 1);
        assert!(issues[0].contains("crew screens can run dry"));
        assert_eq!(standing_supply(&p.cards, Some(SetKind::Later)), (0, 0));
    }

    #[test]
    fn set_level_checks() {
        let ft = FieldTable::builtin();
        let files = vec![
            ("a.toml".to_string(), card("a", 1, "excludes = [\"b\", \"zzz\"]")),
            ("b.toml".to_string(), card("b", 1, "")),
            ("c.toml".to_string(), card("wrong", 3, "")),
            ("d.toml".to_string(), "[card]\nid = 3\n".to_string()),
        ];
        let p = load_texts(&files, &ft);
        let all: Vec<String> = p.errors.iter().map(|e| e.to_string()).collect();
        assert!(all.iter().any(|e| e.contains("duplicate number 1")), "{all:?}");
        assert!(all.iter().any(|e| e.starts_with("c.toml") && e.contains("file name must be")), "{all:?}");
        assert!(all.iter().any(|e| e.starts_with("d.toml")), "{all:?}");
        assert_eq!(p.warnings.len(), 1);
        assert!(p.warnings[0].msg.contains("zzz"));
        assert_eq!(p.cards.len(), 3);
    }
}
