# /// script
# requires-python = ">=3.11"
# dependencies = ["mcp==2.4.1"]
# ///
"""Open STEP, find end faces geometrically, apply a 1 kN pull, solve and probe."""

import argparse
import asyncio
import json
from pathlib import Path

from mcp import Client, StdioServerParameters


async def run(client: Client) -> dict:
    async def call(name, **args):
        reply = await client.call_tool(name, args)
        if reply.is_error:
            raise RuntimeError(reply.structured_content["error"])
        return reply.structured_content

    study = await call(
        "study_open",
        geometry={"kind": "step", "path": "plate.step"},
        mesh={"size_mm": 1.65},
        material="Structural steel",
    )
    ref = {"study_id": study["study_id"], "expected_revision": study["revision"]}

    async def end(x, nx):
        match = await call(
            "faces",
            **ref,
            plane={"axis": "x", "at_mm": x},
            normal=[nx, 0, 0],
            min_area_mm2=143.99,
            max_area_mm2=144.01,
            expect_count=1,
        )
        return match["rows"][0]["id"]

    fixed, loaded = await end(0, -1), await end(40, 1)
    model = await call(
        "study_edit",
        **ref,
        constraints=[{"face": fixed, "lock": [True, True, True]}],
        loads=[{"kind": "force", "face": loaded, "total_n": [1000, 0, 0]}],
        solver={"relative_tolerance": 1e-10},
    )
    ref["expected_revision"] = model["revision"]
    if not model["ready"] or abs(model["applied_n"][0] - 1000) > 1e-6:
        raise ValueError(f"Check setup and units: {model}")

    job = await call("solve", **ref, request_key="plate-1", wait_ms=1000)
    while job["state"] == "running":
        job = await call("job", job_id=job["job_id"], wait_ms=1000)
    if job["state"] != "succeeded":
        raise RuntimeError(job["state"])
    summary = job["summary"]
    rx = await call("probe", job_id=job["job_id"], field="reaction_n", face=fixed)
    if abs(rx["resultant_n"][0] + 1000) > 1e-4:
        raise ValueError(f"Check support equilibrium: {rx}")
    peak = await call(
        "results",
        job_id=job["job_id"],
        table="elements",
        ids=[summary["max_von_mises_element"]],
    )
    await call("study_close", **ref)
    return {
        "fixed_face": fixed,
        "loaded_face": loaded,
        "support_n": rx["resultant_n"],
        "max_displacement_mm": summary["max_displacement_mm"],
        "peak_element": peak["rows"][0],
        "relative_residual": summary["relative_residual"],
        "mesh_warnings": study["warnings"],
        "solution_warnings": summary["warnings"],
    }


async def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    root = Path(__file__).resolve().parents[1] / "cad"
    server = StdioServerParameters(command=str(args.binary.resolve()), args=["--root", str(root)])
    async with Client(server, read_timeout_seconds=30) as client:
        async with asyncio.timeout(60):
            print(json.dumps(await run(client), indent=2))


if __name__ == "__main__":
    asyncio.run(main())
