//! The rig's own mirror of the game folder (`%LOCALAPPDATA%\kingdom-multiplayer\rig-game`).
//!
//! Rig runs start the game from the mirror, never from the Steam folder, so the Steam folder's
//! `version.dll` (the player's installed release) is never read or replaced by a rig run.
//!
//! Layout: real directories; every game file is a hard link to the Steam file (same volume) or a
//! copy when linking fails. No junctions or symlinks, so a recursive delete inside the mirror can
//! never reach the Steam folder. Invariant: no mirror file is ever opened for writing. Every
//! change is remove-then-create (or temp file plus rename), because writing through a hard link
//! would change the Steam folder's file. The mirror's `version.dll` and `steam_appid.txt` are our
//! own files with one link each; the source's `version.dll*`, `kingdom-multiplayer.*` and
//! `steam_appid.txt` are never mirrored.
//!
//! `kmp-rig-mirror.txt` (written last) records the source folder and its `GameAssembly.dll`
//! sha256. A missing or different stamp means the mirror is stale (or a build was interrupted)
//! and is rebuilt; the mirror's own `version.dll` survives a rebuild.

use std::path::{Path, PathBuf};

pub const STAMP: &str = "kmp-rig-mirror.txt";
pub const STEAM_APP_ID: &str = "701160";
const KEEP: &str = "version.dll";

pub fn mirror_root() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    base.join("kingdom-multiplayer").join("rig-game")
}

/// Top-level names of the source folder that are never mirrored: the installed loader and its
/// backups, the installer's record, and Steam's app id file (the mirror writes its own).
pub fn excluded(top_level_name: &str) -> bool {
    let n = top_level_name.to_ascii_lowercase();
    n.starts_with("version.dll") || n.starts_with("kingdom-multiplayer") || n == "steam_appid.txt" || n == STAMP || n.ends_with(".kmp-rig-tmp")
}

pub fn stamp_text(src: &Path, ga_sha: &str) -> String {
    format!("source {}\ngameassembly_sha256 {}\n", src.display(), ga_sha.to_ascii_lowercase())
}

#[derive(Debug, Default, PartialEq)]
pub struct Report {
    pub rebuilt: bool,
    pub linked: usize,
    pub copied: usize,
    pub why: String,
}

/// Makes `dst` a current mirror of `src`. `ga_sha` is the sha256 of `src\GameAssembly.dll`,
/// already checked against known_builds by the caller.
pub fn ensure(src: &Path, dst: &Path, exe: &str, ga_sha: &str) -> Result<Report, String> {
    let want = stamp_text(src, ga_sha);
    let have = std::fs::read_to_string(dst.join(STAMP)).ok();
    if have.as_deref() == Some(want.as_str()) && dst.join(exe).is_file() && dst.join("GameAssembly.dll").is_file() {
        return Ok(Report { why: "stamp matches".into(), ..Default::default() });
    }
    let why = match have {
        None => "no stamp (new or interrupted mirror)".to_string(),
        Some(h) if h != want => format!("stamp differs (was: {})", h.lines().nth(1).unwrap_or("?")),
        Some(_) => "game files missing".to_string(),
    };
    std::fs::create_dir_all(dst).map_err(|e| format!("create {}: {e}", dst.display()))?;
    let _ = remove_entry(&dst.join(STAMP));
    // Clear everything but our own version.dll.
    for e in std::fs::read_dir(dst).map_err(|e| format!("read {}: {e}", dst.display()))?.flatten() {
        if e.file_name().to_string_lossy().eq_ignore_ascii_case(KEEP) {
            continue;
        }
        remove_entry(&e.path())?;
    }
    let mut rep = Report { rebuilt: true, why, ..Default::default() };
    mirror_dir(src, dst, true, &mut rep)?;
    write_new(&dst.join("steam_appid.txt"), STEAM_APP_ID.as_bytes())?;
    if !dst.join(exe).is_file() {
        return Err(format!("{exe} missing in the mirror after the build"));
    }
    write_new(&dst.join(STAMP), want.as_bytes())?;
    Ok(rep)
}

fn mirror_dir(src: &Path, dst: &Path, top: bool, rep: &mut Report) -> Result<(), String> {
    for e in std::fs::read_dir(src).map_err(|e| format!("read {}: {e}", src.display()))?.flatten() {
        let name = e.file_name();
        if top && excluded(&name.to_string_lossy()) {
            continue;
        }
        let (s, d) = (e.path(), dst.join(&name));
        let md = std::fs::symlink_metadata(&s).map_err(|e| format!("{}: {e}", s.display()))?;
        if md.file_type().is_symlink() {
            return Err(format!("{}: link or junction in the game folder; not mirroring it", s.display()));
        }
        if md.is_dir() {
            std::fs::create_dir_all(&d).map_err(|e| format!("create {}: {e}", d.display()))?;
            mirror_dir(&s, &d, false, rep)?;
        } else if md.is_file() {
            let _ = remove_entry(&d);
            if std::fs::hard_link(&s, &d).is_ok() {
                rep.linked += 1;
            } else {
                std::fs::copy(&s, &d).map_err(|e| format!("copy {} -> {}: {e}", s.display(), d.display()))?;
                rep.copied += 1;
            }
        }
    }
    Ok(())
}

/// Removes a file, link or directory tree without following links or junctions.
fn remove_entry(p: &Path) -> Result<(), String> {
    let Ok(md) = std::fs::symlink_metadata(p) else { return Ok(()) };
    let r = if md.file_type().is_symlink() {
        std::fs::remove_dir(p).or_else(|_| std::fs::remove_file(p))
    } else if md.is_dir() {
        std::fs::remove_dir_all(p)
    } else {
        std::fs::remove_file(p)
    };
    r.map_err(|e| format!("remove {}: {e}", p.display()))
}

/// Creates `p` as a new file with one link (removes any existing entry first, never writes
/// through it).
fn write_new(p: &Path, data: &[u8]) -> Result<(), String> {
    remove_entry(p)?;
    std::fs::write(p, data).map_err(|e| format!("write {}: {e}", p.display()))
}

/// Installs `src` as `<mirror>\version.dll` by temp file plus rename inside the mirror. Returns
/// (previous sha256 or "absent", installed sha256). Fails if the result is not a single-link file.
pub fn install_dll(src: &Path, mirror: &Path) -> Result<(String, String), String> {
    let want = crate::sys::sha256_file(src)?;
    let dst = mirror.join(KEEP);
    let prev = crate::sys::sha256_file(&dst).unwrap_or_else(|_| "absent".into());
    if prev != want || link_count(&dst).unwrap_or(1) != 1 {
        let tmp = mirror.join("version.dll.kmp-rig-tmp");
        let _ = remove_entry(&tmp);
        std::fs::copy(src, &tmp).map_err(|e| format!("copy {} -> {}: {e}", src.display(), tmp.display()))?;
        std::fs::rename(&tmp, &dst).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            format!("rename into {}: {e}", dst.display())
        })?;
    }
    let got = crate::sys::sha256_file(&dst)?;
    if got != want {
        return Err(format!("installed version.dll sha256 {got} != source {want}"));
    }
    check_own_file(&dst)?;
    Ok((prev, got))
}

/// The file must exist and have exactly one link (it is not shared with the Steam folder).
pub fn check_own_file(p: &Path) -> Result<(), String> {
    match link_count(p) {
        Some(1) => Ok(()),
        Some(n) => Err(format!("{} has {n} hard links; it must be the mirror's own file", p.display())),
        None => Err(format!("{}: cannot read file info", p.display())),
    }
}

#[repr(C)]
#[derive(Default)]
struct ByHandleFileInformation {
    attributes: u32,
    creation: [u32; 2],
    last_access: [u32; 2],
    last_write: [u32; 2],
    volume_serial: u32,
    size_high: u32,
    size_low: u32,
    links: u32,
    index_high: u32,
    index_low: u32,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetFileInformationByHandle(h: *mut std::ffi::c_void, info: *mut ByHandleFileInformation) -> i32;
}

fn file_info(p: &Path) -> Option<ByHandleFileInformation> {
    use std::os::windows::io::AsRawHandle;
    let f = std::fs::File::open(p).ok()?;
    let mut i = ByHandleFileInformation::default();
    (unsafe { GetFileInformationByHandle(f.as_raw_handle() as _, &mut i) } != 0).then_some(i)
}

pub fn link_count(p: &Path) -> Option<u32> {
    file_info(p).map(|i| i.links)
}

/// (volume serial, file index): equal for two names of the same file.
#[cfg_attr(not(test), allow(dead_code))]
pub fn file_id(p: &Path) -> Option<(u32, u64)> {
    file_info(p).map(|i| (i.volume_serial, ((i.index_high as u64) << 32) | i.index_low as u64))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tmp(PathBuf);
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn tmp(tag: &str) -> Tmp {
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let p = std::env::temp_dir().join(format!("kmp-rig-mirror-test-{tag}-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&p).unwrap();
        Tmp(p)
    }
    fn put(p: &Path, b: &[u8]) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b).unwrap();
    }
    /// A fake game folder with the files that matter.
    fn fake_game(root: &Path) -> PathBuf {
        let s = root.join("src");
        put(&s.join("Game.exe"), b"exe");
        put(&s.join("GameAssembly.dll"), b"ga-v1");
        put(&s.join("version.dll"), b"installed-release");
        put(&s.join("version.dll.kmp-backup-1"), b"old");
        put(&s.join("kingdom-multiplayer.install.json"), b"{}");
        put(&s.join("steam_appid.txt"), b"1");
        put(&s.join("Game_Data").join("Plugins").join("x86_64").join("steam_api64.dll"), b"steam");
        put(&s.join("Game_Data").join("version.dll"), b"nested-is-game-data");
        s
    }

    #[test]
    fn exclusions() {
        for n in ["version.dll", "VERSION.DLL", "version.dll.kmp-backup-3", "kingdom-multiplayer.install.json", "steam_appid.txt", STAMP, "x.kmp-rig-tmp"] {
            assert!(excluded(n), "{n}");
        }
        for n in ["GameAssembly.dll", "KingdomTwoCrowns.exe", "KingdomTwoCrowns_Data", "D3D12", "UnityPlayer.dll"] {
            assert!(!excluded(n), "{n}");
        }
    }

    #[test]
    fn builds_links_and_skips_excluded() {
        let t = tmp("build");
        let src = fake_game(&t.0);
        let dst = t.0.join("mirror");
        let r = ensure(&src, &dst, "Game.exe", "AB").unwrap();
        assert!(r.rebuilt);
        assert_eq!(r.linked + r.copied, 4, "{r:?}");
        assert!(!dst.join("version.dll").exists());
        assert!(!dst.join("version.dll.kmp-backup-1").exists());
        assert!(!dst.join("kingdom-multiplayer.install.json").exists());
        assert_eq!(std::fs::read(dst.join("steam_appid.txt")).unwrap(), STEAM_APP_ID.as_bytes());
        check_own_file(&dst.join("steam_appid.txt")).unwrap();
        assert_eq!(std::fs::read(dst.join("Game_Data/version.dll")).unwrap(), b"nested-is-game-data");
        assert_eq!(std::fs::read(dst.join("Game_Data/Plugins/x86_64/steam_api64.dll")).unwrap(), b"steam");
        // same volume (temp dir): hard links to the very same files
        assert_eq!(r.copied, 0);
        assert_eq!(file_id(&dst.join("GameAssembly.dll")), file_id(&src.join("GameAssembly.dll")));
        assert_eq!(std::fs::read_to_string(dst.join(STAMP)).unwrap(), stamp_text(&src, "ab"));
        // second call: nothing to do
        let r2 = ensure(&src, &dst, "Game.exe", "ab").unwrap();
        assert!(!r2.rebuilt, "{r2:?}");
    }

    #[test]
    fn install_dll_never_touches_the_source() {
        let t = tmp("dll");
        let src = fake_game(&t.0);
        let dst = t.0.join("mirror");
        ensure(&src, &dst, "Game.exe", "ab").unwrap();
        let ours = t.0.join("ours.dll");
        put(&ours, b"our-loader-build");
        let (prev, got) = install_dll(&ours, &dst).unwrap();
        assert_eq!(prev, "absent");
        assert_eq!(got, crate::sys::sha256_file(&ours).unwrap());
        assert_eq!(std::fs::read(src.join("version.dll")).unwrap(), b"installed-release");
        assert_eq!(std::fs::read(dst.join("version.dll")).unwrap(), b"our-loader-build");
        check_own_file(&dst.join("version.dll")).unwrap();
        assert!(!dst.join("version.dll.kmp-rig-tmp").exists());
    }

    #[test]
    fn install_replaces_a_mirror_dll_that_is_linked_to_the_source() {
        // A bad mirror whose version.dll is a hard link to the Steam folder's: installing must
        // replace the name, never write through it.
        let t = tmp("linked");
        let src = fake_game(&t.0);
        let dst = t.0.join("mirror");
        ensure(&src, &dst, "Game.exe", "ab").unwrap();
        std::fs::hard_link(src.join("version.dll"), dst.join("version.dll")).unwrap();
        let ours = t.0.join("ours.dll");
        put(&ours, b"our-loader-build");
        install_dll(&ours, &dst).unwrap();
        assert_eq!(std::fs::read(src.join("version.dll")).unwrap(), b"installed-release");
        check_own_file(&src.join("version.dll")).unwrap();
        check_own_file(&dst.join("version.dll")).unwrap();
        // the same bytes as the source but linked: still replaced by an own file
        std::fs::remove_file(dst.join("version.dll")).unwrap();
        std::fs::hard_link(src.join("version.dll"), dst.join("version.dll")).unwrap();
        install_dll(&src.join("version.dll"), &dst).unwrap();
        check_own_file(&dst.join("version.dll")).unwrap();
        assert_eq!(std::fs::read(src.join("version.dll")).unwrap(), b"installed-release");
    }

    #[test]
    fn stale_stamp_rebuilds_keeps_our_dll_and_leaves_source_alone() {
        let t = tmp("stale");
        let src = fake_game(&t.0);
        let dst = t.0.join("mirror");
        ensure(&src, &dst, "Game.exe", "ab").unwrap();
        let ours = t.0.join("ours.dll");
        put(&ours, b"our-loader-build");
        install_dll(&ours, &dst).unwrap();
        put(&dst.join("leftover.txt"), b"x");
        // game update: Steam replaces GameAssembly.dll (new file), a file goes away
        std::fs::remove_file(src.join("GameAssembly.dll")).unwrap();
        put(&src.join("GameAssembly.dll"), b"ga-v2");
        std::fs::remove_file(src.join("Game_Data/version.dll")).unwrap();
        let before = crate::sys::snapshot(&[src.clone()]);
        let r = ensure(&src, &dst, "Game.exe", "cd").unwrap();
        assert!(r.rebuilt);
        assert!(r.why.contains("stamp differs"), "{}", r.why);
        assert_eq!(std::fs::read(dst.join("GameAssembly.dll")).unwrap(), b"ga-v2");
        assert!(!dst.join("leftover.txt").exists());
        assert!(!dst.join("Game_Data/version.dll").exists());
        assert_eq!(std::fs::read(dst.join("version.dll")).unwrap(), b"our-loader-build");
        assert_eq!(crate::sys::snapshot(&[src.clone()]), before);
        // an interrupted build (no stamp) is rebuilt too
        std::fs::remove_file(dst.join(STAMP)).unwrap();
        let r = ensure(&src, &dst, "Game.exe", "cd").unwrap();
        assert!(r.rebuilt && r.why.contains("no stamp"));
        assert_eq!(crate::sys::snapshot(&[src]), before);
    }

    #[test]
    fn junction_or_link_in_mirror_is_removed_without_following() {
        // remove_entry on a junction must not delete the target's files.
        let t = tmp("junction");
        let target = t.0.join("target");
        put(&target.join("keep.txt"), b"keep");
        let link = t.0.join("link");
        // A junction (mklink /J needs no elevation), the kind a mirror must never follow.
        let ok = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(&link).arg(&target).output().map(|o| o.status.success()).unwrap_or(false);
        assert!(ok, "mklink /J failed");
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        remove_entry(&link).unwrap();
        assert!(!link.exists());
        assert_eq!(std::fs::read(target.join("keep.txt")).unwrap(), b"keep");
    }
}
