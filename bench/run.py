"""Benchmark Kite (-O0 / default) against gcc -O0, gcc -O2 and CPython.
Reports the best of N wall-clock runs per program. Usage: python3 bench/run.py [runs]"""
import os, subprocess, sys, time, shutil
HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
KITEC = os.path.join(ROOT, "target", "release", "kitec")
OUT = os.path.join(HERE, "build"); os.makedirs(OUT, exist_ok=True)
RUNS = int(sys.argv[1]) if len(sys.argv) > 1 else 3

def best(cmd):
    ts, out = [], None
    for _ in range(RUNS):
        t = time.perf_counter(); r = subprocess.run(cmd, capture_output=True, text=True, check=True); ts.append(time.perf_counter() - t)
        assert out is None or r.stdout == out; out = r.stdout
    return min(ts), out.strip()

rows = []
for prog in ["fib", "sieve", "queens"]:
    exes = {}
    exes["kite -O0"] = os.path.join(OUT, f"{prog}-kite-O0"); subprocess.run([KITEC, f"{HERE}/{prog}.kite", "-O0", "-o", exes["kite -O0"]], check=True)
    exes["kite"] = os.path.join(OUT, f"{prog}-kite"); subprocess.run([KITEC, f"{HERE}/{prog}.kite", "-o", exes["kite"]], check=True)
    for lvl in ["O0", "O2"]:
        exes[f"gcc -{lvl}"] = os.path.join(OUT, f"{prog}-gcc-{lvl}"); subprocess.run(["cc", f"-{lvl}", f"{HERE}/{prog}.c", "-o", exes[f"gcc -{lvl}"]], check=True)
    res = {k: best([v]) for k, v in exes.items()}
    res["python3"] = best([sys.executable, f"{HERE}/{prog}.py"])
    outs = {v[1] for v in res.values()}
    assert len(outs) == 1, f"{prog}: outputs differ {res}"
    rows.append((prog, {k: v[0] for k, v in res.items()}))

cols = ["kite -O0", "kite", "gcc -O0", "gcc -O2", "python3"]
print("| program | " + " | ".join(cols) + " |")
print("|---|" + "---|" * len(cols))
for prog, r in rows:
    print(f"| {prog} | " + " | ".join(f"{r[c]:.3f}s" for c in cols) + " |")
