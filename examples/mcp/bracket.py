# /// script
# requires-python = ">=3.11"
# dependencies = ["mcp==2.4.1"]
# ///
"""Select metal around three holes, solve the bracket and inspect a cut through its web."""

import argparse
import asyncio
import json
import math
import shutil
import tempfile
from pathlib import Path

from mcp import Client, StdioServerParameters


async def analyze(client: Client) -> dict:
    async def call(name, **args):
        reply = await client.call_tool(name, args)
        if reply.is_error:
            raise RuntimeError(reply.structured_content["error"])
        return reply.structured_content

    study = await call(
        "study_open",
        geometry={"kind": "step", "path": "bracket.step"},
        material="Aluminium 6061-T6",
        mesh={"size_mm": 2.5, "min_size_mm": 1.25, "curvature_samples": 30},
        expect_faces=[{"point_mm": [0, -15, 74], "expect_count": 0}],  # Open bore.
    )
    ref = {"study_id": study["study_id"], "expected_revision": study["revision"]}

    async def pick(point, normal):
        hit = await call("faces", **ref, point_mm=point, normal=normal, expect_count=1)
        return hit["rows"][0]["id"]

    left = await pick([-52, 6, 10], [0, 0, 1])
    right = await pick([40, 6, 10], [0, 0, 1])
    ring = await pick([-17, -15, 74], [0, -1, 0])
    if len({left, right, ring}) != 3:
        raise ValueError("Check that the two bolt seats and thrust ring are distinct.")

    setup = {
        "constraints": [{"face": seat, "lock": [True] * 3} for seat in (left, right)],
        "loads": [{"kind": "force", "face": ring, "total_n": [0, 1000, 0]}],
        "solver": {"relative_tolerance": 1e-8, "max_iterations": 5000},
    }
    preview = await call("study_edit", **ref, **setup, dry_run=True)
    if not preview["ready"] or math.dist(preview["applied_n"], [0, 1000, 0]) > 1e-6:
        raise ValueError(f"Check setup and units: {preview}")
    model = await call("study_edit", **ref, **setup)
    ref["expected_revision"] = model["revision"]
    started = await call("solve", **ref, request_key="bracket-1")
    job = {"job_id": started["job_id"]}
    status = await call("job", **job, wait_ms=1000, trace=True)
    while status["state"] == "running":
        status = await call("job", **job, wait_ms=1000, trace=True)
    if status["state"] != "succeeded":
        raise RuntimeError(status["state"])
    summary = status["summary"]
    reaction = await call("probe", **job, field="reaction_n")
    if math.dist(reaction["resultant_n"], [0, -1000, 0]) > 1e-3:
        raise ValueError(f"Check force equilibrium: {reaction}")

    thrust = await call("probe", **job, field="uy_mm", face=ring, include_means=True)
    # This uniform +Y thrust is the only load, so twice the strain energy is F times mean uy.
    uy = 2 * summary["strain_energy_n_mm"] / setup["loads"][0]["total_n"][1]
    if not math.isclose(thrust["mean_displacement_mm"][1], uy, rel_tol=1e-10):
        raise ValueError(f"Check ring motion against {uy} mm from load work.")

    cut = await call("section", **job, axis="z", at_mm=32)
    peak = await call("results", **job, table="elements", ids=[cut["max"]["element_id"]])
    await call("write", **ref, format="study_json", path="loaded.json")
    await call("study_close", **ref)
    return {
        "fixed_faces": [left, right],
        "loaded_face": ring,
        "ring_area_mm2": thrust["area_mm2"],
        "ring_mean_displacement_mm": thrust["mean_displacement_mm"],
        "ring_mean_von_mises_mpa": thrust["mean_von_mises_mpa"],
        "support_n": reaction["resultant_n"],
        "max_displacement_mm": summary["max_displacement_mm"],
        "max_von_mises_mpa": summary["max_von_mises_mpa"],
        "final_sample": status["trace"][-1],
        "section": cut,
        "section_peak_element": peak["rows"][0],
        "mesh_warnings": study["warnings"],
        "solution_warnings": summary["warnings"],
    }


async def run(binary: Path, root: Path):
    source = Path(__file__).resolve().parents[1] / "bracket" / "bracket.step"
    shutil.copyfile(source, root / "bracket.step")
    server = StdioServerParameters(command=str(binary.resolve()), args=["--root", str(root)])
    async with Client(server, read_timeout_seconds=60) as client:
        async with asyncio.timeout(120):
            print(json.dumps(await analyze(client), indent=2))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--output", type=Path, help="new directory for the STEP file and study")
    args = parser.parse_args()
    if args.output:
        root = args.output.resolve()
        root.mkdir()  # Never reuse a directory that may contain another study.
        asyncio.run(run(args.binary, root))
    else:
        with tempfile.TemporaryDirectory() as temp:
            asyncio.run(run(args.binary, Path(temp).resolve()))


if __name__ == "__main__":
    main()
