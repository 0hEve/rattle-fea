"""Measure four load-only edits per STEP import with two release MCP servers."""

import argparse
from contextlib import ExitStack
import json
import math
import os
from pathlib import Path
import platform
import shutil
from statistics import median
import subprocess
import sys
import time


ROOT = Path(__file__).resolve().parents[2]
MCP = ROOT / "target/release" / ("rattle-mcp.exe" if os.name == "nt" else "rattle-mcp")
CASES = {"bracket": None, "plate": 0.45, "large-plate": 0.32}
LOADS = [[100, 700, -200], [-125, -600, 80], [500, 0, -300], [-400, 300, -40]]


def call(server, name, **args):
    meta = {
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
    }
    params = {"name": name, "arguments": args, "_meta": meta}
    request = {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params}
    server.stdin.write(json.dumps(request) + "\n")
    server.stdin.flush()
    reply = json.loads(server.stdout.readline())
    if "error" in reply or reply["result"]["isError"]:
        raise RuntimeError(reply)
    return reply["result"]["structuredContent"]


def measure(server, opened, study, revision, vector):
    sid, mesh = opened["study_id"], opened["mesh"]
    load = dict(study["loads"][0], total_n=vector)
    start = time.perf_counter()
    if revision > 1:
        edit = call(server, "study_edit", study_id=sid, expected_revision=revision - 1, loads=[load])
        if edit["revision"] != revision or math.dist(edit["applied_n"], vector) > 1e-6:
            raise ValueError(f"Bad edit at revision {revision}")
    solving = time.perf_counter()
    job = call(server, "solve", study_id=sid, expected_revision=revision, wait_ms=1000)
    while job["state"] == "running":
        job = call(server, "job", job_id=job["job_id"], wait_ms=1000)
    elapsed = time.perf_counter() - start
    if job["state"] != "succeeded" or job["revision"] != revision:
        raise ValueError(job)
    s = job["summary"]
    span = max(b - a for a, b in zip(mesh["min_mm"], mesh["max_mm"]))
    tolerance = 1e-5 * math.hypot(*vector)
    if not (
        0 <= s["relative_residual"] <= study["solver"]["relative_tolerance"]
        and math.dist(s["applied_n"], vector) <= 1e-6
        and math.dist(s["reaction_n"], [-v for v in vector]) <= tolerance
        and math.hypot(*s["imbalance_moment_n_mm"]) <= tolerance * span
    ):
        raise ValueError(f"Residual or balance failed at revision {revision}")
    trace = call(server, "job", job_id=job["job_id"], trace=True)["trace"]
    return {
        "wall_ms": elapsed * 1000,
        "edit_ms": (solving - start) * 1000,
        "solve_ms": s.pop("solve_seconds") * 1000,
        "setup_ms": trace[0]["elapsed_ms"],
    }, s


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--before", type=Path, required=True)
    parser.add_argument("--after", type=Path, default=MCP)
    parser.add_argument("--case", choices=CASES, default="bracket")
    parser.add_argument("--runs", type=int, default=6)
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("--runs must be positive")
    binaries = {
        "before": args.before.resolve(strict=True),
        "after": args.after.resolve(strict=True),
    }
    path = "bracket/bracket.json" if args.case == "bracket" else "plate-fine.json"
    study = json.loads((ROOT / "examples" / path).read_text(encoding="utf-8"))
    # Check the two counterbore seats and thrust ring, or the two plate ends.
    points = [[-52, 6, 10], [40, 6, 10], [-17, -15, 74]]
    options = {}
    if CASES[args.case]:
        points = [[0, 12, 3], [40, 12, 3]]
        options = dict(
            mesh={"size_mm": CASES[args.case]},
            constraints=study["constraints"],
            loads=study["loads"],
        )
    assignments = study["constraints"] + study["loads"]
    options["expect_faces"] = [
        dict(id=item["face"], point_mm=points[i], expect_count=1)
        for i, item in enumerate(assignments)
    ]
    samples = {key: [] for key in binaries}
    reference = {}
    for i in range(args.runs):
        print(f"{args.case} pair {i + 1}/{args.runs}", file=sys.stderr)
        order = list(binaries) if i % 2 == 0 else list(reversed(binaries))
        servers, opened = {}, {}
        with ExitStack() as stack:
            for name in order:
                process = subprocess.Popen(
                    [binaries[name], "--root", ROOT / "examples"],
                    text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                )
                servers[name] = stack.enter_context(process)
                opened[name] = call(process, "study_open", study_path=path, **options)
                samples[name].append({"edits": []})
            for rev, vector in enumerate([study["loads"][0]["total_n"], *LOADS], 1):
                # Solve sequentially. Alternate which server goes first at each load.
                for name in order:
                    timing, result = measure(servers[name], opened[name], study, rev, vector)
                    if result != reference.setdefault(rev, result):
                        raise ValueError(f"Different non-timing summary for {name}, revision {rev}")
                    sample = samples[name][-1]
                    if rev == 1:
                        sample["first_ms"] = timing["wall_ms"]
                    else:
                        sample["edits"].append(timing)
                order.reverse()
            for name, process in servers.items():
                if sys.platform in ("darwin", "linux") and shutil.which("ps"):
                    cmd = ["ps", "-p", str(process.pid), "-o", "rss="]
                    samples[name][-1]["rss_kib"] = int(subprocess.check_output(cmd))
                call(process, "study_close", study_id=opened[name]["study_id"], expected_revision=rev)
        if any(p.returncode for p in servers.values()):
            raise RuntimeError("MCP exited abnormally")

    stats, times = {}, {}
    for key, runs in samples.items():
        edits = [row for run in runs for row in run["edits"]]
        times[key] = [row["wall_ms"] for row in edits]
        stats[key] = {field: median(row[field] for row in edits) for field in edits[0]}
        for field in runs[0].keys() - {"edits"}:
            stats[key][field] = median(run[field] for run in runs)
    report = {
        "case": args.case,
        "os": platform.system(),
        "machine": platform.machine(),
        "rayon_num_threads": os.getenv("RAYON_NUM_THREADS"),
        "faster_edits": sum(a < b for a, b in zip(times["after"], times["before"])),
        "total_edits": len(times["before"]),
        "medians": stats,
        "samples": samples,
        "summaries": reference,
    }
    print(json.dumps(report, indent=2, allow_nan=False))


if __name__ == "__main__":
    main()
