# /// script
# requires-python = ">=3.12"
# dependencies = ["vtk==9.7.3", "numpy==2.5.5"]
# ///
"""Read both VTU encodings from one solve and compare all arrays with VTK."""

import argparse
import json
from pathlib import Path
import re
from statistics import median
import subprocess
import sys
import tempfile

import numpy as np
from vtkmodules.util.numpy_support import vtk_to_numpy
from vtkmodules.vtkIOXML import vtkXMLUnstructuredGridReader


def read(path, mesh):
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
    for data, names in [
        (points, ["node_id", "displacement_mm", "displacement_magnitude_mm", "reaction_n"]),
        (cells, ["element_id", "von_mises_mpa", "stress_mpa"]),
    ]:
        if data.GetNumberOfArrays() != len(names):
            raise ValueError(f"Unexpected array count in {path}")
        arrays.update({name: data.GetArray(name) for name in names})
    return {name: vtk_to_numpy(array) for name, array in arrays.items()}


def compare(cli, factor, runs):
    study = json.loads((Path(__file__).resolve().parents[2] / "examples/beam.json").read_text())
    study["mesh"]["divisions"] = [factor * n for n in study["mesh"]["divisions"]]
    study["mesh"]["size_mm"] /= factor
    times = {"ascii": [], "binary": []}
    for run in range(runs):
        with tempfile.TemporaryDirectory() as work:
            source = Path(work) / "beam.json"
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
                ascii_grid = read(paths["ascii"], mesh)
                binary_grid = read(paths["binary"], mesh)
                for name, values in ascii_grid.items():
                    np.testing.assert_array_equal(binary_grid[name], values, strict=True, err_msg=name)
                print(f'{mesh["nodes"]:,} points, {mesh["elements"]:,} cells, all arrays match')
    for name in times:
        print(f"{name:6s}  {sizes[name]:,} bytes  median {median(times[name]):.6f} s  {times[name]}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    executable = "rattle.exe" if sys.platform == "win32" else "rattle"
    parser.add_argument("--cli", type=Path, default=Path("target/release") / executable)
    parser.add_argument("--runs", type=int, default=1)
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("--runs must be positive")
    for factor in [1, 4]:
        compare(args.cli.resolve(strict=True), factor, args.runs)
