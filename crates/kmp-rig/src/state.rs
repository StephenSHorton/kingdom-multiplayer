//! Run state shared between the supervisor and the short CLI commands.
//! `<rig>/current` names the active run dir; `<run>/state.txt` holds the run's state.
//! Format: `key=value` lines plus one tab-separated `inst` line per instance.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default)]
pub struct Inst {
    pub idx: usize,
    pub pid: u32,
    pub ctime: u64,
    pub port: u16,
    pub profile: String,
    pub ready: bool,
    pub exited: bool,
    pub dir: PathBuf,
}

impl Inst {
    pub fn kmp_log(&self) -> PathBuf {
        self.dir.join("home").join("logs").join("kmp.log")
    }
    pub fn player_log(&self) -> PathBuf {
        self.dir.join("Player.log")
    }
}

#[derive(Debug, Clone, Default)]
pub struct State {
    pub run_dir: PathBuf,
    pub supervisor_pid: u32,
    pub supervisor_ctime: u64,
    /// starting | launching | ready | stopping | done | failed
    pub phase: String,
    pub message: String,
    pub deadline_unix: u64,
    pub insts: Vec<Inst>,
}

pub fn rig_root() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    base.join("kingdom-multiplayer").join("rig")
}

pub fn current_run() -> Option<PathBuf> {
    let t = std::fs::read_to_string(rig_root().join("current")).ok()?;
    let p = PathBuf::from(t.trim());
    (!t.trim().is_empty()).then_some(p)
}

pub fn set_current(run: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(rig_root())?;
    write_atomic(&rig_root().join("current"), run.to_string_lossy().as_bytes())
}

pub fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)
}

impl State {
    pub fn path(run: &Path) -> PathBuf {
        run.join("state.txt")
    }

    pub fn save(&self) -> std::io::Result<()> {
        let mut s = String::new();
        s += &format!("run_dir={}\n", self.run_dir.display());
        s += &format!("supervisor_pid={}\n", self.supervisor_pid);
        s += &format!("supervisor_ctime={}\n", self.supervisor_ctime);
        s += &format!("phase={}\n", self.phase);
        s += &format!("message={}\n", self.message.replace('\n', " "));
        s += &format!("deadline_unix={}\n", self.deadline_unix);
        for i in &self.insts {
            s += &format!(
                "inst\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                i.idx,
                i.pid,
                i.ctime,
                i.port,
                i.profile,
                i.ready as u8,
                i.exited as u8,
                i.dir.display()
            );
        }
        write_atomic(&State::path(&self.run_dir), s.as_bytes())
    }

    pub fn load(run: &Path) -> Option<State> {
        let t = std::fs::read_to_string(State::path(run)).ok()?;
        Some(State::parse(&t))
    }

    pub fn parse(t: &str) -> State {
        let mut st = State::default();
        for line in t.lines() {
            if let Some(rest) = line.strip_prefix("inst\t") {
                let f: Vec<&str> = rest.splitn(8, '\t').collect();
                if f.len() == 8 {
                    st.insts.push(Inst {
                        idx: f[0].parse().unwrap_or(0),
                        pid: f[1].parse().unwrap_or(0),
                        ctime: f[2].parse().unwrap_or(0),
                        port: f[3].parse().unwrap_or(0),
                        profile: f[4].to_string(),
                        ready: f[5] == "1",
                        exited: f[6] == "1",
                        dir: PathBuf::from(f[7]),
                    });
                }
                continue;
            }
            let Some((k, v)) = line.split_once('=') else { continue };
            match k {
                "run_dir" => st.run_dir = PathBuf::from(v),
                "supervisor_pid" => st.supervisor_pid = v.parse().unwrap_or(0),
                "supervisor_ctime" => st.supervisor_ctime = v.parse().unwrap_or(0),
                "phase" => st.phase = v.to_string(),
                "message" => st.message = v.to_string(),
                "deadline_unix" => st.deadline_unix = v.parse().unwrap_or(0),
                _ => {}
            }
        }
        st
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let st = State {
            run_dir: PathBuf::from("C:/x/run 1"),
            supervisor_pid: 5,
            supervisor_ctime: 77,
            phase: "ready".into(),
            message: "two\nlines".into(),
            deadline_unix: 9,
            insts: vec![Inst { idx: 1, pid: 42, ctime: 99, port: 47101, profile: "rig1".into(), ready: true, exited: false, dir: PathBuf::from("C:/x/run 1/i1") }],
        };
        let mut s = String::new();
        // reuse save's formatting through a temp dir
        let d = std::env::temp_dir().join("kmp-rig-state-test");
        std::fs::create_dir_all(&d).unwrap();
        let mut st2 = st.clone();
        st2.run_dir = d.clone();
        st2.save().unwrap();
        s.push_str(&std::fs::read_to_string(State::path(&d)).unwrap());
        let back = State::parse(&s);
        assert_eq!(back.phase, "ready");
        assert_eq!(back.message, "two lines");
        assert_eq!(back.insts.len(), 1);
        assert_eq!(back.insts[0].port, 47101);
        assert_eq!(back.insts[0].dir, PathBuf::from("C:/x/run 1/i1"));
        assert!(back.insts[0].ready && !back.insts[0].exited);
        let _ = std::fs::remove_dir_all(&d);
    }
}
