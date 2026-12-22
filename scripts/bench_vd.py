"""Time vdrs against VisiData on the same workflows.

Usage: bench_vd.py VDRS CSV WORKFLOWS [RUNS]

VDRS is a vdrs binary built with the bench profile. CSV is the bench table; the script runs in its
folder and opens it as `bench.csv`. WORKFLOWS holds a pair per workflow: NAME.vd
(a VisiData cmdlog) and NAME.vdrs (a vdrs session) that do the same steps.
Each tool runs `-N -b`, with the script, and saves the top sheet to a CSV.
Two more rows use the screen, each tool in a pty of its own:

- first screen: from the start until the first row shows.
- scroll 20 pages: 20 `Ctrl+F` at once on the loaded table, until the last draw.

hyperfine times RUNS runs of each tool (default 3). One more run per tool
records the peak memory (wait4) and the output. The two outputs must hold the
same rows: `cell` lists the differences in format that do not count.
VisiData runs from `$VDRS_VISIDATA` with the `python3` on PATH.
The script prints a Markdown table and exits 1 if a run fails, the outputs
differ, or the machine is busy.
"""

import csv
import datetime
import fcntl
import json
import multiprocessing
import os
import pty
import re
import select
import signal
import struct
import subprocess
import sys
import tempfile
import termios
import time

from bench_big import busy, cpu, ram_gb, sh


def visidata_tui(*args: str) -> list[str]:
    vd = os.environ["VDRS_VISIDATA"]
    return ["env", f"PYTHONPATH={vd}", "NO_COLOR=1", "python3", "-m", "visidata", "-N",
            *(args or ["bench.csv"])]


def visidata_cmd(script: str, out: str) -> list[str]:
    return visidata_tui("-b", "-p", script, "-o", out)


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


def peak(cmd: list[str]) -> float:
    """Peak memory in MiB of one run. Linux counts the parent's memory at the
    fork in it, so this script must stay small (`compare` has its own process)."""
    # stderr to a file: a pipe read after wait4 blocks a process that fills it
    with tempfile.TemporaryFile() as errf:
        proc = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=errf)
        _, status, usage = os.wait4(proc.pid, 0)
        errf.seek(0)
        err = errf.read().decode(errors="replace")
    if os.waitstatus_to_exitcode(status) != 0:
        raise RuntimeError(f"{cmd[0]} failed: {err.strip()}")
    return usage.ru_maxrss / 1024


# The column whose order is the point of the workflow. Ties may come in any
# order, so the rows compare sorted and this column compares as written.
ORDER = {"sort": "amt", "freq": "count"}


def cell(text: str) -> str:
    """`text` without the format of its writer: VisiData writes `9999.20`,
    `2023-02-27 01:04:19` and 0.00 for the sum of no values, vdrs `9999.2`,
    `2023-02-27T01:04:19.000000` and an empty cell."""
    if text == "":
        return "0.00"
    if text[0].isdigit() or text[0] == "-":
        try:
            return f"{float(text):.2f}"
        except ValueError:
            return text.replace("T", " ").removesuffix(".000000")
    return text


def rows_of(path: str, name: str) -> tuple[list[tuple[str, ...]], list[str]]:
    """The rows of a saved CSV, sorted, and its `ORDER` column as written.
    The columns come in name order; `amt*2` is VisiData's name for `amt2`."""
    with open(path, newline="") as f:
        reader = csv.reader(f)
        head = [c.replace("*", "").lower() for c in next(reader)]
        by_name = sorted(range(len(head)), key=head.__getitem__)
        rows = [tuple(cell(r[i]) for i in by_name) for r in reader]
    cols = [head[i] for i in by_name]
    order = [r[cols.index(ORDER[name])] for r in rows] if name in ORDER else []
    return [tuple(cols), *sorted(rows)], order


def compare(name: str, rs_out: str, vd_out: str) -> tuple[bool, str]:
    """Whether the outputs match, and the text of the Rows cell."""
    (rs, rs_order), (vd, vd_order) = rows_of(rs_out, name), rows_of(vd_out, name)
    if len(rs) != len(vd):
        return False, f"differ: vdrs {len(rs) - 1:,}, VisiData {len(vd) - 1:,}"
    for a, b in zip(rs, vd):
        if a != b:
            return False, f"differ: vdrs {a}, VisiData {b}"
    if rs_order != vd_order:
        return False, f"differ: order of {ORDER[name]}"
    return True, f"{len(rs) - 1:,}"


ESCAPES = re.compile(rb"\x1b(\[[0-9;?>]*[a-zA-Z]|\(B|[=>])")


class Screen:
    """A tool on `bench.csv` in a pty of 200 by 50. `home` holds its state."""

    def __init__(self, cmd: list[str], home: str):
        env = {**os.environ, "TERM": "xterm-256color", "HOME": home,
               "XDG_CONFIG_HOME": home, "XDG_STATE_HOME": home}
        self.start = time.monotonic()
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            fcntl.ioctl(1, termios.TIOCSWINSZ, struct.pack("HHHH", 50, 200, 0, 0))
            os.execvpe(cmd[0], cmd, env)

    def read(self, wait: float) -> bytes:
        """The next output; empty after `wait` seconds of silence."""
        ready, _, _ = select.select([self.fd], [], [], wait)
        try:
            return os.read(self.fd, 1 << 16) if ready else b""
        except OSError as e:  # the tool exited
            raise RuntimeError("the tool stopped") from e

    def wait_for(self, text: bytes) -> float:
        """Seconds from the start until `text` shows."""
        seen = b""
        while text not in seen:
            new = self.read(60)
            if not new:
                raise RuntimeError(f"no {text!r} on the screen")
            seen += new
        return time.monotonic() - self.start

    def settle(self, quiet: float) -> float:
        """The time of the last text before `quiet` seconds without any. An
        idle vdrs still writes escape codes on each tick."""
        last = time.monotonic()
        while (left := last + quiet - time.monotonic()) > 0:
            if ESCAPES.sub(b"", self.read(left)):
                last = time.monotonic()
        return last

    def close(self) -> None:
        os.kill(self.pid, signal.SIGKILL)
        os.waitpid(self.pid, 0)
        os.close(self.fd)


def screen_secs(cmd: list[str], runs: int, home: str) -> tuple[float, float]:
    """Mean seconds to the first screen, and to scroll 20 pages."""
    first = scroll = 0.0
    for _ in range(runs):
        s = Screen(cmd, home)
        try:
            first += s.wait_for(b"name_1")
            s.settle(3)  # the load: its progress redraws often
            start = time.monotonic()
            os.write(s.fd, b"\x06" * 20)
            scroll += s.settle(1) - start
        finally:
            s.close()
    return first / runs, scroll / runs


def main() -> int:
    exe, table, flows = os.path.abspath(sys.argv[1]), sys.argv[2], os.path.abspath(sys.argv[3])
    runs = int(sys.argv[4]) if len(sys.argv) > 4 else 3
    if os.path.basename(table) != "bench.csv":
        print("bench-vd: the workflows open bench.csv; name the table so", file=sys.stderr)
        return 1
    if why := busy():
        print(f"bench-vd: machine not idle: {why}. Stop other work and rerun.", file=sys.stderr)
        return 1
    commit = sh("git", "describe", "--always", "--dirty")
    os.chdir(os.path.dirname(os.path.abspath(table)))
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
    pool = multiprocessing.get_context("spawn").Pool(1, maxtasksperchild=1)
    with pool as own_process, tempfile.TemporaryDirectory() as tmp:
        for name in names:
            rs_out, vd_out = os.path.join(tmp, "rs.csv"), os.path.join(tmp, "vd.csv")
            rs = vdrs_cmd(exe, os.path.join(flows, f"{name}.vdrs"), rs_out)
            vd = visidata_cmd(os.path.join(flows, f"{name}.vd"), vd_out)
            try:
                rs_peak, vd_peak = peak(rs), peak(vd)
                same, rows = own_process.apply(compare, (name, rs_out, vd_out))
                rs_secs, vd_secs = mean_secs(rs, runs, tmp), mean_secs(vd, runs, tmp)
            except (RuntimeError, subprocess.CalledProcessError) as e:
                failed += 1
                print(f"| {name} | – | – | – | – | – | fail: {e} |", flush=True)
                continue
            failed += not same
            print(
                f"| {name} | {rs_secs:.2f} s | {vd_secs:.2f} s | {vd_secs / rs_secs:.1f}x "
                f"| {rs_peak:.0f} MiB | {vd_peak:.0f} MiB | {rows} |",
                flush=True,
            )
        try:
            rs_screen = screen_secs([exe, "-N", "bench.csv"], runs, tmp)
            vd_screen = screen_secs(visidata_tui(), runs, tmp)
            for name, a, b in zip(("first screen", "scroll 20 pages"), rs_screen, vd_screen):
                print(f"| {name} | {a:.2f} s | {b:.2f} s | {b / a:.1f}x | – | – | – |", flush=True)
        except RuntimeError as e:
            failed += 1
            print(f"| screen | – | – | – | – | – | fail: {e} |")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
