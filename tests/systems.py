"""Compare system schedulers with identical inputs and byte-for-byte event replay."""
import argparse
import json
import os
from pathlib import Path
import sqlite3
import statistics
import subprocess
import tempfile

BINARY = "target/release/examples/systems"


def compare(reference, candidate):
    files = sorted(p.name for p in reference.glob("*.sqlite"))
    assert files == sorted(p.name for p in candidate.glob("*.sqlite"))
    for name in files:
        db = sqlite3.connect(candidate / name)
        try:
            db.execute("PRAGMA temp_store=MEMORY")
            db.execute("ATTACH DATABASE ? AS serial", (str(reference / name),))
            tables = ["events", "pilots", "materials", "clock", "industry", "receipts", "receipt_plans"]
            tables += ["exchanges", "production_jobs"]
            for table in tables:
                # All rows have a unique key. Compare both directions via counts and EXCEPT.
                count, expected = db.execute(
                    f"SELECT (SELECT count(*) FROM main.{table}),"
                    f" (SELECT count(*) FROM serial.{table})"
                ).fetchone()
                assert count == expected, (name, table, count, expected)
                mismatch = db.execute(
                    f"SELECT * FROM main.{table} EXCEPT SELECT * FROM serial.{table} LIMIT 1"
                ).fetchone()
                assert mismatch is None, (name, table, "divergent state or history")
        finally:
            db.close()


def measure(args, layout, traffic):
    rows = []
    workers = [1] if layout == "single" else args.workers
    configs = [(n, "round") for n in workers]
    if args.hub:
        configs = [(4, "round"), (4, "dedicated")]
    binaries = [args.baseline, BINARY] if args.baseline else [BINARY]
    runs = [(n, policy, binary) for n, policy in configs for binary in binaries]
    with tempfile.TemporaryDirectory(dir="target") as root:
        ref = Path(root) / "reference"
        for trial in range(args.repeats):
            for n, policy, binary in runs if trial % 2 == 0 else reversed(runs):
                with tempfile.TemporaryDirectory(dir=root) as temp:
                    path = ref if not rows else Path(temp) / "run"
                    raw = subprocess.check_output(
                        [binary, path, layout, str(n), traffic, args.clock, policy], text=True
                    )
                    result = json.loads(raw)
                    result["binary"] = binary
                    result["cpu"] = result.pop("cpu_ticks") / os.sysconf("SC_CLK_TCK")
                    if args.hub and args.clock == "live":
                        assert result["hub_ms"] and result["neighbor_ms"]
                    if path != ref:
                        compare(ref, path)
                    rows.append(result)
                    print(json.dumps(result), flush=True)
    for n, policy, binary in runs:
        samples = [r for r in rows if r["workers"] == n and r["policy"] == policy
                   and r["binary"] == binary]
        summary = {k: statistics.median(r[k] for r in samples)
                   for k in ("wall", "cpu", "writes", "growth", "peak_kib")}
        for key in ("admit_ms", "advance_ms", "late_ms", "hub_ms", "neighbor_ms"):
            if samples[0][key]:
                summary[key] = [statistics.median(r[key][i] for r in samples) for i in range(4)]
        print(json.dumps(dict(median=len(samples), binary=binary, policy=policy, workers=n, layout=layout,
                              traffic=traffic, clock=args.clock, **summary)), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--clock", choices=["fast", "live"], default="fast")
    parser.add_argument("--layouts", nargs="+", choices=["single", "even", "hot"],
                        default=["single", "even", "hot"])
    parser.add_argument("--traffic", nargs="+", choices=["burst", "paced"],
                        default=["burst", "paced"])
    parser.add_argument("--workers", type=int, nargs="+", default=[1, 2, 4, 8])
    parser.add_argument("--repeats", type=int, default=1)
    parser.add_argument("--hub", action="store_true",
                        help="compare round-robin with a dedicated hub worker (hot layout, four workers)")
    parser.add_argument("--baseline", help="compare against a saved systems executable")
    args = parser.parse_args()
    if args.baseline and Path(args.baseline).resolve() == Path(BINARY).resolve():
        parser.error("baseline must be a separate executable")
    if args.hub:
        args.layouts = ["hot"]
    if (not args.hub and not args.baseline and args.workers[0] != 1) or args.repeats < 1:
        parser.error("start with one worker and run at least once")
    for layout in args.layouts:
        for traffic in args.traffic:
            measure(args, layout, traffic)
