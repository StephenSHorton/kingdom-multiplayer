"""Write the parity fixture for the Rust port of director_sim.py (crates/kmp-director, D3).

Run from the repo root:  python -I tools/sim/dump_fixture.py
Writes crates/kmp-director/tests/fixtures/:
  sim_rows.txt     per-night rows of the CAL config (repr floats, one row per line)
  sim_eref.txt     the fitted E_ref table (index 0..540)
  sim_no_card_eref.txt  the E_ref table while no card power is measured (index 0..540, flat after 80)
  sim_no_card_rows.txt  540-night rows of a crew without Coinfall on that table (nights 1-100, then
                   every 10th and the last island)
  sim_report.md    the full report with the legacy DOC section removed (the Rust binary prints this)
director_sim.py is loaded by file path (python -I leaves the script folder off sys.path).
"""
import contextlib
import importlib.util
import io
import os
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
OUT = os.path.join(ROOT, "crates", "kmp-director", "tests", "fixtures")

spec = importlib.util.spec_from_file_location("director_sim", os.path.join(ROOT, "tools", "sim", "director_sim.py"))
sim = importlib.util.module_from_spec(spec)
spec.loader.exec_module(sim)

FIELDS = ("P", "P_lag", "P_night", "r", "follow", "T0", "T", "W_v", "D", "total", "pi", "peak",
          "bodies", "elites", "overflow", "army", "dfn")


def main():
    os.makedirs(OUT, exist_ok=True)
    table = sim.fit_e_ref()
    e_tab = sim.fit_e_N(table)
    cal = sim.cal_cfg(table, e_tab)
    with open(os.path.join(OUT, "sim_eref.txt"), "w", newline="\n") as f:
        for k, v in enumerate(table):
            f.write(f"{k} {v!r}\n")
    runs = [(t, c, 2) for t in range(6) for c in sim.CREWS]
    runs += [(t, "ref", N) for t in (0, 5) for N in sim.NS if N != 2]
    with open(os.path.join(OUT, "sim_rows.txt"), "w", newline="\n") as f:
        f.write("# tier crew N n night state " + " ".join(FIELDS) + "\n")
        for t, c, N in runs:
            for rw in sim.run_n(cal, t, c, N):
                vals = " ".join(repr(float(rw[k])) for k in FIELDS)
                f.write(f"{t} {c} {N} {rw['n']} {rw['night']} {rw['state']} {vals}\n")
    nc = sim.no_card_cfg()
    with open(os.path.join(OUT, "sim_no_card_eref.txt"), "w", newline="\n") as f:
        for k in range(sim.LONG_NIGHTS + 1):
            f.write(f"{k} {(0.0 if k == 0 else sim.e_ref(nc, k))!r}\n")
    with open(os.path.join(OUT, "sim_no_card_rows.txt"), "w", newline="\n") as f:
        f.write("# tier crew N n night state " + " ".join(FIELDS) + "\n")
        for t, c, N in [(0, "ref", 1), (0, "ref", 2), (5, "ref", 1), (5, "strong", 4)]:
            for rw in sim.run_n(nc, t, c, N, nights=sim.LONG_NIGHTS):
                if rw["n"] <= 100 or rw["n"] % 10 == 0 or rw["n"] > sim.LONG_NIGHTS - sim.ISLAND_LEN:
                    vals = " ".join(repr(float(rw[k])) for k in FIELDS)
                    f.write(f"{t} {c} {N} {rw['n']} {rw['night']} {rw['state']} {vals}\n")
    buf = io.StringIO()
    old = sys.argv
    sys.argv = ["director_sim.py"]
    try:
        with contextlib.redirect_stdout(buf):
            sim.main()
    finally:
        sys.argv = old
    text = buf.getvalue()
    a = text.index("## Generated: DOC (as written)")
    b = text.index("## Generated: CAL (calibrated)")
    with open(os.path.join(OUT, "sim_report.md"), "w", newline="\n", encoding="utf-8") as f:
        f.write(text[:a] + text[b:])


if __name__ == "__main__":
    main()
