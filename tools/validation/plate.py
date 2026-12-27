# /// script
# requires-python = ">=3.12"
# dependencies = ["meshio==5.3.5", "scikit-fem==13.0.0", "numpy==2.5.5", "scipy==1.18.1"]
# ///
"""Cross-check a Rattle VTU with independent load integration, assembly and direct solve.

Run `uv run tools/validation/plate.py --cli target/release/rattle` with Gmsh
installed. The exported mesh is shared, so this tests field values and export
semantics. See the convergence tests for discretization error.
"""

import argparse
import json
from pathlib import Path
import subprocess
import tempfile

import meshio
import numpy as np
from skfem import Basis, ElementTetP1, ElementVector, LinearForm, MeshTet, asm, condense, solve
from skfem.helpers import sym_grad
from skfem.models.elasticity import lame_parameters, linear_elasticity, linear_stress


def compare(name, actual, expected):
    if actual.shape != expected.shape:
        raise ValueError(f"{name} shape {actual.shape}, expected {expected.shape}")
    error = np.max(np.abs(actual - expected))
    relative = error / np.max(np.abs(expected))
    print(f"{name:24s}  max abs {error:.4e}    relative to peak {relative:.4e}")
    if not relative < 1e-6:
        raise ValueError(f"{name} exceeds one part per million of the peak")


def check(path):
    vtu = meshio.read(path)
    tet = vtu.cells_dict["tetra"]
    points = vtu.points
    # Keep both the cell and vertex order. Merely checking a maximum can miss
    # a field exported in the wrong order or with an incorrect shear convention.
    mesh = MeshTet(np.ascontiguousarray(points.T), np.ascontiguousarray(tet.T), sort_t=False)
    print(f"{mesh.nvertices} nodes and {mesh.nelements} tetrahedra")
    np.testing.assert_array_equal(vtu.point_data["node_id"].ravel(), np.arange(mesh.nvertices))
    cell = vtu.cell_data_dict
    np.testing.assert_array_equal(cell["element_id"]["tetra"].ravel(), np.arange(mesh.nelements))

    basis = Basis(mesh, ElementVector(ElementTetP1()))
    elastic = lame_parameters(200000.0, 0.30)
    stiffness = asm(linear_elasticity(*elastic), basis)
    # Derive the loading and support regions entirely from the coordinates.
    fixed = basis.get_dofs(lambda x: np.isclose(x[0], 0.0)).all()
    loaded = mesh.facets_satisfying(lambda x: np.isclose(x[0], 40.0), boundaries_only=True)
    traction = LinearForm(lambda v, w: (1000.0 / (24.0 * 6.0)) * v[0])
    forces = asm(traction, basis.boundary(loaded))
    np.testing.assert_allclose(forces.sum(), 1000.0, rtol=1e-12)

    u = solve(*condense(stiffness, forces, D=fixed))
    reaction = stiffness @ u - forces
    stress = linear_stress(*elastic)(sym_grad(basis.interpolate(u)))[:, :, :, 0]
    stress = np.moveaxis(stress, -1, 0)
    hydro = np.trace(stress, axis1=1, axis2=2) / 3.0
    dev = stress - hydro[:, None, None] * np.eye(3)
    vm = np.sqrt(1.5 * (dev * dev).sum(axis=(1, 2)))

    compare("displacement (mm)", vtu.point_data["displacement_mm"], u[basis.nodal_dofs].T)
    compare("reactions (N)", vtu.point_data["reaction_n"], reaction[basis.nodal_dofs].T)
    compare("stress tensor (MPa)", cell["stress_mpa"]["tetra"].reshape(-1, 3, 3), stress)
    compare("von Mises (MPa)", cell["von_mises_mpa"]["tetra"].ravel(), vm)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", default="rattle", help="Path to the native Rattle FEA CLI")
    parser.add_argument(
        "--two-level", action="store_true", help="Use 0.76 mm spacing to test the large-mesh solver"
    )
    args = parser.parse_args()
    study = Path(__file__).resolve().parents[2] / "examples" / "plate.json"
    with tempfile.TemporaryDirectory() as work:
        if args.two_level:
            data = json.loads(study.read_text(encoding="utf-8"))
            data["geometry"]["path"] = str(study.parent / data["geometry"]["path"])
            data["mesh"]["size_mm"] = 0.76
            study = Path(work) / "plate.json"
            study.write_text(json.dumps(data), encoding="utf-8")
        result = Path(work) / "plate.vtu"
        proc = subprocess.run(
            [args.cli, "solve", study, "--vtu", result],
            check=True,
            stdout=subprocess.PIPE,
            text=True,
        )
        report = json.loads(proc.stdout)
        summary = report["summary"]
        if args.two_level and summary["backend"] != "Tet4 sparse two-level PCG":
            raise RuntimeError(f"Expected two-level solve, got {summary['backend']}")
        print(f"{summary['backend']} relative residual {summary['relative_residual']:.4e}")
        check(result)
