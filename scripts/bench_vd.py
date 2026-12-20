"""Time vdrs against VisiData on the same workflows, each in batch mode.

Usage: bench_vd.py VDRS CSV WORKFLOWS [RUNS]

VDRS is a vdrs binary built with the bench profile. CSV is the bench table; the script runs in its
folder and opens it as `bench.csv`. WORKFLOWS holds a pair per workflow: NAME.vd
(a VisiData cmdlog) and NAME.vdrs (a vdrs session) that do the same steps.
Each tool runs `-N -b`, with the script, and saves the top sheet to a CSV.

hyperfine times RUNS runs of each tool (default 3). One more run per tool
records the peak memory (wait4) and the output. The two outputs must have the
same number of rows; column formats differ (VisiData writes `9999.20`, vdrs
`9999.2`). VisiData runs from `$VDRS_VISIDATA` with the `python3` on PATH.
The script prints a Markdown table and exits 1 if a run fails, the row
counts differ, or the machine is busy.
"""

import datetime
import json
import os
import subprocess
import sys
import tempfile

from bench_big import busy, cpu, ram_gb, sh


def visidata_cmd(script: str, out: str) -> list[str]:
    vd = os.environ["VDRS_VISIDATA"]
    return ["env", f"PYTHONPATH={vd}", "NO_COLOR=1", "python3", "-m", "visidata",
            "-N", "-b", "-p", script, "-o", out]


def vdrs_cmd(exe: str, script: str, out: str) -> list[str]:
    return [exe, "-N", "-b", "-S", script, "-o", out]


def mean_secs(cmd: list[str], runs: int, tmp: str) -> float:
    """hyperfine's mean over `runs` runs, after one warmup run."""
    report = os.path.join(tmp, "hyperfine.json")
    subprocess.run(
        ["hyperfine", "-N", "--warmup", "1", "--runs", str(runs), "--style", "none",
         "--output", "null", "--export-json", report, subprocess.list2cmdline(cmd)],
        check=True,
    )
    with open(report) as f:
        result = json.load(f)["results"][0]
    # hyperfine 2 nests the times under `summary`; hyperfine 1 has `mean`
    return result["summary"]["time_wall_clock"]["mean"] if "summary" in result else result["mean"]


def peak_and_rows(cmd: list[str], out: str) -> tuple[float, int]:
    """Peak memory in MiB of one run, and the data rows it wrote to `out`."""
    # stderr to a file: a pipe read after wait4 blocks a process that fills it
    with tempfile.TemporaryFile() as errf:
        proc = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=errf)
        _, status, usage = os.wait4(proc.pid, 0)
        errf.seek(0)
        err = errf.read().decode(errors="replace")
    if os.waitstatus_to_exitcode(status) != 0:
        raise RuntimeError(f"{cmd[0]} failed: {err.strip()}")
    with open(out, "rb") as f:
        rows = sum(1 for _ in f) - 1  # the header
    return usage.ru_maxrss / 1024, rows


def main() -> int:
    exe, csv, flows = os.path.abspath(sys.argv[1]), sys.argv[2], os.path.abspath(sys.argv[3])
    runs = int(sys.argv[4]) if len(sys.argv) > 4 else 3
    if os.path.basename(csv) != "bench.csv":
        print("bench-vd: the workflows open bench.csv; name the table so", file=sys.stderr)
        return 1
    if why := busy():
        print(f"bench-vd: machine not idle: {why}. Stop other work and rerun.", file=sys.stderr)
        return 1
    commit = sh("git", "describe", "--always", "--dirty")
    os.chdir(os.path.dirname(os.path.abspath(csv)))
    rows_in = sum(1 for _ in open("bench.csv", "rb")) - 1
    vd_rev = sh("git", "-C", os.environ["VDRS_VISIDATA"], "rev-parse", "--short", "HEAD")
    print(
        f"{datetime.date.today()}, commit {commit}, "
        f"VisiData {vd_rev}, {cpu()}, {ram_gb():.0f} GiB RAM, {rows_in:,} rows, "
        f"mean of {runs} runs"
    )
    print()
    print("| Workflow | vdrs | VisiData | VisiData / vdrs | vdrs peak | VisiData peak | Rows |")
    print("|---|---|---|---|---|---|---|")
    failed = 0
    names = sorted(f[:-3] for f in os.listdir(flows) if f.endswith(".vd"))
    with tempfile.TemporaryDirectory() as tmp:
        for name in names:
            rs_out, vd_out = os.path.join(tmp, "rs.csv"), os.path.join(tmp, "vd.csv")
            rs = vdrs_cmd(exe, os.path.join(flows, f"{name}.vdrs"), rs_out)
            vd = visidata_cmd(os.path.join(flows, f"{name}.vd"), vd_out)
            try:
                rs_peak, rs_rows = peak_and_rows(rs, rs_out)
                vd_peak, vd_rows = peak_and_rows(vd, vd_out)
                rs_secs, vd_secs = mean_secs(rs, runs, tmp), mean_secs(vd, runs, tmp)
            except (RuntimeError, subprocess.CalledProcessError) as e:
                failed += 1
                print(f"| {name} | – | – | – | – | – | fail: {e} |", flush=True)
                continue
            same = rs_rows == vd_rows
            failed += not same
            rows = f"{rs_rows:,}" if same else f"differ: vdrs {rs_rows:,}, VisiData {vd_rows:,}"
            print(
                f"| {name} | {rs_secs:.2f} s | {vd_secs:.2f} s | {vd_secs / rs_secs:.1f}x "
                f"| {rs_peak:.0f} MiB | {vd_peak:.0f} MiB | {rows} |",
                flush=True,
            )
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
