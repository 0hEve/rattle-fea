# /// script
# requires-python = "==3.12.*"
# dependencies = ["vtk==9.7.3", "meshio==5.3.5", "numpy==2.5.5"]
# ///
"""Compare ASCII and binary VTU from the same solve with VTK and meshio.

Use Python 3.12 for meshio 5.3.5. Its reader decodes concatenated base64
blocks, which can fail even on VTK-written raw files with Python 3.13.
"""

import argparse
import json
from pathlib import Path
import re
from statistics import median
import subprocess
import sys
import tempfile

import meshio
import numpy as np
from vtkmodules.util.numpy_support import vtk_to_numpy
from vtkmodules.vtkIOXML import vtkXMLUnstructuredGridReader


POINT_FIELDS = ("node_id", "displacement_mm", "displacement_magnitude_mm", "reaction_n")
CELL_FIELDS = ("element_id", "von_mises_mpa", "stress_mpa")


def read_vtk(path, mesh):
    reader = vtkXMLUnstructuredGridReader()
    errors = []
    reader.AddObserver("ErrorEvent", lambda *_: errors.append("read error"))
    reader.SetFileName(str(path))
    reader.Update()
    grid = reader.GetOutput()
    counts = grid.GetNumberOfPoints(), grid.GetNumberOfCells()
    if errors or reader.GetErrorCode() or counts != (mesh["nodes"], mesh["elements"]):
        raise ValueError(f"VTK could not read the full grid from {path}")

    points, cells = grid.GetPointData(), grid.GetCellData()
    active = (
        points.GetScalars().GetName(), points.GetVectors().GetName(),
        cells.GetScalars().GetName(), cells.GetTensors().GetName(),
    )
    if active != ("displacement_magnitude_mm", "displacement_mm", "von_mises_mpa", "stress_mpa"):
        raise ValueError(f"Unexpected active arrays in {path}: {active}")

    arrays = {
        "position_mm": grid.GetPoints().GetData(),
        "connectivity": grid.GetCells().GetConnectivityArray(),
        "offsets": grid.GetCells().GetOffsetsArray(),
        "types": grid.GetCellTypes(),
    }
    if arrays["position_mm"].GetName() != "position_mm":
        raise ValueError(f"Unexpected coordinate name in {path}")
    for data, names in [(points, POINT_FIELDS), (cells, CELL_FIELDS)]:
        if data.GetNumberOfArrays() != len(names):
            raise ValueError(f"Unexpected array count in {path}")
        arrays.update({name: data.GetArray(name) for name in names})
    return {name: vtk_to_numpy(array) for name, array in arrays.items()}


def check_meshio(path, reference):
    grid = meshio.read(path)
    if len(grid.cells) != 1 or grid.cells[0].type != "tetra":
        raise ValueError(f"Expected one tetrahedron block in {path}")
    if grid.point_data.keys() != set(POINT_FIELDS) or grid.cell_data.keys() != set(CELL_FIELDS):
        raise ValueError(f"Unexpected meshio fields in {path}")
    # meshio groups connectivity into tetrahedra and keeps a column for scalars.
    np.testing.assert_array_equal(grid.points, reference["position_mm"], strict=True)
    np.testing.assert_array_equal(
        grid.cells[0].data, reference["connectivity"].reshape(-1, 4), strict=True
    )
    fields = {**grid.point_data, **{name: blocks[0] for name, blocks in grid.cell_data.items()}}
    for name, values in fields.items():
        expected = reference[name]
        if expected.ndim == 1:
            expected = expected[:, None]
        np.testing.assert_array_equal(values, expected, strict=True, err_msg=name)


def compare(cli, study, runs=1):
    times = {"ascii": [], "binary": []}
    for run in range(runs):
        with tempfile.TemporaryDirectory() as work:
            source = Path(work) / "study.json"
            source.write_text(json.dumps(study), encoding="utf-8")
            paths = {name: Path(work) / f"{name}.vtu" for name in times}
            result = subprocess.run(
                [cli, "solve", source, "--vtu", paths["ascii"], "--vtu-binary", paths["binary"]],
                capture_output=True, text=True,
            )
            if result.returncode:
                raise RuntimeError(result.stderr)
            # Use per-file stage times. Both writers see the exact same solution.
            pattern = r"^Staged .*[/\\](ascii|binary)\.vtu in ([0-9.]+) s$"
            timings = dict(re.findall(pattern, result.stderr, re.M))
            for name in times:
                times[name].append(float(timings[name]))
            if run == runs - 1:
                mesh = json.loads(result.stdout)["mesh"]
                sizes = {name: path.stat().st_size for name, path in paths.items()}
                print(
                    f'{study["mesh"]["divisions"]} with {mesh["nodes"]:,} points and '
                    f'{mesh["elements"]:,} cells', flush=True,
                )
                ascii_grid = read_vtk(paths["ascii"], mesh)
                binary_grid = read_vtk(paths["binary"], mesh)
                for name, values in ascii_grid.items():
                    np.testing.assert_array_equal(binary_grid[name], values, strict=True, err_msg=name)
                for path in paths.values():
                    check_meshio(path, ascii_grid)
                print("All arrays match in VTK and meshio")
    return sizes, times


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    executable = "rattle.exe" if sys.platform == "win32" else "rattle"
    parser.add_argument("--cli", type=Path, default=Path("target/release") / executable)
    parser.add_argument("--runs", type=int, default=1)
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("--runs must be positive")
    cli = args.cli.resolve(strict=True)
    examples = Path(__file__).resolve().parents[2] / "examples"
    # With blocks in XML order, meshio's updated base64 offsets collided with
    # the raw stress_mpa offset on these grids.
    bar = json.loads((examples / "bar.json").read_text())
    for divisions in [[1, 2, 2], [2, 1, 2], [2, 2, 1], [8, 1, 1]]:
        bar["mesh"]["divisions"] = divisions
        bar["geometry"]["size_mm"] = [bar["mesh"]["size_mm"] * n for n in divisions]
        compare(cli, bar)
    for factor in [1, 4]:
        beam = json.loads((examples / "beam.json").read_text())
        beam["mesh"]["divisions"] = [factor * n for n in beam["mesh"]["divisions"]]
        beam["mesh"]["size_mm"] /= factor
        sizes, times = compare(cli, beam, args.runs)
        for name, samples in times.items():
            print(f"{name:6s}  {sizes[name]:,} bytes  median {median(samples):.6f} s  {samples}")
