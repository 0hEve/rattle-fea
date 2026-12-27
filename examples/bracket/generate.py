"""Rebuild the original pedestal bracket with Python 3 and the Gmsh 5.0.0 CLI."""

import os
from pathlib import Path
import subprocess
import tempfile


MODEL = """
General.AbortOnError = 4;
SetFactory("OpenCASCADE");
Geometry.OCCSTEPTimeStamp = "2026-01-01T00:00:00";
Geometry.OCCSTEPAuthor = "Rattle FEA";
Geometry.OCCSTEPOrganization = "Rattle FEA";
Geometry.OCCSTEPSchemaIdentifier = "AUTOMOTIVE_DESIGN";
Geometry.OCCSTEPModelName = "Pedestal bracket";
Geometry.OCCSTEPDescription = "Thrust bearing support";

// The foot is a 134 x 42 capsule with a 2 mm round on the upper rim.
Box(1) = {-46, -21, 0, 92, 42, 14};
Cylinder(2) = {-46, 0, 0, 0, 0, 14, 21};
Cylinder(3) = { 46, 0, 0, 0, 0, 14, 21};
base() = BooleanUnion{ Volume{1}; Delete; }{ Volume{2, 3}; Delete; };
rim() = Curve In BoundingBox {-68, -22, 13.9, 68, 22, 14.1};
foot() = Fillet{base()}{rim()}{2};

// Extrude the tapered web symmetrically about Y = 0.
Point(101) = {-30, -7, 14};
Point(102) = { 30, -7, 14};
Point(103) = { 15, -7, 74};
Point(104) = {-15, -7, 74};
Line(101) = {101, 102};
Line(102) = {102, 103};
Line(103) = {103, 104};
Line(104) = {104, 101};
Curve Loop(101) = {101:104};
Plane Surface(101) = {101};
web() = Extrude {0, 14, 0} { Surface{101}; };

// Round both rims of the collar, then blend the web into both ends.
Cylinder(100) = {0, -15, 74, 0, 30, 0, 23};
front() = Curve In BoundingBox {-24, -15.1, 50, 24, -14.9, 98};
back() = Curve In BoundingBox {-24, 14.9, 50, 24, 15.1, 98};
collar() = Fillet{100}{front(), back()}{2};
part() = BooleanUnion{ Volume{foot()}; Delete; }{ Volume{web(1), collar()}; Delete; };
root() = Curve In BoundingBox {-31, -8, 13.9, 31, 8, 14.1};
neck() = Curve In BoundingBox {-21, -8, 50, 21, 8, 62};
solid() = Fillet{part()}{root(), neck()}{4};

// Cut the 34 x 20 window, 26 mm bore and two counterbored mounting holes.
Box(201) = {-7, -7, 22, 14, 14, 20};
Cylinder(202) = {-7, -7, 32, 0, 14, 0, 10};
Cylinder(203) = { 7, -7, 32, 0, 14, 0, 10};
window() = BooleanUnion{ Volume{201}; Delete; }{ Volume{202, 203}; Delete; };
Cylinder(204) = {0, -16, 74, 0, 32, 0, 13};
Cylinder(205) = {-46, 0, -1, 0, 0, 16, 5.5};
Cylinder(206) = { 46, 0, -1, 0, 0, 16, 5.5};
Cylinder(207) = {-46, 0, 10, 0, 0, 5, 11};
Cylinder(208) = { 46, 0, 10, 0, 0, 5, 11};
BooleanDifference{ Volume{solid()}; Delete; }{ Volume{window(), 204:208}; Delete; }
Save "bracket.step";
"""


if __name__ == "__main__":
    gmsh = os.environ.get("RATTLE_GMSH", "gmsh")
    with tempfile.TemporaryDirectory() as work:
        (Path(work) / "bracket.geo").write_text(MODEL, encoding="ascii")
        subprocess.run(
            [gmsh, "-nopopup", "-nt", "1", "-v", "2", "-parse_and_exit", "bracket.geo"],
            cwd=work,
            env={**os.environ, "GMSH_HOME": work},
            check=True,
        )
        data = (Path(work) / "bracket.step").read_bytes()
        Path(__file__).with_name("bracket.step").write_bytes(
            b"\n".join(line.rstrip() for line in data.splitlines()) + b"\n"
        )
