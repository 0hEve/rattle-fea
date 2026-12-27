# /// script
# requires-python = "==3.12.*"
# dependencies = ["vtk==9.7.3", "meshio==5.3.5", "numpy==2.5.5"]
# ///
"""Rebuild stresses and nodal equilibrium on the exported STEP bracket mesh."""

import argparse
import json
import math
from pathlib import Path
import subprocess
import sys
import tempfile

import numpy as np

from vtu import read_vtk


ROOT = Path(__file__).resolve().parents[2]
CHUNK = 65_536
THRUST_N = 1000.0


def boundary_nodes(xyz):
    # Identify the three flat annuli from the drawing, without face IDs or reactions.
    x, y, z = xyz.T
    tol = 1e-7  # mm, including vertices on the circular edges
    radius = np.hypot(x, z - 74)
    ring = (abs(y + 15) <= tol) & (radius >= 13 - tol) & (radius <= 21 + tol)
    radius = np.hypot(abs(x) - 46, y)
    seats = (abs(z - 10) <= tol) & (radius >= 5.5 - tol) & (radius <= 11 + tol)
    if not (np.any(seats & (x < 0)) and np.any(seats & (x > 0))):
        raise ValueError("Expected both counterbore seats at Z = 10 mm")
    return ring, seats


def add_ring_areas(xyz, cells, ring, weights):
    # Each triangle on the front plane belongs to one tetrahedron. A uniform
    # traction gives each of its three linear shape functions a third of the area.
    on_ring = ring[cells]
    on_ring &= (on_ring.sum(axis=1) == 3)[:, None]
    triangles = cells[on_ring].reshape(-1, 3)
    a, b, c = xyz[triangles].swapaxes(0, 1)
    area = 0.5 * np.linalg.norm(np.cross(b - a, c - a), axis=1)
    np.add.at(weights, triangles, area[:, None] / 3)


def check(arrays, report):
    mesh, summary = report["mesh"], report["summary"]
    xyz, u = arrays["position_mm"], arrays["displacement_mm"]
    reaction = arrays["reaction_n"]
    tets = arrays["connectivity"].reshape(mesh["elements"], 4)
    exported = arrays["stress_mpa"].reshape(mesh["elements"], 3, 3)
    ring, seats = boundary_nodes(xyz)
    moved = seats & u.any(axis=1)
    if moved.any():
        raise ValueError(f"Nonzero displacement at fixed seat node {moved.argmax()}")
    free_reactions = ~seats & reaction.any(axis=1)
    if free_reactions.any():
        raise ValueError(f"Nonzero reaction at free node {free_reactions.argmax()}")

    young, poisson = 68_900.0, 0.33  # Aluminium 6061-T6, MPa
    mu = young / (2 * (1 + poisson))
    lam = 2 * mu * poisson / (1 - 2 * poisson)
    internal = np.zeros_like(u)
    weights = np.zeros(len(xyz))
    integrated = np.zeros((3, 3))
    volume = energy = max_error = 0.0
    for start in range(0, len(tets), CHUNK):
        block = slice(start, start + CHUNK)
        cells = tets[block]
        offsets = arrays["offsets"][start:start + len(cells) + 1]
        if not (np.all(arrays["types"][block] == 10) and np.all(np.diff(offsets) == 4)):
            raise ValueError(f"Expected VTK tetrahedra in block starting at element {start}")
        if cells.min() < 0 or cells.max() >= len(xyz):
            raise ValueError(f"Invalid node index in block starting at element {start}")
        points, displacements = xyz[cells], u[cells]
        edges = points[:, 1:] - points[:, :1]
        dv = np.linalg.det(edges) / 6
        if not np.all(dv > 0):
            raise ValueError(f"Nonpositive volume at element {start + dv.argmin()}")
        inverse = np.linalg.inv(edges)
        gradient = inverse @ (displacements[:, 1:] - displacements[:, :1])
        strain = 0.5 * (gradient + gradient.swapaxes(1, 2))
        trace = np.trace(strain, axis1=1, axis2=2)
        stress = 2 * mu * strain + lam * trace[:, None, None] * np.eye(3)
        error = abs(stress - exported[block])
        peak = error.max()
        if not peak <= 1e-7:
            i, j, k = np.unravel_index(error.argmax(), error.shape)
            raise ValueError(f"Element {start + i} stress[{j},{k}] differs by {peak} MPa")
        max_error = max(max_error, peak)

        weighted = dv[:, None, None] * stress
        volume += dv.sum()
        integrated += weighted.sum(axis=0)
        energy += 0.5 * np.einsum("nij,nij->", weighted, strain)
        # Columns of the inverse are the shape gradients for local nodes 1–3.
        # The gradient for node 0 is the negative sum of the others.
        forces = weighted @ inverse
        np.add.at(internal, cells[:, 1:], forces.swapaxes(1, 2))
        np.add.at(internal, cells[:, 0], -forces.sum(axis=2))
        add_ring_areas(xyz, cells, ring, weights)

    area = weights.sum()
    if not math.isclose(area, math.pi * (21**2 - 13**2), rel_tol=0.02):
        raise ValueError(f"Unexpected front ring area {area} mm²")
    applied_y = weights * (THRUST_N / area)
    internal[:, 1] -= applied_y
    internal[seats] -= reaction[seats]
    mismatch = abs(internal[seats])
    if not mismatch.max() <= 1e-8:
        i, axis = np.unravel_index(mismatch.argmax(), mismatch.shape)
        node = np.flatnonzero(seats)[i]
        raise ValueError(f"Node {node} reaction[{axis}] differs by {mismatch[i, axis]} N")

    # Check all three equations per node, then compare just the free rows to the CLI.
    load_norm = np.linalg.norm(applied_y)
    residual = np.linalg.norm(internal) / load_norm
    internal[seats] = 0
    free = np.linalg.norm(internal) / load_norm
    reported = summary["relative_residual"]
    tolerance = report["solver"]["relative_tolerance"]
    if not (
        0 <= reported <= tolerance <= 1e-8 and residual <= tolerance
        and math.isclose(free, reported, abs_tol=1e-10)
    ):
        raise ValueError(
            f"Relative residual {residual}, free {free}, CLI {reported}, tolerance {tolerance}"
        )

    # Testing equilibrium against each coordinate gives ∫σ dV = Σ f ⊗ x.
    external = reaction.T @ xyz
    external[1] += applied_y @ xyz
    total = reaction.sum(axis=0)
    for name, actual, expected, atol in [
        ("Volume (mm³)", volume, mesh["volume_mm3"], 1e-5),
        ("Strain energy (N mm)", energy, summary["strain_energy_n_mm"], 1e-6),
        ("Stress integral (N mm)", integrated, external, 5e-5),
        ("Applied force (N)", summary["applied_n"], [0, THRUST_N, 0], 1e-8),
        ("Reaction sum (N)", total, summary["reaction_n"], 1e-8),
        ("Force balance (N)", total, [0, -THRUST_N, 0], 1e-4),
    ]:
        np.testing.assert_allclose(actual, expected, rtol=0, atol=atol, err_msg=name)

    print(f"{len(xyz):,} nodes, {len(tets):,} tetrahedra, {volume:.3f} mm³")
    print(f"Ring area {area:.3f} mm², {seats.sum():,} fixed nodes, reaction {total} N")
    print(f"Energy {energy:.6f} N mm, maximum stress error {max_error:.3e} MPa")
    print(f"Relative residual {residual:.6e}, free {free:.6e} (CLI {reported:.6e})")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    executable = "rattle.exe" if sys.platform == "win32" else "rattle"
    parser.add_argument("--cli", type=Path, default=ROOT / "target/release" / executable)
    parser.add_argument("--fine", action="store_true", help="use the bundled 0.66 mm study")
    args = parser.parse_args()
    study = ROOT / "examples/bracket" / ("bracket-fine.json" if args.fine else "bracket.json")
    with tempfile.TemporaryDirectory() as work:
        path = Path(work) / "bracket.vtu"
        result = subprocess.run(
            [args.cli.resolve(strict=True), "solve", study, "--vtu-binary", path],
            check=True, stdout=subprocess.PIPE, text=True,
        )
        report = json.loads(result.stdout)
        check(read_vtk(path, report["mesh"]), report)
