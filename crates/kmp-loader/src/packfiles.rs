//! Content-pack files as one canonical bundle (docs/design/PACKS.md section 8).
//!
//! The same rules hold for a pack installed on disk and a pack a host sends a joiner (data only,
//! never code; Stephen 2026-12-12):
//! - only the pack layout (PACKS.md section 1): `mod.toml`, `README.md`, `content/<name>.toml`,
//!   `src/<name>.toml`, `sprites/<name>.png`; names `[a-z0-9][a-z0-9_-]*`, at most 64 characters,
//!   never a Windows device name (`con`, `nul`, `com1`, ...); no other file, folder or link;
//! - text files are UTF-8 without control characters (tab, CR and LF allowed); PNGs are 8-bit
//!   RGBA, not interlaced, at most 4096 px a side (PACKS.md section 5);
//! - caps: [`MAX_FILES`] files, [`MAX_FILE_BYTES`] per file, [`MAX_PACK_BYTES`] per bundle.
//!
//! A bundle is `"KPK1" | count u16 | (path_len u8 | path | len u32 | bytes)*` with the files sorted
//! by path (strictly, so no duplicates), little endian. Its sha256 is the pack's content hash: the
//! same files give the same bytes and the same hash on every PC.

use std::path::{Path, PathBuf};

pub const MAGIC: &[u8; 4] = b"KPK1";
pub const MAX_FILES: usize = 256;
pub const MAX_FILE_BYTES: usize = 1 << 20;
/// Largest bundle (all files plus framing) a pack may have, here or sent by a host.
pub const MAX_PACK_BYTES: usize = 4 << 20;
pub const MAX_NAME: usize = 64;
pub const MAX_PNG_SIDE: u32 = 4096;
const MAX_PATH: usize = 8 + MAX_NAME + 5;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackFile {
    /// Relative path with `/` separators, as checked by [`check_path`].
    pub path: String,
    pub bytes: Vec<u8>,
}

const DEVICE_NAMES: [&str; 22] = ["con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9"];

fn check_name(stem: &str) -> Result<(), String> {
    let ok_chars = stem.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
    let first = stem.bytes().next().is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    if stem.is_empty() || stem.len() > MAX_NAME || !ok_chars || !first {
        return Err(format!("file name '{stem}' is not [a-z0-9][a-z0-9_-]* of at most {MAX_NAME} characters"));
    }
    if DEVICE_NAMES.contains(&stem) {
        return Err(format!("file name '{stem}' is a Windows device name"));
    }
    Ok(())
}

/// Longest pack id (its folder name in the session cache).
pub const MAX_PACK_ID: usize = 48;

/// Whether `id` may name a pack: the file-name rule, at most [`MAX_PACK_ID`] characters. Checked
/// on an offer before anything is downloaded and again before the cache folder is made.
pub fn check_pack_id(id: &str) -> Result<(), String> {
    if id.len() > MAX_PACK_ID {
        return Err(format!("pack id is longer than {MAX_PACK_ID} characters"));
    }
    check_name(id).map_err(|e| format!("pack id: {e}"))
}

/// Whether `path` is a place a pack file may live (PACKS.md section 1).
pub fn check_path(path: &str) -> Result<(), String> {
    if path.len() > MAX_PATH {
        return Err(format!("path '{path}' is too long"));
    }
    let parts: Vec<&str> = path.split('/').collect();
    match parts.as_slice() {
        ["mod.toml"] | ["README.md"] => Ok(()),
        [dir, file] => {
            let ext = match *dir {
                "content" | "src" => ".toml",
                "sprites" => ".png",
                _ => return Err(format!("'{path}' is not in the pack layout (mod.toml, README.md, content/, src/, sprites/)")),
            };
            let stem = file.strip_suffix(ext).ok_or_else(|| format!("'{path}': {dir}/ holds {ext} files only"))?;
            check_name(stem).map_err(|e| format!("'{path}': {e}"))
        }
        _ => Err(format!("'{path}' is not in the pack layout (mod.toml, README.md, content/, src/, sprites/)")),
    }
}

fn check_text(path: &str, b: &[u8]) -> Result<(), String> {
    let s = std::str::from_utf8(b).map_err(|_| format!("'{path}' is not UTF-8 text"))?;
    if let Some(c) = s.chars().find(|c| c.is_control() && !matches!(c, '\t' | '\r' | '\n')) {
        return Err(format!("'{path}' holds control character U+{:04X}", c as u32));
    }
    Ok(())
}

fn check_png(path: &str, b: &[u8]) -> Result<(), String> {
    if b.len() < 33 || &b[..8] != b"\x89PNG\r\n\x1a\n" || &b[12..16] != b"IHDR" || b[8..12] != [0, 0, 0, 13] {
        return Err(format!("'{path}' is not a PNG"));
    }
    let w = u32::from_be_bytes([b[16], b[17], b[18], b[19]]);
    let h = u32::from_be_bytes([b[20], b[21], b[22], b[23]]);
    let (depth, ctype, interlace) = (b[24], b[25], b[28]);
    if w == 0 || h == 0 || w > MAX_PNG_SIDE || h > MAX_PNG_SIDE {
        return Err(format!("'{path}': size {w}x{h} (1..{MAX_PNG_SIDE} per side)"));
    }
    if depth != 8 || ctype != 6 || interlace != 0 {
        return Err(format!("'{path}' must be 8-bit RGBA, not interlaced (PACKS.md section 5)"));
    }
    Ok(())
}

/// One file: its place, its size and its type's checks.
pub fn check_file(f: &PackFile) -> Result<(), String> {
    check_path(&f.path)?;
    if f.bytes.len() > MAX_FILE_BYTES {
        return Err(format!("'{}' is {} bytes (at most {MAX_FILE_BYTES})", f.path, f.bytes.len()));
    }
    if f.path.ends_with(".png") {
        check_png(&f.path, &f.bytes)
    } else {
        check_text(&f.path, &f.bytes)
    }
}

/// A whole pack: every file, the count, `mod.toml` present, at least one content entry, no
/// duplicates, and the bundle within [`MAX_PACK_BYTES`].
pub fn check_files(files: &[PackFile]) -> Result<(), String> {
    if files.len() > MAX_FILES {
        return Err(format!("{} files (at most {MAX_FILES})", files.len()));
    }
    let mut seen = std::collections::BTreeSet::new();
    for f in files {
        check_file(f)?;
        if !seen.insert(f.path.as_str()) {
            return Err(format!("'{}' is listed twice", f.path));
        }
    }
    if !seen.contains("mod.toml") {
        return Err("no mod.toml".into());
    }
    if !seen.iter().any(|p| p.starts_with("content/")) {
        return Err("no content entries".into());
    }
    let size = bundle_len(files);
    if size > MAX_PACK_BYTES {
        return Err(format!("pack is {size} bytes (at most {MAX_PACK_BYTES})"));
    }
    Ok(())
}

fn bundle_len(files: &[PackFile]) -> usize {
    6 + files.iter().map(|f| 1 + f.path.len() + 4 + f.bytes.len()).sum::<usize>()
}

/// Reads a pack folder from disk under the same rules a received pack meets. Links, other files
/// and other folders are errors, not skipped: what is shared must be exactly what is checked.
pub fn scan_dir(dir: &Path) -> Result<Vec<PackFile>, String> {
    let mut files = Vec::new();
    let top = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut total = 0usize;
    for e in top {
        let e = e.map_err(|e| e.to_string())?;
        let name = e.file_name().to_string_lossy().to_string();
        let md = std::fs::symlink_metadata(e.path()).map_err(|e| format!("{name}: {e}"))?;
        if md.file_type().is_symlink() {
            return Err(format!("'{name}' is a link"));
        }
        if md.is_dir() {
            if !matches!(name.as_str(), "content" | "src" | "sprites") {
                return Err(format!("folder '{name}' is not in the pack layout"));
            }
            for e2 in std::fs::read_dir(e.path()).map_err(|e| format!("{name}: {e}"))? {
                let e2 = e2.map_err(|e| e.to_string())?;
                let n2 = e2.file_name().to_string_lossy().to_string();
                let path = format!("{name}/{n2}");
                let md2 = std::fs::symlink_metadata(e2.path()).map_err(|e| format!("{path}: {e}"))?;
                if !md2.is_file() || md2.file_type().is_symlink() {
                    return Err(format!("'{path}' is not a plain file"));
                }
                check_path(&path)?;
                total += md2.len() as usize;
                if md2.len() as usize > MAX_FILE_BYTES || total > MAX_PACK_BYTES {
                    return Err(format!("'{path}': pack files too large"));
                }
                files.push(PackFile { bytes: std::fs::read(e2.path()).map_err(|e| format!("{path}: {e}"))?, path });
            }
        } else if md.is_file() {
            check_path(&name)?;
            total += md.len() as usize;
            if md.len() as usize > MAX_FILE_BYTES || total > MAX_PACK_BYTES {
                return Err(format!("'{name}': pack files too large"));
            }
            files.push(PackFile { bytes: std::fs::read(e.path()).map_err(|e| format!("{name}: {e}"))?, path: name });
        } else {
            return Err(format!("'{name}' is not a plain file"));
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    check_files(&files)?;
    Ok(files)
}

/// The canonical bundle of checked files (sorted here).
pub fn encode(files: &[PackFile]) -> Vec<u8> {
    let mut v: Vec<&PackFile> = files.iter().collect();
    v.sort_by(|a, b| a.path.cmp(&b.path));
    encode_unchecked(&v)
}

/// Bundle bytes in the given order with no checks (the encoder, and test tampering).
pub fn encode_unchecked(files: &[&PackFile]) -> Vec<u8> {
    let mut out = Vec::with_capacity(6 + files.iter().map(|f| 5 + f.path.len() + f.bytes.len()).sum::<usize>());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(files.len().min(u16::MAX as usize) as u16).to_le_bytes());
    for f in files {
        let p = f.path.as_bytes();
        out.push(p.len().min(255) as u8);
        out.extend_from_slice(&p[..p.len().min(255)]);
        out.extend_from_slice(&(f.bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&f.bytes);
    }
    out
}

/// Reads a bundle (any source) and checks it like a pack on disk: bounds first, then every rule.
pub fn decode(b: &[u8]) -> Result<Vec<PackFile>, String> {
    if b.len() > MAX_PACK_BYTES {
        return Err(format!("pack is {} bytes (at most {MAX_PACK_BYTES})", b.len()));
    }
    if b.len() < 6 || &b[..4] != MAGIC {
        return Err("not a pack bundle".into());
    }
    let n = u16::from_le_bytes([b[4], b[5]]) as usize;
    if n > MAX_FILES {
        return Err(format!("{n} files (at most {MAX_FILES})"));
    }
    let mut pos = 6usize;
    let mut files: Vec<PackFile> = Vec::with_capacity(n);
    for _ in 0..n {
        let pl = *b.get(pos).ok_or("bundle truncated")? as usize;
        pos += 1;
        let p = b.get(pos..pos + pl).ok_or("bundle truncated")?;
        pos += pl;
        let path = std::str::from_utf8(p).map_err(|_| "a path is not UTF-8")?.to_string();
        check_path(&path)?;
        let lb = b.get(pos..pos + 4).ok_or("bundle truncated")?;
        let len = u32::from_le_bytes([lb[0], lb[1], lb[2], lb[3]]) as usize;
        pos += 4;
        if len > MAX_FILE_BYTES {
            return Err(format!("'{path}' is {len} bytes (at most {MAX_FILE_BYTES})"));
        }
        let bytes = b.get(pos..pos + len).ok_or("bundle truncated")?.to_vec();
        pos += len;
        if let Some(prev) = files.last() {
            if prev.path >= path {
                return Err(format!("'{path}' is out of order or listed twice"));
            }
        }
        files.push(PackFile { path, bytes });
    }
    if pos != b.len() {
        return Err("bytes after the last file".into());
    }
    check_files(&files)?;
    Ok(files)
}

/// The file's place under `dir`, built from its checked components (never by joining a received
/// string as a path).
pub fn file_path(dir: &Path, f: &PackFile) -> Result<PathBuf, String> {
    check_path(&f.path)?;
    let mut p = dir.to_path_buf();
    for c in f.path.split('/') {
        p.push(c);
    }
    Ok(p)
}

/// Writes checked files as the folder `dir` (replaced as a whole: written to `<dir>.tmp`, then
/// renamed into place).
pub fn write_dir(dir: &Path, files: &[PackFile]) -> Result<(), String> {
    check_files(files)?;
    let name = dir.file_name().ok_or("no folder name")?.to_string_lossy().to_string();
    let tmp = dir.with_file_name(format!("{name}.tmp"));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    for f in files {
        let p = file_path(&tmp, f)?;
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::fs::write(&p, &f.bytes).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    let _ = std::fs::remove_dir_all(dir);
    std::fs::rename(&tmp, dir).map_err(|e| format!("{} -> {}: {e}", tmp.display(), dir.display()))
}

pub fn hash(bundle: &[u8]) -> [u8; 32] {
    crate::builds::sha256_bytes(bundle).unwrap_or([0; 32])
}

pub fn hex(h: &[u8; 32]) -> String {
    h.iter().map(|b| format!("{b:02x}")).collect()
}

/// The text of a pack file as the loader's parser reads it.
pub fn text<'a>(files: &'a [PackFile], path: &str) -> Option<&'a str> {
    files.iter().find(|f| f.path == path).and_then(|f| std::str::from_utf8(&f.bytes).ok())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn png(w: u32, h: u32, ctype: u8) -> Vec<u8> {
        let mut v = b"\x89PNG\r\n\x1a\n".to_vec();
        v.extend_from_slice(&13u32.to_be_bytes());
        v.extend_from_slice(b"IHDR");
        v.extend_from_slice(&w.to_be_bytes());
        v.extend_from_slice(&h.to_be_bytes());
        v.extend_from_slice(&[8, ctype, 0, 0, 0]);
        v.extend_from_slice(&[0; 4]);
        v
    }

    pub fn f(path: &str, bytes: &[u8]) -> PackFile {
        PackFile { path: path.into(), bytes: bytes.to_vec() }
    }

    pub fn sample() -> Vec<PackFile> {
        vec![f("mod.toml", b"id = \"p\"\nversion = \"1.0.0\"\nkind = \"data\"\n"), f("content/a.toml", b"[entry]\nkey = \"a\"\ntype = \"projectile\"\n"), f("sprites/a.png", &png(8, 4, 6))]
    }

    #[test]
    fn paths_follow_the_layout() {
        for ok in ["mod.toml", "README.md", "content/grey_warhorse.toml", "src/chaingun-weapon.toml", "sprites/a1.png"] {
            assert!(check_path(ok).is_ok(), "{ok}");
        }
        for bad in ["../x.toml", "content/../mod.toml", "content/x/y.toml", "/mod.toml", "content\\x.toml", "C:/x.toml", "content/X.toml", "content/.toml", "content/a.png", "sprites/a.toml", "evil.dll", "content/a.toml.exe", "content/con.toml", "src/nul.toml", "sprites/com1.png", "content/_a.toml", "other/a.toml", "content/", ""] {
            assert!(check_path(bad).is_err(), "{bad}");
        }
        assert!(check_path(&format!("content/{}.toml", "a".repeat(MAX_NAME + 1))).is_err());
    }

    #[test]
    fn file_types_are_checked() {
        assert!(check_file(&f("content/a.toml", b"x = 1\r\n\ty = 2\n")).is_ok());
        assert!(check_file(&f("content/a.toml", b"x = 1\0")).is_err());
        assert!(check_file(&f("content/a.toml", &[0xff, 0xfe])).is_err());
        assert!(check_file(&f("sprites/a.png", &png(8, 4, 6))).is_ok());
        assert!(check_file(&f("sprites/a.png", &png(8, 4, 2))).is_err(), "RGB, not RGBA");
        assert!(check_file(&f("sprites/a.png", &png(0, 4, 6))).is_err());
        assert!(check_file(&f("sprites/a.png", &png(MAX_PNG_SIDE + 1, 4, 6))).is_err());
        assert!(check_file(&f("sprites/a.png", b"MZ\x90\0not a png at all, a program")).is_err());
        assert!(check_file(&f("content/a.toml", &vec![b'#'; MAX_FILE_BYTES + 1])).is_err());
    }

    #[test]
    fn bundles_round_trip_and_hash_the_same_files_the_same() {
        let files = sample();
        let mut rev = files.clone();
        rev.reverse();
        let a = encode(&files);
        assert_eq!(a, encode(&rev), "order does not matter: the bundle is sorted");
        assert_eq!(hash(&a), hash(&encode(&rev)));
        let back = decode(&a).unwrap();
        assert_eq!(back.len(), 3);
        assert_eq!(back[0].path, "content/a.toml");
        let mut other = files.clone();
        other[0].bytes.push(b'\n');
        assert_ne!(hash(&a), hash(&encode(&other)));
    }

    #[test]
    fn bad_bundles_are_refused() {
        let files = sample();
        let good = encode(&files);
        // Truncated, trailing bytes, wrong magic.
        assert!(decode(&good[..good.len() - 1]).is_err());
        let mut t = good.clone();
        t.push(0);
        assert!(decode(&t).is_err());
        let mut m = good.clone();
        m[0] = b'X';
        assert!(decode(&m).is_err());
        // A program, a path escaping the pack, a duplicate, out of order.
        let with = |extra: PackFile| {
            let mut v: Vec<PackFile> = files.clone();
            v.push(extra);
            v.sort_by(|a, b| a.path.cmp(&b.path));
            encode_unchecked(&v.iter().collect::<Vec<_>>())
        };
        assert!(decode(&with(f("evil.dll", b"MZ"))).unwrap_err().contains("evil.dll"));
        assert!(decode(&with(f("../evil.toml", b"x = 1"))).unwrap_err().contains("../evil.toml"));
        assert!(decode(&with(f("content/a.toml", b"x = 1"))).is_err(), "duplicate");
        let rev: Vec<&PackFile> = files.iter().rev().collect();
        assert!(decode(&encode_unchecked(&rev)).unwrap_err().contains("out of order"));
        // No mod.toml, no content.
        assert!(decode(&encode(&files[1..])).unwrap_err().contains("mod.toml"));
        assert!(decode(&encode(&[files[0].clone()])).unwrap_err().contains("content"));
        // A file claiming more bytes than the cap, and an oversize pack.
        let mut big = good.clone();
        let at = 6 + 1 + "content/a.toml".len();
        big[at..at + 4].copy_from_slice(&((MAX_FILE_BYTES + 1) as u32).to_le_bytes());
        assert!(decode(&big).is_err());
        assert!(decode(&vec![0u8; MAX_PACK_BYTES + 1]).unwrap_err().contains("at most"));
        let many: Vec<PackFile> = (0..5).map(|i| f(&format!("src/s{i}.toml"), &vec![b'#'; MAX_FILE_BYTES])).chain(files.iter().cloned()).collect();
        assert!(check_files(&many).unwrap_err().contains("pack is"));
    }

    #[test]
    fn disk_round_trip_and_the_scan_refuses_strays() {
        let root = std::env::temp_dir().join(format!("kmp-packfiles-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("p");
        std::fs::create_dir_all(&root).unwrap();
        let files = sample();
        write_dir(&dir, &files).unwrap();
        let back = scan_dir(&dir).unwrap();
        assert_eq!(encode(&back), encode(&files));
        // Rewriting replaces the whole folder.
        write_dir(&dir, &files[..2]).unwrap();
        assert!(!dir.join("sprites").join("a.png").exists());
        assert!(!root.join("p.tmp").exists());
        // A stray file or folder makes the pack invalid.
        std::fs::write(dir.join("notes.txt"), b"x").unwrap();
        assert!(scan_dir(&dir).unwrap_err().contains("notes.txt"));
        std::fs::remove_file(dir.join("notes.txt")).unwrap();
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        assert!(scan_dir(&dir).unwrap_err().contains("bin"));
        std::fs::remove_dir_all(dir.join("bin")).unwrap();
        std::fs::write(dir.join("content").join("x.dll"), b"MZ").unwrap();
        assert!(scan_dir(&dir).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_example_pack_passes() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packs/steeds-extra");
        let files = scan_dir(&dir).unwrap();
        assert!(files.iter().any(|f| f.path == "content/grey_warhorse.toml"));
        assert_eq!(decode(&encode(&files)).unwrap(), files);
    }
}
