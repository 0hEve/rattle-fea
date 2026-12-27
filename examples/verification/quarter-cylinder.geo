// Quarter of a thick-walled cylinder. All dimensions in mm.
SetFactory("OpenCASCADE");
Geometry.OCCSTEPSchemaIdentifier = "AUTOMOTIVE_DESIGN";
Geometry.OCCSTEPTimeStamp = "2026-01-01T00:00:00";
Cylinder(1) = {0, 0, 0, 0, 0, 5, 20, Pi/2};
Cylinder(2) = {0, 0, -1, 0, 0, 7, 5};
BooleanDifference{ Volume{1}; Delete; }{ Volume{2}; Delete; }
Save "quarter-cylinder.step";
