// Positive octant of a hollow sphere, dimensions in mm.
// Run gmsh -parse_and_exit octant.geo with Gmsh 5.0.0, then trim trailing spaces.
SetFactory("OpenCASCADE");
Geometry.OCCSTEPSchemaIdentifier = "AUTOMOTIVE_DESIGN";
Geometry.OCCSTEPTimeStamp = "2026-01-01T00:00:00";
Sphere(1) = {0, 0, 0, 20, 0, Pi/2, Pi/2};
Sphere(2) = {0, 0, 0, 10, 0, Pi/2, Pi/2};
BooleanDifference{ Volume{1}; Delete; }{ Volume{2}; Delete; }
Save "octant.step";
