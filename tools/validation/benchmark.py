"""Time complete CLI processes. Each emits one JSON report, without field files."""

import argparse
import json
import math
import os
from pathlib import Path
import platform
import statistics
import subprocess
import sys
import time


ROOT = Path(__file__).resolve().parents[2]
CLI = ROOT / "target/release" / ("rattle.exe" if os.name == "nt" else "rattle")
CASES = {
    "bar": "bar.json",
    "block": "axial-1m.json",
    "cantilever": "cantilever-1m.json",
    "plate": "plate.json",
    "bracket": "bracket/bracket.json",
    "plate-fine": "plate-fine.json",
    "bracket-fine": "bracket/bracket-fine.json",
}


def measure(cli, case):
    source = ROOT / "examples" / CASES[case]
    study = json.loads(source.read_text(encoding="utf-8"))
    load = study["loads"][0]["total_n"]
    start = time.perf_counter()
    result = subprocess.run([cli, "solve", source], capture_output=True)
    elapsed = time.perf_counter() - start
    if result.returncode:
        raise SystemExit(result.stderr.decode(errors="replace"))
    data = json.loads(result.stdout)
    mesh, summary = data["mesh"], data["summary"]
    if not 0 <= summary["relative_residual"] <= study["solver"]["relative_tolerance"]:
        raise ValueError(f"{case} missed the requested residual")
    expected = [-x for x in load]
    if not math.dist(summary["reaction_n"], expected) <= 1e-5 * math.hypot(*load):
        raise ValueError(f"{case} failed force balance")
    span = max(b - a for a, b in zip(mesh["min_mm"], mesh["max_mm"]))
    if not math.hypot(*summary["imbalance_moment_n_mm"]) <= 1e-5 * math.hypot(*load) * span:
        raise ValueError(f"{case} failed moment balance")
    if case == "block" and (mesh["nodes"], mesh["elements"]) != (1_000_000, 5_821_794):
        raise ValueError("Unexpected block mesh")
    if case in ("block", "bar"):
        for field, value in (("max_displacement_mm", 0.005), ("max_von_mises_mpa", 10.0)):
            if not math.isclose(summary[field], value, rel_tol=1e-5):
                raise ValueError(f"{case} disagrees with the analytical {field}")
    sample = {
        "wall_s": elapsed,
        "mesh_s": mesh["mesh_seconds"],
        "solve_s": data["solve_wall_seconds"],
        "nodes": mesh["nodes"],
        "elements": mesh["elements"],
        "backend": summary["backend"],
        "iterations": summary["iterations"],
        "relative_residual": summary["relative_residual"],
        "max_displacement_mm": summary["max_displacement_mm"],
        "max_von_mises_mpa": summary["max_von_mises_mpa"],
        "strain_energy_n_mm": summary["strain_energy_n_mm"],
        "reaction_n": summary["reaction_n"],
        "warnings": list(dict.fromkeys(mesh["warnings"] + summary["warnings"])),
    }
    if case == "cantilever":
        if (mesh["nodes"], mesh["elements"]) != (1_000_000, 5_694_624):
            raise ValueError("Unexpected cantilever mesh")
        # With one uniform end load, 2U = Fz times the area-mean tip displacement.
        mean_uz = 2 * summary["strain_energy_n_mm"] / load[2]
        length, width, height = study["geometry"]["size_mm"]
        inertia = width * height**3 / 12
        estimate = load[2] * length**3 / (3 * study["material"]["young_mpa"] * inertia)
        discrepancy = abs(mean_uz - estimate) / abs(estimate)
        if not discrepancy <= 0.02:
            raise ValueError(
                f"Mean tip Z displacement {mean_uz} mm is outside 2% of the "
                f"Euler–Bernoulli estimate {estimate} mm"
            )
        sample.update(
            tip_mean_uz_mm=mean_uz,
            euler_bernoulli_uz_mm=estimate,
            relative_discrepancy=discrepancy,
        )
    return sample


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=Path, default=CLI)
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--cases", choices=CASES, nargs="+", default=["bar", "block"])
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("--runs must be positive")
    if len(set(args.cases)) != len(args.cases):
        parser.error("Choose each case once and use --runs for repetitions")
    cli = args.cli.resolve(strict=True)
    report = {
        "os": platform.system(),
        "machine": platform.machine(),
        "logical_cpus": os.cpu_count(),
        "rayon_num_threads": os.getenv("RAYON_NUM_THREADS"),
        "cases": {},
    }
    for case in args.cases:
        samples = []
        for i in range(args.runs):
            sample = measure(cli, case)
            samples.append(sample)
            print(f"{case} {i + 1}/{args.runs}  {sample['wall_s']:.4f} s", file=sys.stderr)
        report["cases"][case] = {
            "study": CASES[case],
            "median": {
                key: statistics.median(sample[key] for sample in samples)
                for key in ("mesh_s", "solve_s", "wall_s")
            },
            "samples": samples,
        }
    print(json.dumps(report, indent=2, allow_nan=False))


if __name__ == "__main__":
    main()
