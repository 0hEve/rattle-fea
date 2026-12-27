# /// script
# requires-python = ">=3.11"
# dependencies = ["mcp==2.4.1"]
# ///
"""Run with uv run examples/mcp/axial.py target/release/rattle-mcp."""

import argparse
import asyncio
import json
from math import isclose
from pathlib import Path
from tempfile import TemporaryDirectory

from mcp import Client, StdioServerParameters


async def study(client: Client) -> None:
    async def call(tool: str, **arguments):
        reply = await client.call_tool(tool, arguments)
        if reply.is_error:
            raise RuntimeError(reply.structured_content["error"])
        return reply.structured_content

    # For this bar with Poisson ratio zero, F/A = 10 MPa and FL/EA = 0.005 mm.
    run = await call("study_open", preset="axial_bar", solve=True, request_key="bar-1")
    while run["state"] == "running":
        run = await call("job", job_id=run["job_id"], wait_ms=500)
    if run["state"] != "succeeded":
        raise RuntimeError(run)
    job = run["job_id"]
    tip = await call("probe", job_id=job, field="ux_mm", face="x+")
    stress = await call("probe", job_id=job, field="xx_mpa")
    support = await call("probe", job_id=job, field="rx_n", face="x-")
    measured = {
        "tip_ux_mm": tip["max"]["value"],
        "stress_xx_mpa": stress["max"]["value"],
        "support_x_n": support["resultant_n"][0],
    }
    for value, expected in zip(measured.values(), (0.005, 10.0, -1000.0), strict=True):
        if not isclose(value, expected, rel_tol=1e-6):
            raise ValueError(f"Expected {expected}, got {value}")
    print(json.dumps({"protocol": client.protocol_version, **measured}, indent=2))


async def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--mode", choices=("auto", "legacy", "2026-07-28"), default="auto")
    args = parser.parse_args()
    with TemporaryDirectory() as root:
        server = StdioServerParameters(command=str(args.binary.resolve()), args=["--root", root])
        async with Client(server, mode=args.mode, read_timeout_seconds=20) as client:
            async with asyncio.timeout(30):
                await study(client)


if __name__ == "__main__":
    asyncio.run(main())
