//! A folder of writ files: load, validate each file, then check the set as a whole.

use crate::card::{parse_card, Banner, Card, FieldTable, Scope, SetKind, Tier};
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
    for c in &pack.cards {
        for x in &c.excludes {
            if !ids.contains(x.as_str()) {
                pack.warnings.push(PackIssue {
                    file: file_of[&c.id].clone(),
                    line: 1,
                    msg: format!("excludes '{x}', which is not in this pack (kept for when it arrives)"),
                });
            }
        }
    }
    pack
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
            "[card]\nid = \"{id}\"\nnumber = {number}\nname = \"N\"\ntier = \"copper\"\nscope = \"kingdom\"\nbanner = \"camp\"\ntext = \"t\"\nset = \"later\"\n{extra}\n[effect_1]\nverb = \"field_add\"\nclass = \"BeggarCamp\"\nfield = \"maxBeggars\"\nvalue = 1\n"
        )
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
