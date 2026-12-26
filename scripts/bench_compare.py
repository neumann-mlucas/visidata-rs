"""Print the criterion medians of a run as a Markdown table, next to those of an earlier run.

Usage: bench_compare.py NEW_DIR [OLD_DIR]

Each DIR holds `<bench>/new/estimates.json` files, as `target/criterion` does.
The two runs may use different CPU models, so the script divides each change
by the median change of all benches. A bench that still changed by FACTOR or
more is marked in the table, and gets a GitHub warning on stderr if it is
slower. The exit status is 0 either way: shared runners are too noisy for a gate.
"""

import json
import sys
from pathlib import Path
from statistics import median

# Shared runners vary by 10 % to 20 %.
FACTOR = 1.5


def medians(root: Path) -> dict[str, float]:
    """The median in ms of each bench under `root`."""
    return {
        str(f.parent.parent.relative_to(root)): json.loads(f.read_text())["median"]["point_estimate"] / 1e6
        for f in root.glob("**/new/estimates.json")
    }


def main() -> int:
    new = medians(Path(sys.argv[1]))
    old = medians(Path(sys.argv[2])) if len(sys.argv) > 2 else {}
    if not new:
        print("bench-compare: no estimates found", file=sys.stderr)
        return 1
    ratios = {name: ms / old[name] for name, ms in new.items() if name in old}
    typical = median(ratios.values()) if ratios else 1.0
    if ratios:
        print(f"Median change of all benches: {typical:.2f}x. The `change` column leaves it out.\n")
    print("| bench | median ms | previous ms | change | |")
    print("|---|---:|---:|---:|---|")
    for name, ms in sorted(new.items()):
        if name not in ratios:
            print(f"| {name} | {ms:.2f} | | | |")
            continue
        ratio = ratios[name] / typical
        mark = "slower" if ratio >= FACTOR else "faster" if ratio <= 1 / FACTOR else ""
        print(f"| {name} | {ms:.2f} | {old[name]:.2f} | {ratio:.2f}x | {mark} |")
        if mark == "slower":
            print(f"::warning title=Slower bench::{name}: {old[name]:.2f} ms -> {ms:.2f} ms", file=sys.stderr)
    if gone := sorted(old.keys() - new.keys()):
        print(f"\nNot in this run: {', '.join(gone)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
