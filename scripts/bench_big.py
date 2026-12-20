"""Run the big-file gate steps (S-83) and print the S-82 results table.

Usage: bench_big.py EXE CSV

EXE is the `big` bench binary. The script runs each step twice, each run in
its own process, and keeps the faster run. While a run goes, it samples the
process's memory from /proc every SAMPLE_SECS (S-88): the heap (RssAnon), the
file-backed pages (RssFile, the memory-mapped CSV among them) and their sum
(VmRSS). G4 uses the heap peak. The total peak comes from wait4, so a heap
peak shorter than a sample still shows there. The script writes the timeline
of each step's faster run to runs/<date>-<commit>/<step>.csv next to CSV. It
prints a header line and a Markdown table, and exits 1 if a step or a gate
item fails. It refuses to start on a busy machine (see
`busy`), because other load moves the numbers.

The limits are the ones set in S-82 on 2026-12-19. A limit changes only
through a dated entry in S-82 (Goals item 3).
"""

import datetime
import os
import subprocess
import sys
import tempfile
import time
from dataclasses import dataclass

# (step, gate item, limit in seconds)
STEPS = [
    ("first_screen", "G1", 1.0),
    ("load", "G2", 20.0),
    ("freq", "G3", 2.0),
    ("sort", "G3", 2.0),
    ("pivot", "G3", 2.0),
    ("melt", "G3", 2.0),
    ("search", "G3", 2.0),
    ("search_all", "G3", 10.0),
]
RUNS = 2
# G4: the heap peak of each step stays under this many times the file size.
PEAK_FACTOR = 2.0
PROFILE = "bench (release, lto = false, codegen-units = 16)"
# Idle machine: CPU use over IDLE_SECS below MAX_CPU, and MIN_FREE_GIB available.
IDLE_SECS = 3.0
MAX_CPU = 0.10
MIN_FREE_GIB = 4.0
SAMPLE_SECS = 0.02
STATUS_FIELDS = ("VmRSS", "RssAnon", "RssFile")


@dataclass
class Run:
    secs: float | None  # None: the step failed
    peak_mb: float  # VmRSS peak from wait4: heap plus file-backed pages
    heap_mb: float  # highest RssAnon sample
    error: str
    timeline: list[tuple[int, int, int, int]]  # ms, VmRSS, RssAnon, RssFile in MiB


def sample(pid: int) -> tuple[int, int, int] | None:
    """VmRSS, RssAnon and RssFile of `pid` in MiB, or None once it is gone."""
    try:
        with open(f"/proc/{pid}/status") as f:
            fields = dict(line.split(":", 1) for line in f)
        return tuple(int(fields[k].split()[0]) // 1024 for k in STATUS_FIELDS)
    except (OSError, KeyError, ValueError):  # a zombie has no Rss lines
        return None


def run(exe: str, step: str, csv: str) -> Run:
    """Run one step in its own process."""
    # Files, not pipes: wait4 must reap the child to return its rusage, and a
    # full pipe would block the child before it exits.
    with tempfile.TemporaryFile() as out, tempfile.TemporaryFile() as err:
        start = time.monotonic()
        child = subprocess.Popen([exe, step, csv], stdout=out, stderr=err)
        timeline = []
        while True:
            pid, status, usage = os.wait4(child.pid, os.WNOHANG)
            if pid:
                break
            if mem := sample(child.pid):
                timeline.append((int((time.monotonic() - start) * 1000), *mem))
            time.sleep(SAMPLE_SECS)
        out.seek(0)
        err.seek(0)
        lines = out.read().decode().split()
        # A panic ends with a `note:` line on backtraces; the message is above it.
        errors = [e for e in err.read().decode().strip().splitlines() if not e.startswith("note:")]
    code = os.waitstatus_to_exitcode(status)
    peak = usage.ru_maxrss / 1024  # ru_maxrss is KB on Linux
    heap = max((t[2] for t in timeline), default=0)
    if code != 0 or not lines:
        return Run(None, peak, heap, errors[-1] if errors else f"exit {code}", timeline)
    return Run(int(lines[-1]) / 1000, peak, heap, "", timeline)


def write_timeline(folder: str, step: str, r: Run) -> None:
    os.makedirs(folder, exist_ok=True)
    with open(os.path.join(folder, f"{step}.csv"), "w") as f:
        f.write("ms,vm_rss,rss_anon,rss_file\n")
        f.writelines(",".join(map(str, t)) + "\n" for t in r.timeline)


def best(exe: str, step: str, csv: str) -> Run:
    """The faster of RUNS runs; a failed run is the result."""
    runs = []
    for _ in range(RUNS):
        r = run(exe, step, csv)
        if r.secs is None:
            return r
        runs.append(r)
    return min(runs, key=lambda r: r.secs)


def cpu_times() -> tuple[int, int]:
    """Busy and total jiffies of all CPUs, from /proc/stat."""
    with open("/proc/stat") as f:
        user, nice, system, idle, iowait, *rest = map(int, f.readline().split()[1:])
    total = user + nice + system + idle + iowait + sum(rest)
    return total - idle - iowait, total


def free_gib() -> float:
    with open("/proc/meminfo") as f:
        for line in f:
            if line.startswith("MemAvailable:"):
                return int(line.split()[1]) / 2**20  # kB
    return 0.0


def busy() -> str | None:
    """Why the machine is not idle, or None. Measures CPU use now, not the load
    average, which still shows the bench build for minutes."""
    busy0, total0 = cpu_times()
    time.sleep(IDLE_SECS)
    busy1, total1 = cpu_times()
    cpu = (busy1 - busy0) / max(total1 - total0, 1)
    if cpu > MAX_CPU:
        return f"CPU {cpu:.0%} busy over {IDLE_SECS:.0f} s (max {MAX_CPU:.0%})"
    if (free := free_gib()) < MIN_FREE_GIB:
        return f"{free:.1f} GiB memory available (min {MIN_FREE_GIB:.0f} GiB)"
    return None


def sh(*cmd: str) -> str:
    try:
        return subprocess.run(cmd, check=True, capture_output=True, text=True).stdout.strip()
    except (OSError, subprocess.CalledProcessError):
        return "unknown"


def cpu() -> str:
    for line in sh("lscpu").splitlines():
        if line.startswith("Model name:"):
            return line.split(":", 1)[1].strip()
    return "unknown"


def ram_gb() -> float:
    return os.sysconf("SC_PAGE_SIZE") * os.sysconf("SC_PHYS_PAGES") / 2**30


def main() -> int:
    exe, csv = sys.argv[1], sys.argv[2]
    if why := busy():
        print(f"bench-big: machine not idle: {why}. Stop other work and rerun.", file=sys.stderr)
        return 1
    size_mb = os.path.getsize(csv) / 2**20
    limit_mb = PEAK_FACTOR * size_mb
    commit = sh("git", "describe", "--always", "--dirty")
    folder = os.path.join(os.path.dirname(os.path.abspath(csv)), "runs", f"{datetime.date.today()}-{commit}")
    print(
        f"{datetime.date.today()}, commit {commit}, {cpu()}, "
        f"{ram_gb():.0f} GiB RAM, {size_mb:.0f} MiB CSV, profile {PROFILE}"
    )
    print()
    print("| Gate | Step | Time | Limit | Heap peak | Total peak | Result |")
    print("|---|---|---|---|---|---|---|")
    failed = 0
    heaps = []
    for step, gate, limit in STEPS:
        r = best(exe, step, csv)
        write_timeline(folder, step, r)
        heaps.append((r.heap_mb, step))
        mem = f"{r.heap_mb:.0f} MiB | {r.peak_mb:.0f} MiB"
        if r.secs is None:
            failed += 1
            print(f"| {gate} | {step} | – | {limit:.0f} s | {mem} | fail: {r.error} |", flush=True)
            continue
        ok = r.secs < limit
        failed += not ok
        result = "pass" if ok else "fail"
        print(f"| {gate} | {step} | {r.secs:.2f} s | {limit:.0f} s | {mem} | {result} |", flush=True)
    heap, step = max(heaps)
    ok = heap < limit_mb
    failed += not ok
    result = "pass" if ok else "fail"
    print(f"| G4 | highest heap peak ({step}) | – | {limit_mb:.0f} MiB | {heap:.0f} MiB | – | {result} |")
    print(f"\nTimelines: {folder}")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
