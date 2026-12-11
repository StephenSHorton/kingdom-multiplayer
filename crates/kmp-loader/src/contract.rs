//! Runtime contract check: every managed class / method (+param count) / field the mod needs,
//! resolved by name. Any missing required entry disables multiplayer (never the game).

use crate::il2cpp::{Ptr, Runtime, FIELD_ATTRIBUTE_STATIC};

pub const CONTRACT: &str = include_str!("../data/contract.txt");

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Class,
    Method(String, i32),
    Field(String),
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub kind: Kind,
    pub required: bool,
    pub image: String,
    pub ns: String,
    pub class: String,
}

impl Entry {
    pub fn label(&self) -> String {
        let cls = if self.ns.is_empty() { self.class.clone() } else { format!("{}.{}", self.ns, self.class) };
        match &self.kind {
            Kind::Class => format!("class {cls}"),
            Kind::Method(m, n) => format!("method {cls}::{m}/{n}"),
            Kind::Field(f) => format!("field {cls}::{f}"),
        }
    }
}

pub fn parse(text: &str) -> Result<Vec<Entry>, String> {
    let mut out = Vec::new();
    for (n, raw) in text.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let t: Vec<&str> = line.split_whitespace().collect();
        let err = || format!("contract line {}: '{line}'", n + 1);
        if t.len() < 5 {
            return Err(err());
        }
        let required = match t[1] {
            "req" => true,
            "opt" => false,
            _ => return Err(err()),
        };
        let kind = match (t[0], t.len()) {
            ("class", 5) => Kind::Class,
            ("method", 7) => Kind::Method(t[5].to_string(), t[6].parse().map_err(|_| err())?),
            ("field", 6) => Kind::Field(t[5].to_string()),
            _ => return Err(err()),
        };
        out.push(Entry {
            kind,
            required,
            image: t[2].to_string(),
            ns: if t[3] == "-" { String::new() } else { t[3].to_string() },
            class: t[4].to_string(),
        });
    }
    Ok(out)
}

pub struct Report {
    pub total: usize,
    pub ok: usize,
    pub missing_required: Vec<String>,
    pub missing_optional: Vec<String>,
}

pub unsafe fn check(rt: &Runtime) -> Report {
    let entries = match parse(CONTRACT) {
        Ok(e) => e,
        Err(e) => {
            crate::error!("contract table unreadable: {e}");
            return Report { total: 0, ok: 0, missing_required: vec![e], missing_optional: vec![] };
        }
    };
    let mut r = Report { total: entries.len(), ok: 0, missing_required: vec![], missing_optional: vec![] };
    for e in &entries {
        let k: Option<Ptr> = rt.class(&e.image, &e.ns, &e.class);
        let detail = match (&e.kind, k) {
            (_, None) => None,
            (Kind::Class, Some(_)) => Some(String::new()),
            (Kind::Method(m, n), Some(k)) => rt.method(k, m, *n).map(|mi| {
                let p = rt.method_pointer(mi).unwrap_or(0);
                format!(" ptr=GameAssembly+0x{:X}", p.wrapping_sub(rt.base))
            }),
            (Kind::Field(f), Some(k)) => rt.field(k, f).map(|fi| {
                let off = (rt.api.il2cpp_field_get_offset)(fi);
                let st = (rt.api.il2cpp_field_get_flags)(fi) & FIELD_ATTRIBUTE_STATIC != 0;
                format!(" offset=0x{off:X}{}", if st { " static" } else { "" })
            }),
        };
        match detail {
            Some(d) => {
                r.ok += 1;
                crate::info!("contract ok      {}{d}", e.label());
            }
            None if e.required => {
                crate::error!("contract MISSING {} (required)", e.label());
                r.missing_required.push(e.label());
            }
            None => {
                crate::warn!("contract missing {} (optional)", e.label());
                r.missing_optional.push(e.label());
            }
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shipped_contract_parses() {
        let e = parse(CONTRACT).expect("contract parses");
        assert!(e.len() > 40);
        assert!(e.iter().any(|x| x.class == "Kingdom" && x.kind == Kind::Field("playerTwo".into())));
        assert!(e.iter().any(|x| x.class == "Player" && x.kind == Kind::Method("Start".into(), 0)));
    }

    #[test]
    fn rejects_bad_lines() {
        assert!(parse("method req A.dll - C M\n").is_err());
        assert!(parse("klass req A.dll - C\n").is_err());
        assert!(parse("class maybe A.dll - C\n").is_err());
        assert_eq!(parse("# only comment\n\n").unwrap().len(), 0);
    }
}
