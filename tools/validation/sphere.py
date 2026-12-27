# /// script
# requires-python = ">=3.12"
# dependencies = [
#     "mcp==2.4.1", "meshio==5.3.5", "scikit-fem==13.0.0", "numpy==2.5.5", "scipy==1.18.1",
# ]
# ///
"""Cross-check five load revisions of the STEP sphere through the stdio MCP server."""

import argparse
import asyncio
import math
import os
import shutil
import tempfile
from itertools import combinations
from pathlib import Path
from typing import NamedTuple

import meshio
import numpy as np
from mcp import Client, StdioServerParameters
from scipy.spatial import ConvexHull
from skfem import Basis, ElementTetP1, ElementVector, LinearForm, MeshTet, asm, condense, solve
from skfem.helpers import dot, sym_grad
from skfem.models.elasticity import lame_parameters, linear_elasticity, linear_stress


SPHERE = Path(__file__).resolve().parents[2] / "examples" / "sphere"
INNER, OUTER = 10.0, 20.0
BORE_AREA = math.pi * INNER**2 / 2
CUT_AREA = math.pi * (OUTER**2 - INNER**2) / 4
VOLUME = math.pi * (OUTER**3 - INNER**3) / 6
TOLERANCE = 1e-10
# Avoid planes coincident with mesh faces. Two cuts cross the bore, one is beyond it.
CUTS = [(axis, at) for axis in "xyz" for at in (1.35789, 8.9812, 14.0123)]
STEEL = {
    "name": "Reference steel", "young_mpa": 200000, "poisson": 0.3,
    "density_kg_m3": 7850, "yield_mpa": None,
}
CUSTOM = {
    "name": "Custom", "young_mpa": 70000, "poisson": 0.24,
    "density_kg_m3": 2700, "yield_mpa": None,
}


class Case(NamedTuple):
    name: str
    pressure_mpa: float
    force_n: tuple[float, float, float] = (0, 0, 0)
    gravity_m_s2: tuple[float, float, float] = (0, 0, 0)
    material: dict = STEEL

    @property
    def body_force_n_mm3(self):
        return self.material["density_kg_m3"] * 1e-9 * np.array(self.gravity_m_s2)


CASES = (
    Case("pressure", 1),
    Case("mixed", 2.3, (55, -26, 20), (0.33, -98.1, -211)),
    Case("negative", -0.17, (-11, 13, -41), (12.72, -9.81, 10.43)),
    Case("gravity", 0, gravity_m_s2=(0, 0, -9.81)),
    Case("material", 1, (2, 23, -7), (0, 0, -9.81), CUSTOM),
)


def reference_loads(basis, case):
    # Classify whole exterior triangles by their vertices, independently of STEP IDs.
    points = basis.mesh.p.T
    boundary = basis.mesh.boundary_facets()
    vertices = basis.mesh.facets[:, boundary]

    def surface(mask, area):
        facets = boundary[mask[vertices].all(axis=0)]
        region = basis.boundary(facets)
        measured = region.dx.sum()
        if not math.isclose(measured, area, rel_tol=0.02):
            raise ValueError(f"Expected a surface of about {area} mm², got {measured}")
        return region

    planes = np.abs(points) < 1e-8
    fixed = basis.nodal_dofs[planes.T]  # Lock just the component normal to each cut.
    bore = surface(np.abs(np.linalg.norm(points, axis=1) - INNER) < 1e-6, BORE_AREA)
    cut = surface(planes[:, 0], CUT_AREA)
    traction = np.array(case.force_n) / cut.dx.sum()
    body_force = case.body_force_n_mm3
    # Retain the force on locked axes when computing reactions, even though the
    # direct solve below eliminates those equations.
    forces = asm(LinearForm(lambda v, w: -case.pressure_mpa * dot(w.n, v)), bore)
    forces += asm(LinearForm(lambda v, w: dot(traction, v)), cut)
    forces += asm(LinearForm(lambda v, w: dot(body_force, v)), basis)
    return forces, fixed


def check_balance(summary, points, applied, reactions, energy):
    np.testing.assert_allclose(summary["moment_origin_mm"], points[0], atol=1e-12, rtol=0)
    for key, loads in (("applied", applied), ("reaction", reactions)):
        moment = np.cross(points - points[0], loads).sum(axis=0)
        np.testing.assert_allclose(summary[key + "_n"], loads.sum(axis=0), atol=1e-6, rtol=2e-8)
        np.testing.assert_allclose(summary[key + "_moment_n_mm"], moment, atol=2e-5, rtol=2e-8)
    np.testing.assert_allclose(summary["imbalance_n"], [0] * 3, atol=1e-6)
    np.testing.assert_allclose(summary["imbalance_moment_n_mm"], [0] * 3, atol=2e-5)
    np.testing.assert_allclose(summary["strain_energy_n_mm"], energy, rtol=1e-8)


def field_error(case, data, fields):
    worst = 0.0
    for name, expected in fields.items():
        actual = data[name]
        if actual.shape != expected.shape:
            raise ValueError(f"{case.name} {name} shape {actual.shape}, expected {expected.shape}")
        relative = np.max(np.abs(actual - expected)) / np.max(np.abs(expected))
        if not relative < 1e-7:
            raise ValueError(f"{case.name} {name} max error / peak = {relative:.4e}")
        worst = max(worst, relative)
    return worst


def section_weights(points, cells, axis, at):
    """Measure each sliced polygon independently, without a triangle fan."""
    k = "xyz".index(axis)
    positive = points[:, k] > at
    crossing = positive[cells]
    weights = np.zeros(len(cells))
    for cell in np.flatnonzero(crossing.any(axis=1) & ~crossing.all(axis=1)):
        polygon = []
        for a, b in combinations(cells[cell], 2):
            if positive[a] != positive[b]:
                t = (at - points[a, k]) / (points[b, k] - points[a, k])
                polygon.append(np.delete((1 - t) * points[a] + t * points[b], k))
        # In two dimensions Qhull calls the enclosed area "volume".
        weights[cell] = ConvexHull(polygon).volume
    return positive, weights


def check_sections(sections, weights, net_forces, stress, vm):
    worst = 0.0
    for (axis, at), section in sections.items():
        positive, area = weights[axis, at]
        if section["element_count"] != np.count_nonzero(area):
            raise ValueError(f"Incorrect number of elements on {axis} = {at} mm")
        np.testing.assert_allclose(section["area_mm2"], area.sum(), rtol=1e-10)
        mean = (area @ vm) / area.sum()
        np.testing.assert_allclose(section["mean_von_mises_mpa"], mean, atol=1e-9, rtol=1e-8)
        force = area @ stress[:, :, "xyz".index(axis)]
        nodal = net_forces[positive].sum(axis=0)
        for key, expected in (
            ("resultant_n", force),
            ("positive_side_nodal_n", nodal),
            ("resultant_minus_nodal_n", force - nodal),
        ):
            np.testing.assert_allclose(
                section[key], expected, atol=1e-7, rtol=0, err_msg=f"{key} at {axis} = {at} mm",
            )
            worst = max(worst, np.max(np.abs(section[key] - expected)))
    return worst


def verify(basis, vtu, case, summary, sections, weights):
    nodes = vtu.point_data
    cells = {name: data["tetra"] for name, data in vtu.cell_data_dict.items()}
    # All revisions must retain the first job's mesh and array ordering.
    np.testing.assert_array_equal(vtu.points, basis.mesh.p.T)
    np.testing.assert_array_equal(vtu.cells_dict["tetra"], basis.mesh.t.T)
    np.testing.assert_array_equal(nodes["node_id"].ravel(), np.arange(summary["nodes"]))
    np.testing.assert_array_equal(cells["element_id"].ravel(), np.arange(summary["elements"]))

    elastic = lame_parameters(case.material["young_mpa"], case.material["poisson"])
    stiffness = asm(linear_elasticity(*elastic), basis)
    forces, fixed = reference_loads(basis, case)
    u = solve(*condense(stiffness, forces, D=fixed))
    displacement = u[basis.nodal_dofs].T
    reactions = (stiffness @ u - forces)[basis.nodal_dofs].T
    applied = forces[basis.nodal_dofs].T
    check_balance(summary, vtu.points, applied, reactions, 0.5 * (forces @ u))

    # Stress is constant in a linear tetrahedron. Use principal differences for von Mises.
    stress = linear_stress(*elastic)(sym_grad(basis.interpolate(u)))[:, :, :, 0].transpose(2, 0, 1)
    principal = np.linalg.eigvalsh(stress)
    vm = np.linalg.norm(principal - np.roll(principal, 1, axis=1), axis=1) / math.sqrt(2)
    node_error = field_error(case, nodes, {
        "displacement_mm": displacement,
        "displacement_magnitude_mm": np.linalg.norm(displacement, axis=1, keepdims=True),
        "reaction_n": reactions,
    })
    cell_error = field_error(case, cells, {
        "stress_mpa": stress.reshape(-1, 9),
        "von_mises_mpa": vm[:, None],
    })
    cut_error = check_sections(sections, weights, applied + reactions, stress, vm)
    print(
        f"{case.name:10s} residual {summary['relative_residual']:.3e}  "
        f"worst error / peak {max(node_error, cell_error):.3e}  "
        f"max force error across {len(sections)} sections {cut_error:.3e} N"
    )


async def check_setup(call, ref):
    study = await call("study_inspect", **ref)
    stats = study["mesh"]
    settings = study["mesh_settings"]
    if not (
        study["ready"] and study["geometry"] == {"kind": "step", "path": "octant.step"}
        and study["material"] == STEEL and study["face_count"] == 5
        and study["constraint_count"] == 3 and study["load_count"] == 1
        and settings["size_mm"] == 1.6 and settings["min_size_mm"] == 0.8
        and settings["curvature_samples"] == 40
        and math.dist(stats["min_mm"], [0] * 3) < 1e-6
        and math.dist(stats["max_mm"], [OUTER] * 3) < 1e-6
        and math.isclose(stats["volume_mm3"], VOLUME, rel_tol=0.02)
    ):
        raise ValueError(f"Unexpected sphere study, mesh or units: {study}")

    async def face(area, **filters):
        hit = await call(
            "faces", **ref, **filters, expect_count=1,
            min_area_mm2=0.98 * area, max_area_mm2=1.02 * area,
        )
        return hit["rows"][0]

    planes = {}
    for axis in "xyz":
        lock = [a == axis for a in "xyz"]
        normal = [-1 if fixed else 0 for fixed in lock]
        cut = await face(CUT_AREA, plane={"axis": axis, "at_mm": 0}, normal=normal)
        if {"face": cut["id"], "lock": lock} not in study["constraints"]:
            raise ValueError(f"Expected only normal restraint on {axis} = 0")
        planes[axis] = cut["id"]
    bore = await face(
        BORE_AREA, normal=[-0.5] * 3, normal_tolerance=0.01,
        center_mm=[INNER / 2] * 3, tolerance_mm=0.1,
    )
    if study["loads"] != [{"kind": "pressure", "face": bore["id"], "mpa": 1}]:
        raise ValueError(f"Expected 1 MPa on the inner wall: {study['loads']}")
    return bore, planes["x"]


async def solve_case(call, ref, case):
    job = await call("solve", **ref, request_key=case.name, wait_ms=1000)
    while job["state"] == "running":
        job = await call("job", job_id=job["job_id"], wait_ms=1000)
    if not (
        job["state"] == "succeeded" and job["study_id"] == ref["study_id"]
        and job["revision"] == ref["expected_revision"]
    ):
        raise RuntimeError(job)
    summary = job["summary"]
    if not (
        summary["relative_tolerance"] == TOLERANCE
        and 0 <= summary["relative_residual"] <= TOLERANCE
    ):
        raise ValueError(f"Missed {case.name} solver tolerance: {summary}")
    return job


async def export_jobs(client: Client):
    async def call(tool, **args):
        reply = await client.call_tool(tool, args)
        if reply.is_error:
            raise RuntimeError(reply.structured_content["error"])
        return reply.structured_content

    study = await call(
        "study_open", study_path="sphere.json", solver={"relative_tolerance": TOLERANCE},
    )
    ref = {"study_id": study["study_id"], "expected_revision": study["revision"]}
    try:
        bore, cut = await check_setup(call, ref)
        mesh = study["mesh"]
        print(f"{mesh['nodes']} nodes and {mesh['elements']} tetrahedra")
        history = []
        for case in CASES:
            loads = [
                {"kind": "pressure", "face": bore["id"], "mpa": case.pressure_mpa},
                {"kind": "force", "face": cut, "total_n": list(case.force_n)},
                {"kind": "gravity", "acceleration_m_s2": list(case.gravity_m_s2)},
            ]
            previous = ref["expected_revision"]
            model = await call("study_edit", **ref, loads=loads, material=case.material)
            ref["expected_revision"] = model["revision"]
            if not (
                model["ready"] and model["changed"] and model["revision"] == previous + 1
                and model["mesh"] == mesh and model["material"] == case.material
                and model["load_count"] == len(loads) and model["constraint_count"] == 3
            ):
                raise ValueError(f"Unexpected {case.name} revision: {model}")
            pressure_n = -case.pressure_mpa * bore["area_mm2"] * np.array(bore["normal"])
            resultant = pressure_n + case.force_n + mesh["volume_mm3"] * case.body_force_n_mm3
            np.testing.assert_allclose(
                model["applied_n"], resultant, atol=1e-9, rtol=1e-10, err_msg=case.name,
            )
            history.append((case, await solve_case(call, ref, case)))

        # Read every field after the material edit so stale or overwritten jobs also fail.
        sections = {}
        for case, job in history:
            if await call("job", job_id=job["job_id"]) != job:
                raise ValueError(f"The retained {case.name} job changed")
            await call("write", job_id=job["job_id"], path=f"{case.name}.vtu", format="vtu")
            sections[case.name] = {}
            for axis, at in CUTS:
                section = await call("section", job_id=job["job_id"], axis=axis, at_mm=at)
                for key in ("job_id", "study_id", "revision"):
                    if section[key] != job[key]:
                        raise ValueError(f"{case.name} section returned the wrong {key}")
                sections[case.name][axis, at] = section
        return history, sections
    finally:
        closed = await call("study_close", **ref)
        if not closed["closed"] or closed["study_id"] != ref["study_id"]:
            raise RuntimeError(f"Failed to close sphere study: {closed}")


async def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as work:
        root = Path(work).resolve()
        for name in ("sphere.json", "octant.step"):
            shutil.copyfile(SPHERE / name, root / name)
        names = ("RATTLE_GMSH", "XDG_DATA_HOME", "LOCALAPPDATA")
        server = StdioServerParameters(
            command=str(args.binary.resolve(strict=True)), args=["--root", str(root)],
            env={key: os.environ[key] for key in names if os.environ.get(key)},
        )
        async with Client(server, read_timeout_seconds=120) as client:
            async with asyncio.timeout(300):
                history, sections = await export_jobs(client)

        basis = None
        for case, job in history:
            vtu = meshio.read(root / f"{case.name}.vtu")
            if basis is None:
                points = np.ascontiguousarray(vtu.points.T)
                tet = np.ascontiguousarray(vtu.cells_dict["tetra"].T)
                mesh = MeshTet(points, tet, sort_t=False)
                basis = Basis(mesh, ElementVector(ElementTetP1()))
                weights = {
                    cut: section_weights(vtu.points, vtu.cells_dict["tetra"], *cut)
                    for cut in CUTS
                }
            verify(basis, vtu, case, job["summary"], sections[case.name], weights)


if __name__ == "__main__":
    asyncio.run(main())
