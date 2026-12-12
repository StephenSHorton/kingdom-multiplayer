//! Build gate: known-good game builds (compiled-in data file) and SHA-256 of game files (BCrypt).

use crate::win::*;
use std::io::Read;

pub const KNOWN: &str = include_str!("../data/known_builds.txt");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Build {
    pub label: String,
    pub pe_timestamp: u32,
    pub size_of_image: u32,
    pub sha_assembly: String,
    pub sha_metadata: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RvaCheck {
    pub label: String,
    pub class: String,
    pub method: String,
    pub argc: i32,
    pub rva: usize,
}

pub fn parse(text: &str) -> (Vec<Build>, Vec<RvaCheck>) {
    let mut builds = Vec::new();
    let mut rvas = Vec::new();
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        let t: Vec<&str> = line.split_whitespace().collect();
        match t.as_slice() {
            ["build", label, ts, size, a, m] => {
                if let (Ok(ts), Ok(size)) = (u32::from_str_radix(ts, 16), u32::from_str_radix(size, 16)) {
                    builds.push(Build {
                        label: label.to_string(),
                        pe_timestamp: ts,
                        size_of_image: size,
                        sha_assembly: a.to_ascii_lowercase(),
                        sha_metadata: m.to_ascii_lowercase(),
                    });
                }
            }
            ["rva", label, class, method, argc, rva] => {
                if let (Ok(argc), Ok(rva)) = (argc.parse(), usize::from_str_radix(rva, 16)) {
                    rvas.push(RvaCheck {
                        label: label.to_string(),
                        class: class.to_string(),
                        method: method.to_string(),
                        argc,
                        rva,
                    });
                }
            }
            _ => {}
        }
    }
    (builds, rvas)
}

/// The known build whose PE header identity (timestamp + image size) matches, if any.
pub fn match_pe(ts: u32, size: u32) -> Option<Build> {
    parse(KNOWN).0.into_iter().find(|b| b.pe_timestamp == ts && b.size_of_image == size)
}

pub fn rva_checks(label: &str) -> Vec<RvaCheck> {
    parse(KNOWN).1.into_iter().filter(|r| r.label == label).collect()
}

pub fn match_hashes(ga: &str, md: &str) -> Option<Build> {
    parse(KNOWN).0.into_iter().find(|b| b.sha_assembly == ga && b.sha_metadata == md)
}

/// SHA-256 of a file as lowercase hex, via Windows CNG (no hashing crate).
pub fn sha256_file(path: &std::path::Path) -> Result<String, String> {
    let mut f = std::fs::File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    let mut buf = vec![0u8; 1 << 20];
    let out = sha256_stream(|push| loop {
        match f.read(&mut buf) {
            Ok(0) => return Ok(()),
            Ok(n) => push(&buf[..n])?,
            Err(e) => return Err(format!("read: {e}")),
        }
    })?;
    Ok(out.iter().map(|b| format!("{b:02x}")).collect())
}

/// SHA-256 of bytes in memory (the handshake's mods hash), via Windows CNG.
pub fn sha256_bytes(data: &[u8]) -> Result<[u8; 32], String> {
    sha256_stream(|push| push(data))
}

/// SHA-256 over every chunk `feed` pushes.
fn sha256_stream(feed: impl FnOnce(&mut dyn FnMut(&[u8]) -> Result<(), String>) -> Result<(), String>) -> Result<[u8; 32], String> {
    unsafe {
        let mut alg: HANDLE = std::ptr::null_mut();
        let st = BCryptOpenAlgorithmProvider(&mut alg, wide("SHA256").as_ptr(), std::ptr::null(), 0);
        if st != 0 {
            return Err(format!("BCryptOpenAlgorithmProvider 0x{st:X}"));
        }
        let mut h: HANDLE = std::ptr::null_mut();
        let st = BCryptCreateHash(alg, &mut h, std::ptr::null_mut(), 0, std::ptr::null(), 0, 0);
        if st != 0 {
            BCryptCloseAlgorithmProvider(alg, 0);
            return Err(format!("BCryptCreateHash 0x{st:X}"));
        }
        let mut res = feed(&mut |chunk: &[u8]| {
            let st = BCryptHashData(h, chunk.as_ptr(), chunk.len() as u32, 0);
            if st != 0 {
                Err(format!("BCryptHashData 0x{st:X}"))
            } else {
                Ok(())
            }
        });
        let mut out = [0u8; 32];
        if res.is_ok() {
            let st = BCryptFinishHash(h, out.as_mut_ptr(), 32, 0);
            if st != 0 {
                res = Err(format!("BCryptFinishHash 0x{st:X}"));
            }
        }
        BCryptDestroyHash(h);
        BCryptCloseAlgorithmProvider(alg, 0);
        res.map(|_| out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_builds_parse() {
        let (b, r) = parse(KNOWN);
        assert!(!b.is_empty());
        assert!(r.iter().all(|x| b.iter().any(|y| y.label == x.label)));
        assert!(b.iter().all(|x| x.sha_assembly.len() == 64 && x.sha_metadata.len() == 64));
    }

    #[test]
    fn sha256_bytes_known_vector() {
        let h = sha256_bytes(b"abc").unwrap();
        assert_eq!(h.iter().map(|b| format!("{b:02x}")).collect::<String>(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let e = sha256_bytes(b"").unwrap();
        assert_eq!(e[0], 0xe3);
    }

    #[test]
    fn sha256_known_vector() {
        let dir = std::env::temp_dir().join(format!("kmp-sha-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("abc.txt");
        std::fs::write(&p, b"abc").unwrap();
        assert_eq!(sha256_file(&p).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
