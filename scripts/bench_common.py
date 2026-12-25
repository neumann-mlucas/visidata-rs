"""What the bench scripts share: peak memory of a run, the idle check, and the machine's name."""

import os
import subprocess
import time
from collections.abc import Callable
from typing import IO

# Idle machine: CPU use over IDLE_SECS below MAX_CPU, and MIN_FREE_GIB available.
IDLE_SECS = 3.0
MAX_CPU = 0.10
MIN_FREE_GIB = 4.0


def run_peak(
    cmd: list[str],
    stdout: IO[bytes] | int | None = subprocess.DEVNULL,
    stderr: IO[bytes] | int | None = None,
    tick: Callable[[int], None] | None = None,
) -> tuple[int, float]:
    """Run `cmd`; return its exit status and its peak memory in MiB.

    wait4 gives the peak and must reap the child itself. So `stdout` and `stderr`
    are files, not pipes: a full pipe blocks the child before it exits.
    `tick(pid)` runs in a loop until the child exits, and must sleep.
    Linux counts the parent's memory at the fork in the peak, so a caller must
    stay small.
    """
    child = subprocess.Popen(cmd, stdout=stdout, stderr=stderr)
    while True:
        pid, status, usage = os.wait4(child.pid, os.WNOHANG if tick else 0)
        if pid:
            # ru_maxrss is KB on Linux
            return os.waitstatus_to_exitcode(status), usage.ru_maxrss / 1024
        tick(child.pid)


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
