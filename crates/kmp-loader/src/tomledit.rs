//! Changes boolean keys in a player's `kmp.toml` and keeps everything else as it was.
//!
//! The mod manager (manager.rs) writes `[mods] <id> = true|false` and `[packs] <id> = ...` with
//! this. It works on the file's bytes, so a byte order mark, bytes that are not UTF-8 (a comment
//! saved as ANSI), the newline style, comments, order and every other line stay byte for byte.
//! Keys are found with config.rs's own reading rules: `[section]` headers, `#` comments outside
//! strings, and a dotted key (`mods.counter = false` at the top) is the same key as `counter`
//! under `[mods]`. Where a key is written twice the reader keeps the last one, so every copy is
//! changed. A missing key goes after the last key of its section, or a new section at the end.
//! The result is read back and must give the wanted values with every other key unchanged, or
//! nothing is written.

use crate::config::{parse, Value};
use std::path::Path;

/// One line of the file: its text without the line end, and the line end (`\n`, `\r\n` or none).
struct Line<'a> {
    body: &'a [u8],
    end: &'a [u8],
}

fn split_lines(b: &[u8]) -> Vec<Line<'_>> {
    let mut out = Vec::new();
    let mut start = 0;
    while start < b.len() {
        match b[start..].iter().position(|&c| c == b'\n') {
            Some(i) => {
                let nl = start + i;
                let cr = nl > start && b[nl - 1] == b'\r';
                let body_end = if cr { nl - 1 } else { nl };
                out.push(Line { body: &b[start..body_end], end: &b[body_end..=nl] });
                start = nl + 1;
            }
            None => {
                out.push(Line { body: &b[start..], end: &[] });
                start = b.len();
            }
        }
    }
    out
}

/// Byte index where a `#` comment starts outside a string (config.rs `strip_comment`), or the length.
fn comment_at(s: &[u8]) -> usize {
    let mut in_str = false;
    for (i, &c) in s.iter().enumerate() {
        match c {
            b'"' => in_str = !in_str,
            b'#' if !in_str => return i,
            _ => {}
        }
    }
    s.len()
}

fn trim(s: &[u8]) -> &[u8] {
    let a = s.iter().position(|c| !c.is_ascii_whitespace()).unwrap_or(s.len());
    let b = s.iter().rposition(|c| !c.is_ascii_whitespace()).map_or(a, |i| i + 1);
    &s[a..b.max(a)]
}

/// What a line is, read the way config.rs reads it.
enum Kind {
    Blank,
    Section(String),
    /// Full key (`section.key`) and the byte range of its value in the line.
    Key(String, std::ops::Range<usize>),
    Other,
}

fn classify(body: &[u8], section: &str) -> Kind {
    let code = &body[..comment_at(body)];
    let t = trim(code);
    if t.is_empty() {
        return Kind::Blank;
    }
    if t[0] == b'[' {
        return match t.strip_suffix(b"]") {
            Some(n) => Kind::Section(String::from_utf8_lossy(trim(&n[1..])).into_owned()),
            None => Kind::Other,
        };
    }
    let Some(eq) = code.iter().position(|&c| c == b'=') else { return Kind::Other };
    let k = String::from_utf8_lossy(trim(&code[..eq])).into_owned();
    let key = if section.is_empty() { k } else { format!("{section}.{k}") };
    let after = &code[eq + 1..];
    let lead = after.iter().position(|c| !c.is_ascii_whitespace()).unwrap_or(after.len());
    let v_start = eq + 1 + lead;
    let v_end = v_start + trim(&code[v_start..]).len();
    Kind::Key(key, v_start..v_end)
}

/// `true` / `false`.
fn word(v: bool) -> &'static [u8] {
    if v {
        b"true"
    } else {
        b"false"
    }
}

/// The file with each `(full key, value)` set, e.g. `("mods.counter", false)`. Keys must be
/// `section.key` with one dot (the `[mods]` and `[packs]` tables). Returns the new bytes, or why
/// not. A file with the keys already right comes back unchanged.
pub fn set_bools(old: &[u8], changes: &[(&str, bool)]) -> Result<Vec<u8>, String> {
    // A UTF-16 save (Notepad's "Unicode") reads as nothing to config.rs, so the check below would
    // pass while ASCII lines were appended to it: refused instead.
    if old.starts_with(b"\xFF\xFE") || old.starts_with(b"\xFE\xFF") || old.contains(&0) {
        return Err("the file is not plain text (UTF-16?); save it as UTF-8".into());
    }
    let (bom, rest) = match old.strip_prefix(b"\xEF\xBB\xBF") {
        Some(r) => (&old[..3], r),
        None => (&old[..0], old),
    };
    let lines = split_lines(rest);
    let crlf = lines.iter().any(|l| l.end == b"\r\n");
    let nl: &[u8] = if crlf { b"\r\n" } else { b"\n" };
    // Per line: its section and kind.
    let mut section = String::new();
    let mut kinds = Vec::with_capacity(lines.len());
    for l in &lines {
        let k = classify(l.body, &section);
        if let Kind::Section(s) = &k {
            section = s.clone();
        }
        kinds.push((section.clone(), k));
    }
    let mut out_lines: Vec<Vec<u8>> = lines.iter().map(|l| [l.body, l.end].concat()).collect();
    // Lines to add: (insert after line index or None = at the end, section, text).
    let mut appended: Vec<(String, Vec<u8>)> = Vec::new();
    let mut inserts: Vec<(usize, Vec<u8>)> = Vec::new();
    for (key, v) in changes {
        let (sec, name) = key.split_once('.').ok_or(format!("'{key}' is not a section.key"))?;
        let mut found = false;
        for (i, (_, k)) in kinds.iter().enumerate() {
            if let Kind::Key(full, range) = k {
                if full == key {
                    let l = &lines[i];
                    out_lines[i] = [&l.body[..range.start], word(*v), &l.body[range.end..], l.end].concat();
                    found = true;
                }
            }
        }
        if found {
            continue;
        }
        let text = [name.as_bytes(), b" = ", word(*v)].concat();
        // After the last key line of the section's last block; a section that is there but empty:
        // after its header.
        let mut at = None;
        for (i, (s, k)) in kinds.iter().enumerate() {
            match k {
                Kind::Section(n) if n == sec => at = Some(i),
                Kind::Key(..) if s == sec => at = Some(i),
                _ => {}
            }
        }
        match at {
            Some(i) => inserts.push((i, text)),
            None => match appended.iter_mut().find(|(s, _)| s == sec) {
                Some((_, t)) => {
                    t.extend_from_slice(nl);
                    t.extend_from_slice(&text);
                }
                None => appended.push((sec.to_string(), text)),
            },
        }
    }
    // Inserts, from the bottom so indices stay right; one after another at the same line keeps
    // their order.
    inserts.sort_by_key(|(i, _)| *i);
    for (i, text) in inserts.into_iter().rev() {
        // A last line with no line end gets one before the new line.
        if out_lines[i].ends_with(b"\n") {
            out_lines.insert(i + 1, [&text[..], nl].concat());
        } else {
            out_lines[i].extend_from_slice(nl);
            out_lines.insert(i + 1, text);
        }
    }
    let mut out: Vec<u8> = bom.to_vec();
    for l in &out_lines {
        out.extend_from_slice(l);
    }
    for (sec, text) in appended {
        if !out.is_empty() && !out.ends_with(b"\n") {
            out.extend_from_slice(nl);
        }
        if out.len() > bom.len() {
            out.extend_from_slice(nl);
        }
        out.extend_from_slice(format!("[{sec}]").as_bytes());
        out.extend_from_slice(nl);
        out.extend_from_slice(&text);
        out.extend_from_slice(nl);
    }
    check(old, &out, changes)?;
    Ok(out)
}

/// The new file must read as the old one with only `changes` applied.
fn check(old: &[u8], new: &[u8], changes: &[(&str, bool)]) -> Result<(), String> {
    let read = |b: &[u8]| parse(&String::from_utf8_lossy(b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(b)));
    let (mut a, errs_a) = read(old);
    let (b, errs_b) = read(new);
    if errs_a.len() != errs_b.len() {
        return Err(format!("the edit would change how the file reads ({} problems before, {} after)", errs_a.len(), errs_b.len()));
    }
    for (k, v) in changes {
        a.insert(k.to_string(), Value::Bool(*v));
    }
    if a != b {
        let diff: Vec<&String> = a.keys().chain(b.keys()).filter(|k| a.get(*k) != b.get(*k)).collect();
        return Err(format!("the edit would change other settings ({})", diff.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")));
    }
    Ok(())
}

/// Reads `path`, sets the keys and writes it back (temp file, then rename). Refuses a file that is
/// there but cannot be read. A missing file starts from `default_text`. Returns whether the file
/// changed.
pub fn write_bools(path: &Path, changes: &[(&str, bool)], default_text: &str) -> Result<bool, String> {
    let old = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => default_text.as_bytes().to_vec(),
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    let new = set_bools(&old, changes)?;
    if new == old && path.exists() {
        return Ok(false);
    }
    let tmp = path.with_extension("toml.kmp-new");
    std::fs::write(&tmp, &new).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("cannot replace {}: {e}", path.display()));
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(b: &[u8]) -> String {
        String::from_utf8_lossy(b).into_owned()
    }

    #[test]
    fn a_key_in_its_section_changes_its_value_only() {
        let old = b"\xEF\xBB\xBF# caf\xE9 settings\r\nenabled = true\r\n\r\n[mods]\r\n# a comment\r\ncounter = true   # keep this\r\nriders = false\r\n";
        let new = set_bools(old, &[("mods.counter", false)]).unwrap();
        assert_eq!(new, b"\xEF\xBB\xBF# caf\xE9 settings\r\nenabled = true\r\n\r\n[mods]\r\n# a comment\r\ncounter = false   # keep this\r\nriders = false\r\n");
    }

    #[test]
    fn a_missing_key_goes_after_the_last_key_of_its_section() {
        let old = b"[mods]\r\n# director = true\r\ncoinfall = true\r\n\r\n[coinfall]\r\nenabled = true\r\n";
        let new = set_bools(old, &[("mods.counter", false)]).unwrap();
        assert_eq!(s(&new), "[mods]\r\n# director = true\r\ncoinfall = true\r\ncounter = false\r\n\r\n[coinfall]\r\nenabled = true\r\n");
        // A commented-out key is not the key: it stays, and the key is added.
        let new = set_bools(old, &[("mods.director", false)]).unwrap();
        assert!(s(&new).contains("# director = true\r\ncoinfall = true\r\ndirector = false\r\n"), "{}", s(&new));
    }

    #[test]
    fn a_missing_section_is_added_at_the_end_in_the_files_newline_style() {
        assert_eq!(s(&set_bools(b"enabled = true\n", &[("mods.counter", false)]).unwrap()), "enabled = true\n\n[mods]\ncounter = false\n");
        assert_eq!(s(&set_bools(b"enabled = true", &[("mods.counter", false), ("mods.riders", false)]).unwrap()), "enabled = true\n\n[mods]\ncounter = false\nriders = false\n");
        assert_eq!(s(&set_bools(b"a = 1\r\n", &[("packs.steeds-extra", false)]).unwrap()), "a = 1\r\n\r\n[packs]\r\nsteeds-extra = false\r\n");
        assert_eq!(s(&set_bools(b"", &[("mods.counter", true)]).unwrap()), "[mods]\ncounter = true\n");
    }

    #[test]
    fn a_dotted_key_and_duplicates_are_the_same_key() {
        let old = b"mods.counter = true\n[mods]\ncounter = true\n[x]\nmods.counter = true\n";
        let new = set_bools(old, &[("mods.counter", false)]).unwrap();
        // The top-level dotted key and the [mods] one change; `x.mods.counter` is another key.
        assert_eq!(s(&new), "mods.counter = false\n[mods]\ncounter = false\n[x]\nmods.counter = true\n");
    }

    #[test]
    fn a_last_line_without_a_line_end_gets_one() {
        let new = set_bools(b"[mods]\r\ncoinfall = true", &[("mods.counter", false)]).unwrap();
        assert_eq!(s(&new), "[mods]\r\ncoinfall = true\r\ncounter = false");
    }

    #[test]
    fn an_unchanged_value_gives_the_same_bytes() {
        let old = b"[mods]\ncounter = false # off\n";
        assert_eq!(set_bools(old, &[("mods.counter", false)]).unwrap(), old.to_vec());
    }

    #[test]
    fn an_edit_that_would_change_another_setting_is_refused() {
        // A value that is not a bool: replacing it is fine as long as the result reads right.
        assert!(set_bools(b"[mods]\ncounter = 0\n", &[("mods.counter", false)]).is_ok());
        assert!(set_bools(b"[mods]\ncounter = true\n", &[("nodot", false)]).is_err());
    }

    #[test]
    fn a_utf16_file_is_refused() {
        let utf16: Vec<u8> = "\u{feff}[mods]\r\ncounter = true\r\n".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        assert!(set_bools(&utf16, &[("mods.counter", false)]).is_err());
        let be: Vec<u8> = "\u{feff}a = 1\n".encode_utf16().flat_map(|u| u.to_be_bytes()).collect();
        assert!(set_bools(&be, &[("mods.counter", false)]).is_err());
        assert!(set_bools(b"a = 1\n\0", &[("mods.counter", false)]).is_err());
    }

    #[test]
    fn the_installers_file_keeps_every_other_byte() {
        let old = include_bytes!("../../../tools/kmp.default.toml");
        for (key, v) in [("mods.counter", false), ("mods.coinfall", false), ("mods.director", true), ("packs.steeds-extra", false)] {
            let new = set_bools(old, &[(key, v)]).unwrap();
            let (m, errs) = parse(&s(&new));
            assert!(errs.is_empty());
            assert_eq!(m.get(key), Some(&Value::Bool(v)));
            // Only lines were added or one value changed: every old line is still there in order.
            let old_lines: Vec<&[u8]> = old.split(|&c| c == b'\n').collect();
            let new_lines: Vec<&[u8]> = new.split(|&c| c == b'\n').collect();
            let changed = old_lines.iter().filter(|l| !new_lines.contains(l)).count();
            assert!(changed <= 1, "{key}: {changed} lines changed");
            let crlf = |b: &[u8]| b.windows(2).filter(|w| w == b"\r\n").count() == b.iter().filter(|&&c| c == b'\n').count();
            assert_eq!(crlf(&new), crlf(old), "{key}: the newline style is kept");
        }
    }

    #[test]
    fn write_refuses_a_file_it_cannot_read_and_creates_a_missing_one() {
        let dir = std::env::temp_dir().join(format!("kmp-tomledit-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("kmp.toml");
        let _ = std::fs::remove_file(&p);
        assert_eq!(write_bools(&p, &[("mods.counter", false)], "enabled = true\n"), Ok(true));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "enabled = true\n\n[mods]\ncounter = false\n");
        assert_eq!(write_bools(&p, &[("mods.counter", false)], ""), Ok(false));
        // A folder where the file should be cannot be read as a file.
        let d = dir.join("folder.toml");
        let _ = std::fs::create_dir_all(&d);
        assert!(write_bools(&d, &[("mods.counter", false)], "").is_err());
        assert!(d.is_dir());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
