"""Linux. Run after cargo build --release --features scheduler-bench --example systems."""
import json
import os
from pathlib import Path
import statistics
import subprocess
import tempfile

from systems import compare

subprocess.run(["cargo", "build", "--release", "--locked", "--features", "scheduler-bench", "--example", "systems"], check=True)
names = ["tree", "heap", "wheel"]
for traffic in ("burst", "paced"):
    rows = {name: [] for name in names}
    with tempfile.TemporaryDirectory(dir="target") as root:
        ref = Path(root) / "reference"
        for trial in range(3):
            for name in names[trial:] + names[:trial]:
                with tempfile.TemporaryDirectory(dir=root) as temp:
                    path = Path(temp) / "run" if ref.exists() else ref
                    raw = subprocess.check_output(
                        ["target/release/examples/systems", path, "single", "1", traffic, "fast"],
                        env={**os.environ, "AGENTIC_SCHEDULER": name},
                    )
                    row = json.loads(raw)
                    row["cpu"] = row.pop("cpu_ticks") / os.sysconf("SC_CLK_TCK")
                    if path != ref:
                        compare(ref, path)
                    rows[name].append(row)
                    print(json.dumps(dict(scheduler=name, **row)), flush=True)
    for name, runs in rows.items():
        summary = {k: statistics.median(r[k] for r in runs)
                   for k in ("cpu", "wall", "growth", "writes", "peak_kib")}
        for key in ("admit_ms", "advance_ms"):
            summary[key] = [statistics.median(r[key][i] for r in runs) for i in range(4)]
        print(json.dumps(dict(median=name, traffic=traffic, **summary)), flush=True)
