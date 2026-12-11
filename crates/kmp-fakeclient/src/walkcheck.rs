//! `walk`: runs the message walker over real capture.bin files and reports coverage, so the
//! host-stream parsing is checked against real traffic before any live run.
//! capture.bin record: `[u64 t_ms][u8 out][u64 steam id][u8 channel][u32 len][bytes]`.

use crate::proto;
use std::collections::BTreeMap;

#[derive(Default)]
struct Tally {
    pkts: u64,
    raw_connect: u64,
    full: u64,
    stopped: BTreeMap<u8, u64>,
    trailing: u64,
    msgs: BTreeMap<u8, u64>,
}

pub fn main(paths: &[String]) -> i32 {
    let mut bad = 0;
    for p in paths {
        let data = match std::fs::read(p) {
            Ok(d) => d,
            Err(e) => {
                eprintln!("{p}: {e}");
                bad += 1;
                continue;
            }
        };
        let mut t = [Tally::default(), Tally::default()];
        let mut o = 0usize;
        while o + 22 <= data.len() {
            let out = data[o + 8] != 0;
            let len = u32::from_le_bytes([data[o + 18], data[o + 19], data[o + 20], data[o + 21]]) as usize;
            let Some(b) = data.get(o + 22..o + 22 + len) else { break };
            o += 22 + len;
            let tl = &mut t[out as usize];
            tl.pkts += 1;
            if b == [proto::RAW_CONNECT] {
                tl.raw_connect += 1;
                continue;
            }
            let w = proto::walk(b);
            for &(s, _) in &w.msgs {
                *tl.msgs.entry(b[s]).or_default() += 1;
            }
            match w.stopped_at {
                Some(c) => *tl.stopped.entry(c).or_default() += 1,
                None if w.trailing > 0 => tl.trailing += 1,
                None => tl.full += 1,
            }
        }
        println!("{p}");
        for (name, tl) in [("in ", &t[0]), ("out", &t[1])] {
            let walked = tl.pkts - tl.raw_connect;
            println!(
                "  {name}: packets {} (raw connect {}), fully walked {} ({:.2}%), stopped {:?}, trailing {}",
                tl.pkts,
                tl.raw_connect,
                tl.full,
                if walked > 0 { tl.full as f64 * 100.0 / walked as f64 } else { 100.0 },
                tl.stopped,
                tl.trailing
            );
            println!("       msgs by code {:?}", tl.msgs);
            if tl.full + tl.raw_connect != tl.pkts {
                bad += 1;
            }
        }
    }
    if bad == 0 {
        0
    } else {
        1
    }
}
