"""Rebuild these original samples with Python 3 and the Gmsh 5.0.0 CLI."""
import os
from pathlib import Path
import subprocess
import tempfile

OUTPUT = Path(__file__).resolve().parent
GMSH = os.environ.get("RATTLE_GMSH", "gmsh")

# Keep the STEP header independent of the export time and local user.
COMMON = """
SetFactory("OpenCASCADE");
Geometry.OCCSTEPTimeStamp = "2026-01-01T00:00:00";
Geometry.OCCSTEPAuthor = "Rattle FEA";
Geometry.OCCSTEPOrganization = "Rattle FEA";
Geometry.OCCSTEPSchemaIdentifier = "AUTOMOTIVE_DESIGN";
Mesh.Reproducible = 1;
"""

BAR = """
Geometry.OCCSTEPModelName = "Bar";
Geometry.OCCSTEPDescription = "Axial verification bar";
Box(1) = {0, 0, 0, 100, 10, 10};
Save "bar.step";
Mesh.MeshSizeMin = 125;
Mesh.MeshSizeMax = 125;
Mesh 2;
Save "bar.stl";
Mesh.Binary = 1;
Save "bar-binary.stl";
"""

PLATE = """
Geometry.OCCSTEPModelName = "Plate";
Geometry.OCCSTEPDescription = "Plate with a through hole";
Box(1) = {0, 0, 0, 40, 24, 6};
Cylinder(2) = {20, 12, -1, 0, 0, 8, 4};
BooleanDifference{ Volume{1}; Delete; }{ Volume{2}; Delete; }
Save "plate.step";
Mesh.MeshSizeMax = 4;
Mesh.MeshSizeFromCurvature = 24;
Mesh.Binary = 1;
Mesh 2;
Save "plate.stl";
"""

# A smooth, closed patch cannot be flattened without a cut.
SPHERE = """
Sphere(1) = {0, 0, 0, 10};
Mesh.MeshSizeMax = 2.5;
Mesh.Binary = 1;
Mesh 2;
Save "sphere.stl";
"""


def generate(directory, shape, names):
    (directory / "example.geo").write_text(COMMON + shape, encoding="ascii")
    subprocess.run(
        env={**os.environ, "GMSH_HOME": str(directory)},
        args=[GMSH, "-nopopup", "-nt", "1", "-v", "2", "-parse_and_exit", "example.geo"],
        cwd=directory,
        check=True,
    )
    for name in names:
        data = (directory / name).read_bytes()
        if name.endswith(".step") or name == "bar.stl":
            data = b"\n".join(line.rstrip() for line in data.splitlines()) + b"\n"
        (OUTPUT / name).write_bytes(data)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as work:
        generate(Path(work), BAR, ["bar.step", "bar.stl", "bar-binary.stl"])
        generate(Path(work), PLATE, ["plate.step", "plate.stl"])
        generate(Path(work), SPHERE, ["sphere.stl"])
