//! A tiny TOML subset, enough for writ files (AUGMENTS §5.3: no inline tables).
//!
//! Supported: `[section]` headers, `key = value` lines, `#` comments (not inside strings),
//! values: `"string"` (escapes `\"`, `\\`, `\n`), integers, floats, `true` / `false`, and
//! one-line arrays of those. Keys outside a section, duplicate sections and duplicate keys
//! are errors. Nothing else (no dotted keys, no multi-line strings, no inline tables).

use std::fmt;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Str(String),
    Int(i64),
    Float(f64),
    Bool(bool),
    List(Vec<Value>),
}

impl Value {
    pub fn kind(&self) -> &'static str {
        match self {
            Value::Str(_) => "string",
            Value::Int(_) => "integer",
            Value::Float(_) => "float",
            Value::Bool(_) => "bool",
            Value::List(_) => "list",
        }
    }
    /// Integers and floats as f64.
    pub fn as_num(&self) -> Option<f64> {
        match self {
            Value::Int(i) => Some(*i as f64),
            Value::Float(f) => Some(*f),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub key: String,
    pub value: Value,
    pub line: usize,
}

#[derive(Clone, Debug)]
pub struct Section {
    pub name: String,
    pub line: usize,
    pub entries: Vec<Entry>,
}

impl Section {
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.entries.iter().find(|e| e.key == key).map(|e| &e.value)
    }
    pub fn line_of(&self, key: &str) -> usize {
        self.entries.iter().find(|e| e.key == key).map(|e| e.line).unwrap_or(self.line)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Doc {
    pub sections: Vec<Section>,
}

impl Doc {
    pub fn section(&self, name: &str) -> Option<&Section> {
        self.sections.iter().find(|s| s.name == name)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ParseError {
    pub line: usize,
    pub msg: String,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.msg)
    }
}

pub fn parse(text: &str) -> Result<Doc, ParseError> {
    let mut doc = Doc::default();
    for (i, raw) in text.lines().enumerate() {
        let n = i + 1;
        let err = |msg: String| ParseError { line: n, msg };
        let line = strip_comment(raw).map_err(|m| err(m))?.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix('[') {
            let name = rest.strip_suffix(']').ok_or_else(|| err("bad section header".into()))?.trim();
            if name.is_empty() || !name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') {
                return Err(err(format!("bad section name '{name}' (use a-z, 0-9, _)")));
            }
            if doc.section(name).is_some() {
                return Err(err(format!("duplicate section [{name}]")));
            }
            doc.sections.push(Section { name: name.to_string(), line: n, entries: Vec::new() });
            continue;
        }
        let (k, v) = line.split_once('=').ok_or_else(|| err("expected key = value".into()))?;
        let key = k.trim();
        if key.is_empty() || !key.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') {
            return Err(err(format!("bad key '{key}' (use a-z, 0-9, _)")));
        }
        let value = parse_value(v.trim()).map_err(|m| err(format!("{key}: {m}")))?;
        let sec = doc.sections.last_mut().ok_or_else(|| err(format!("key '{key}' outside a [section]")))?;
        if sec.get(key).is_some() {
            return Err(err(format!("duplicate key '{key}' in [{}]", sec.name)));
        }
        sec.entries.push(Entry { key: key.to_string(), value, line: n });
    }
    Ok(doc)
}

fn strip_comment(s: &str) -> Result<&str, String> {
    let mut in_str = false;
    let mut escaped = false;
    for (i, c) in s.char_indices() {
        if in_str {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        match c {
            '"' => in_str = true,
            '#' => return Ok(&s[..i]),
            _ => {}
        }
    }
    if in_str {
        return Err("unterminated string".into());
    }
    Ok(s)
}

fn parse_value(v: &str) -> Result<Value, String> {
    if v.is_empty() {
        return Err("missing value".into());
    }
    if v == "true" {
        return Ok(Value::Bool(true));
    }
    if v == "false" {
        return Ok(Value::Bool(false));
    }
    if v.starts_with('"') {
        return parse_str(v).map(Value::Str);
    }
    if let Some(inner) = v.strip_prefix('[') {
        let inner = inner.strip_suffix(']').ok_or("unterminated list")?;
        let mut out = Vec::new();
        for part in split_list(inner)? {
            let p = part.trim();
            if p.is_empty() {
                continue;
            }
            if p.starts_with('[') {
                return Err("nested lists are not supported".into());
            }
            out.push(parse_value(p)?);
        }
        return Ok(Value::List(out));
    }
    if v.starts_with('{') {
        return Err("inline tables are not supported".into());
    }
    let t = v.replace('_', "");
    if let Ok(i) = t.parse::<i64>() {
        return Ok(Value::Int(i));
    }
    if t.contains('.') {
        if let Ok(f) = t.parse::<f64>() {
            if f.is_finite() {
                return Ok(Value::Float(f));
            }
        }
    }
    Err(format!("bad value '{v}'"))
}

/// Splits on commas outside strings.
fn split_list(s: &str) -> Result<Vec<&str>, String> {
    let mut out = Vec::new();
    let (mut start, mut in_str, mut esc) = (0usize, false, false);
    for (i, c) in s.char_indices() {
        if in_str {
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        match c {
            '"' => in_str = true,
            ',' => {
                out.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    if in_str {
        return Err("unterminated string in list".into());
    }
    out.push(&s[start..]);
    Ok(out)
}

fn parse_str(v: &str) -> Result<String, String> {
    let body = v.strip_prefix('"').ok_or("expected string")?;
    let mut out = String::new();
    let mut chars = body.chars();
    loop {
        match chars.next() {
            None => return Err("unterminated string".into()),
            Some('"') => break,
            Some('\\') => match chars.next() {
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('n') => out.push('\n'),
                other => return Err(format!("bad escape \\{}", other.map(String::from).unwrap_or_default())),
            },
            Some(c) => out.push(c),
        }
    }
    if !chars.as_str().trim().is_empty() {
        return Err("text after closing quote".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sections_values_and_comments() {
        let d = parse(
            "# top\n[card]\nid = \"a#b\" # c\nn = 1_000\nf = 0.25\nb = true\nl = [\"x\", \"y,z\", 3]\n\n[effect_1]\nverb = \"field_add\"\n",
        )
        .unwrap();
        let c = d.section("card").unwrap();
        assert_eq!(c.get("id"), Some(&Value::Str("a#b".into())));
        assert_eq!(c.get("n"), Some(&Value::Int(1000)));
        assert_eq!(c.get("f"), Some(&Value::Float(0.25)));
        assert_eq!(c.get("b"), Some(&Value::Bool(true)));
        assert_eq!(
            c.get("l"),
            Some(&Value::List(vec![Value::Str("x".into()), Value::Str("y,z".into()), Value::Int(3)]))
        );
        assert_eq!(c.line_of("f"), 5);
        assert_eq!(d.sections.len(), 2);
    }

    #[test]
    fn escapes() {
        let d = parse("[s]\na = \"q\\\"uote\\\\ #x\"\n").unwrap();
        assert_eq!(d.section("s").unwrap().get("a"), Some(&Value::Str("q\"uote\\ #x".into())));
    }

    #[test]
    fn rejects_bad_input() {
        for (src, line) in [
            ("a = 1\n", 1),
            ("[s]\na = 1\na = 2\n", 3),
            ("[s]\n[s]\n", 2),
            ("[s]\na = {b = 1}\n", 2),
            ("[s]\na = \"open\n", 2),
            ("[s]\na = [1, [2]]\n", 2),
            ("[s]\na.b = 1\n", 2),
            ("[S]\n", 1),
            ("[s]\na = nope\n", 2),
            ("[s]\na = \"x\" y\n", 2),
            ("[s]\njust words\n", 2),
            ("[s]\na =\n", 2),
            ("[s]\na = inf\n", 2),
        ] {
            let e = parse(src).expect_err(src);
            assert_eq!(e.line, line, "{src}: {e}");
        }
    }
}
