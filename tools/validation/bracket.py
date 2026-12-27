# /// script
# requires-python = ">=3.11"
# dependencies = ["mcp==2.4.1"]
# ///
"""Measure mesh sensitivity of the 1 kN STEP bracket through the stdio MCP server."""

import argparse
import asyncio
import json
import math
import os
import sys
import time
from pathlib import Path

from mcp import Client, StdioServerParameters


BRACKET = Path(__file__).resolve().parents[2] / "examples" / "bracket"
THRUST = [0, 1000, 0]
# Point on metal, centre of the hole, outward normal, nominal area (mm²).
RINGS = [
    ([-52, 6, 10], [-46, 0, 10], [0, 0, 1], 285.10),
    ([40, 6, 10], [46, 0, 10], [0, 0, 1], 285.10),
    ([-17, -15, 74], [0, -15, 74], [0, -1, 0], 854.51),
]
HOLES = [{"point_mm": center, "expect_count": 0} for _, center, _, _ in RINGS]
SUMMARY_FIELDS = (
    "nodes", "elements", "backend", "solve_seconds", "iterations", "relative_residual",
    "relative_tolerance", "applied_n", "reaction_n", "imbalance_moment_n_mm",
    "strain_energy_n_mm", "max_displacement_mm", "max_displacement_position_mm",
    "max_von_mises_mpa", "max_von_mises_element", "max_von_mises_centroid_mm",
    "max_von_mises_restrained_vertices", "warnings", "warning_count", "warnings_truncated",
)


def mesh(size, samples):
    return {"size_mm": size, "min_size_mm": size / 2, "curvature_samples": samples}


FINE = mesh(0.66, 109)


async def check_setup(call, ref):
    study = await call("study_inspect", **ref)
    stats = study["mesh"]
    if not (
        study["geometry"] == {"kind": "step", "path": "bracket.step"}
        and study["face_count"] == 38
        and study["material"]["name"] == "Aluminium 6061-T6"
        and math.dist(stats["min_mm"], [-67, -21, 0]) < 0.05
        and math.dist(stats["max_mm"], [67, 21, 97]) < 0.05
        and math.isclose(stats["volume_mm3"], 122463, rel_tol=0.002)
    ):
        raise ValueError(f"Unexpected bracket geometry, units or material: {study}")

    ids = []
    for point, center, normal, area in RINGS:
        hit = await call(
            "faces", **ref, point_mm=point, center_mm=center, tolerance_mm=0.01,
            normal=normal, min_area_mm2=0.98 * area, max_area_mm2=1.02 * area, expect_count=1,
        )
        ids.append(hit["rows"][0]["id"])
    if not (
        study["ready"] and len(set(ids)) == 3
        and study["constraints"] == [{"face": seat, "lock": [True] * 3} for seat in ids[:2]]
        and study["loads"] == [{"kind": "force", "face": ids[2], "total_n": THRUST}]
        and math.dist(study["applied_n"], THRUST) <= 1e-6
    ):
        raise ValueError(f"Check bolt seats, thrust ring and +Y force: {study}")
    return study


async def measure(call, ref, study):
    status = await call("solve", **ref, request_key=f"bracket-{study['revision']}")
    job = {"job_id": status["job_id"]}
    while status["state"] == "running":
        status = await call("job", **job, wait_ms=1000)
    if status["state"] != "succeeded":
        raise RuntimeError(status)
    summary = status["summary"]
    tolerance = study["solver"]["relative_tolerance"]
    if not (
        summary["relative_tolerance"] == tolerance
        and 0 <= summary["relative_residual"] <= tolerance <= 1e-8
    ):
        raise ValueError(f"Missed the requested solver tolerance: {summary}")
    if not (
        math.dist(summary["applied_n"], THRUST) <= 1e-6
        and math.dist(summary["reaction_n"], [0, -1000, 0]) <= 1e-3
        and math.hypot(*summary["imbalance_moment_n_mm"]) <= 1
    ):
        raise ValueError(f"Check force and moment balance: {summary}")

    ring = study["loads"][0]["face"]
    probe = await call("probe", **job, field="uy_mm", face=ring, include_means=True)
    uy = probe["mean_displacement_mm"][1]
    energy = summary["strain_energy_n_mm"]
    if not (uy > 0 and math.isclose(THRUST[1] * uy, 2 * energy, rel_tol=1e-8)):
        raise ValueError("Ring motion disagrees with strain energy")
    cut = await call("section", **job, axis="z", at_mm=32)
    # At the window centre the 51 mm web is 14 mm thick with a 34 mm opening.
    if not (
        cut["axis"] == "z" and cut["at_mm"] == 32
        and math.isclose(cut["area_mm2"], (51 - 34) * 14, rel_tol=0.02)
        and cut["mean_von_mises_mpa"] > 0
    ):
        raise ValueError(f"Unexpected Z = 32 mm web section: {cut}")
    return {
        "mesh": study["mesh_settings"],
        "min_edge_mm": study["mesh"]["min_edge_mm"],
        "max_edge_mm": study["mesh"]["max_edge_mm"],
        **{key: summary[key] for key in SUMMARY_FIELDS},
        "ring_area_mm2": probe["area_mm2"],
        "ring_mean_uy_mm": uy,
        "section_z_mm": cut["at_mm"],
        "section_area_mm2": cut["area_mm2"],
        "section_mean_von_mises_mpa": cut["mean_von_mises_mpa"],
    }


async def compare(client: Client, fine: bool):
    rows, rejected = [], []

    async def call(tool, **args):
        reply = await client.call_tool(tool, args)
        if reply.is_error:
            error = reply.structured_content["error"]
            # Only a measured node overflow permits one coarser retry on the same revision.
            if (
                tool == "study_edit" and args["mesh"] == FINE
                and error["code"] == "mesh_error" and error.get("stage") in ("surface", "volume")
                and error["observed_nodes"] > error["max_nodes"]
            ):
                rejected.append({"mesh": FINE, "error": error})
                print(f"{error['message']} Retrying at 0.72 mm.", file=sys.stderr)
                args["mesh"] = mesh(0.72, 100)
                return await call(tool, **args)
            raise RuntimeError(error)
        return reply.structured_content

    async def record(start):
        study = await check_setup(call, ref)
        if rows and not (
            study["mesh"]["nodes"] > rows[-1]["nodes"]
            and study["mesh_settings"]["size_mm"] < rows[-1]["mesh"]["size_mm"]
        ):
            raise ValueError("Expected a finer mesh")
        setup_seconds = time.perf_counter() - start
        row = await measure(call, ref, study)
        row["mesh_and_setup_seconds"] = setup_seconds
        row["wall_seconds"] = time.perf_counter() - start
        row["relative_change"] = None
        if rows:
            previous = rows[-1]
            row["relative_change"] = {
                key: (row[key] - previous[key]) / row[key]
                for key in ("ring_mean_uy_mm", "section_mean_von_mises_mpa")
            }
        rows.append(row)
        return {key: study[key] for key in ("constraints", "loads")}

    start = time.perf_counter()
    model = await call("study_open", study_path="bracket.json", expect_faces=HOLES)
    ref = {"study_id": model["study_id"], "expected_revision": model["revision"]}
    try:
        setup = await record(start)
        levels = [mesh(1.5, 48), mesh(1.2, 60)]
        if fine:
            levels.append(FINE)
        for settings in levels:
            start = time.perf_counter()
            model = await call("study_edit", **ref, **setup, mesh=settings, expect_faces=HOLES)
            ref["expected_revision"] = model["revision"]
            await record(start)
        return {
            "protocol": client.protocol_version, "material": model["material"], **setup,
            "rejected": rejected, "meshes": rows,
        }
    finally:
        await call("study_close", **ref)


async def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--fine", action="store_true", help="add a mesh near one million nodes")
    args = parser.parse_args()
    names = ("RATTLE_GMSH", "XDG_DATA_HOME", "LOCALAPPDATA", "RAYON_NUM_THREADS")
    server = StdioServerParameters(
        command=str(args.binary.resolve(strict=True)), args=["--root", str(BRACKET)],
        env={key: os.environ[key] for key in names if key in os.environ},
    )
    async with Client(server, read_timeout_seconds=180) as client:
        async with asyncio.timeout(600):
            print(json.dumps(await compare(client, args.fine), indent=2, allow_nan=False))


if __name__ == "__main__":
    asyncio.run(main())
