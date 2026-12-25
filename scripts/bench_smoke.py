"""Run every criterion bench once, each in its own process, and check its peak memory.

Usage: bench_smoke.py MAX_MB EXE...

Each EXE is a criterion bench binary. The script lists its benches, then
runs each one with `--test --exact`, so a bench runs once without timings.
It exits 1 if a bench fails or if its peak passes MAX_MB.
"""

import subprocess
import sys

from bench_common import run_peak


def benches(exe: str) -> list[str]:
    out = subprocess.run([exe, "--bench", "--list"], check=True, capture_output=True, text=True)
    return [line.removesuffix(": benchmark") for line in out.stdout.splitlines() if line.endswith(": benchmark")]


def main() -> int:
    max_mb, exes = float(sys.argv[1]), sys.argv[2:]
    failed, ran = [], 0
    for exe in exes:
        for name in benches(exe):
            ran += 1
            code, peak = run_peak([exe, "--bench", "--test", "--exact", name])
            ok = code == 0 and peak <= max_mb
            print(f"{'ok  ' if ok else 'FAIL'} {name:40} {peak:8.0f} MB  exit {code}", flush=True)
            if not ok:
                failed.append(name)
    if not ran:
        print("bench-smoke: no benches found")
        return 1
    if failed:
        print(f"bench-smoke: {len(failed)} failed (exit or peak over {max_mb:.0f} MB): {' '.join(failed)}")
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
