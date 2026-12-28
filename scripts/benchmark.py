#!/usr/bin/env python3
"""Reproducible, synthetic line-search benchmark. Uses only Python's stdlib."""
import argparse
import json
import pathlib
import subprocess
import tempfile
import time

parser = argparse.ArgumentParser()
parser.add_argument("binary", type=pathlib.Path, help="Path to release bianka executable")
parser.add_argument("--lines", type=int, default=3_000_000)
args = parser.parse_args()
if args.lines < 1:
    parser.error("--lines must be positive")
with tempfile.TemporaryDirectory(prefix="bianka-bench-") as temp:
    root = pathlib.Path(temp)
    source = root / "events.log"
    with source.open("wb") as handle:
        for n in range(1, args.lines + 1):
            event = "IOC_MARKER" if n % 1000 == 0 else "routine"
            handle.write(f"2026-12-01T12:00:00Z seq={n:08d} host=synthetic01 event={event}\n".encode())
    size = source.stat().st_size
    if size > 8 * 1024**3:
        parser.error("dataset is larger than this tool's maximum per-call scan budget")
    params = {"query": "IOC_MARKER", "count_all": True, "max_matches": 5, "max_bytes": min(size + 1, 8 * 1024**3)}
    start = time.perf_counter()
    run = subprocess.run([str(args.binary.resolve()), "tool", "--workspace", str(root), "search_text", "--args", json.dumps(params)], capture_output=True, text=True, check=True)
    elapsed = time.perf_counter() - start
    result = json.loads(run.stdout)
    assert result["coverage_complete"] is True, result
    assert result["lines_seen"] == args.lines, result
    assert result["matching_lines"] == args.lines // 1000, result
    print(json.dumps({"synthetic_lines": args.lines, "bytes": size, "matching_lines": result["matching_lines"], "coverage_complete": result["coverage_complete"], "wall_seconds": round(elapsed, 3), "lines_per_second": round(args.lines / elapsed), "mib_per_second": round(size / (1024**2) / elapsed, 2), "result": "passed"}, indent=2))
