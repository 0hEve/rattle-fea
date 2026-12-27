# /// script
# requires-python = ">=3.11"
# dependencies = ["mcp==2.4.1"]
# ///
"""Exercise real image blocks in both SDK modes. With --million, time five calls per view."""

import argparse
import asyncio
import base64
import json
import statistics
import struct
import time
from pathlib import Path

from mcp import Client, StdioServerParameters


async def check(client: Client, million: bool):
    async def call(tool, **args):
        reply = await client.call_tool(tool, args)
        if reply.is_error:
            raise RuntimeError(reply.structured_content["error"])
        return reply.structured_content

    async def view(**args):
        times = []
        for _ in range(5 if million else 1):
            start = time.perf_counter()
            reply = await client.call_tool("view", args)
            times.append(round(1000 * (time.perf_counter() - start), 2))
            data = reply.structured_content
            assert not reply.is_error, data
            text, image = reply.content
            assert text.type == "text" and len(text.text.encode()) < 1024
            assert json.loads(text.text) == data
            assert image.type == "image" and image.mime_type == "image/png"
            png = base64.b64decode(image.data, validate=True)
            assert png.startswith(b"\x89PNG\r\n\x1a\n") and len(png) <= 512 * 1024
            assert struct.unpack_from(">II", png, 16) == (data["width_px"], data["height_px"])
        print(
            client.protocol_version, data.get("section", data["field"]), len(png), "bytes",
            times, "ms", "median", statistics.median(times),
        )
        return data

    source = {"study_path": "axial-1m.json"} if million else {"preset": "axial_bar"}
    study = await call("study_open", **source, solve=True, request_key="bar-1")
    if million:
        assert study["mesh"]["nodes"] == 1_000_000
    ref = {"study_id": study["study_id"], "expected_revision": study["revision"]}
    job = study
    while job["state"] == "running":
        job = await call("job", job_id=study["job_id"], wait_ms=1000)
    assert job["state"] == "succeeded"
    selected = await view(**ref, face="x+")
    assert selected["face_visible"] and selected["face"] == "x+"
    for field, scale in (("von_mises_mpa", 0), ("displacement_mm", 1000)):
        args = {"job_id": job["job_id"], "field": field}
        data = await view(**args, deformation_scale=scale)
        probe = await call("probe", **args)
        assert data["range"] == [probe["min"]["value"], probe["max"]["value"]]
    plane = {"axis": "x", "at_mm": 50}
    data = await view(job_id=job["job_id"], section=plane)
    section = await call("section", job_id=job["job_id"], **plane)
    assert data["section"] == plane and data["facets"] == section["triangle_count"]
    assert data["range"] == [section[key]["von_mises_mpa"] for key in ("min", "max")]
    await call("study_close", **ref)


async def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--million", action="store_true")
    args = parser.parse_args()
    root = Path(__file__).resolve().parents[3] / "examples"
    server = StdioServerParameters(command=str(args.binary.resolve()), args=["--root", str(root)])
    for mode in ("auto", "legacy"):
        async with Client(server, mode=mode, read_timeout_seconds=60) as client:
            async with asyncio.timeout(180):
                await check(client, args.million)


if __name__ == "__main__":
    asyncio.run(main())
