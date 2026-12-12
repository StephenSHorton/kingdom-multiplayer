//! director-sim: the Rust port of tools/sim/director_sim.py (DIFFICULTY.md D3).
//!
//!   director-sim            the DIFFICULTY.md §3.6 checkpoint table
//!   director-sim --report   the full report (the Python's output without its legacy DOC section)
//!   director-sim --check    the (a)-(d) target lines

use kmp_director::sim;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--report") {
        print!("{}", sim::report());
    } else if args.iter().any(|a| a == "--check") {
        for (k, ok, msg) in sim::checks(&sim::cal_default()) {
            println!("CAL ({k}) {}: {msg}", if ok { "PASS" } else { "FAIL" });
        }
    } else {
        println!("DIFFICULTY.md §3.6: standard-night pressure index, reference crew, N=2 (CAL)\n");
        println!("{}", sim::checkpoint_table(&sim::cal_default()));
    }
}
