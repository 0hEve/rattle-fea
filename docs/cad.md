# Importing a solid

Use a STEP file when the design has curved faces, fillets or bores. STL contains only
triangles, so refining the mesh cannot restore the original curves. Both formats
produce a single connected mesh of first-order tetrahedra in millimetres.

## Install Gmsh

Use the [per-user Gmsh installer](install-gmsh.md) or download the native
[Gmsh CLI or SDK](https://gmsh.info/#Download) for your platform.
Use a build with OpenCASCADE and HXT. Keep the executable with its support libraries.
Gmsh runs locally as a separate process. The block mesher does not need it.

An explicit `RATTLE_GMSH` setting takes precedence and must be an absolute path
to an executable file. An invalid override stops the import. Without an override,
the importer checks these locations in order.

1. Absolute directories in `PATH`, looking for `gmsh` or `gmsh.exe`.
2. The optional per-user SDK installation shown below.
3. On macOS, `Gmsh.app/Contents/MacOS/gmsh` under `/Applications` or `~/Applications`.
4. The directory containing the running Rattle FEA executable.

| Platform | Optional SDK executable |
| --- | --- |
| macOS | `$HOME/Library/Application Support/Rattle FEA/gmsh/bin/gmsh` |
| Windows | `%LOCALAPPDATA%\Rattle FEA\gmsh\bin\gmsh.exe` |
| Linux | `$XDG_DATA_HOME/rattle-fea/gmsh/bin/gmsh`, using `$HOME/.local/share` when the data directory is unset or relative |

Run `gmsh -info` to check the version and build options. If using the override, run
`"$RATTLE_GMSH" -info` in a POSIX shell or `& $env:RATTLE_GMSH -info` in PowerShell.
The native macOS ARM64 SDKs used for import tests were Gmsh 5.0.0 with OpenCASCADE
8.0.1 and Gmsh 4.15.2 with OpenCASCADE 7.8.1.

## Choose a file and settings

Relative geometry paths in saved JSON resolve from the study file's directory.
For geometry passed directly to [MCP](mcp.md), relative paths use the first
`--root` directory, which defaults to the server's working directory. The examples
below assume the study or first root is at the repository root.

```json
{"kind":"step","path":"examples/cad/plate.step"}
```

```json
{"kind":"stl","path":"examples/cad/bar-binary.stl","scale_to_mm":1}
```

* **STEP or STP** — Export exactly one closed solid. OpenCASCADE converts the
  declared length unit to mm before meshing. Separate sheets and assemblies with
  multiple solids are unsupported. Through holes and curved walls are supported.
  The importer stops when a recognized 3D shape context has no assigned length
  unit or has several. Re-export the solid with one length unit per context.
  A `STEP scale uncertain` warning means the bounded check could not resolve
  the metadata. Check the original CAD units and compare the imported bounds
  in mm with a known dimension before solving. Even a single declared unit can
  be wrong for the design.
* **ASCII or binary STL** — Specify a positive `scale_to_mm` such as 1 for mm,
  25.4 for inches or 1000 for metres. Export one watertight, consistently wound
  shell without self-intersections. Vertices on both sides of each shared edge
  must match exactly. The importer checks finite areas, edge incidence, winding,
  connectedness and nonzero enclosed volume. It reverses a uniformly inward shell.
  Repair gaps or intersecting surfaces in the model before import.

| Mesh setting | Meaning |
| --- | --- |
| `size_mm` | Positive target spacing, 4 mm by default. Reduce it to refine the model. |
| `min_size_mm` | Optional lower bound on target spacing, positive and at most `size_mm`. Useful when small features cause excessive refinement. |
| `face_sizes` | Optional [local spacing and recovery distance](local-sizing.md) on up to 32 distinct CAD faces. |
| `curvature_samples` | Target elements per full turn, 20 by default. Zero disables curvature sizing. |
| `feature_angle_deg` | STL crease threshold in (0, 180], default 40°. Reduce it to separate more patches. |
| `split_stl_planes` | Preserve [flat STL patch boundaries](#separate-flat-stl-patches) before meshing. Defaults to false and is omitted when false. STEP and blocks reject true. |
| `optimize` | Request tetrahedral quality optimization, enabled by default. |
| `max_nodes` | Accepted mesh limit from 4 to 1,000,000 nodes, default 1,000,000. Must accommodate `curvature_samples`. |

Leave `divisions` unset for CAD. Mesh sizes are targets, so actual edge lengths
can vary. The importer screens for grossly excessive requests using area and
volume, checks the surface and volume node counts, and checks the binary node
count before allocating the final node array. The node limit does not bound
Gmsh's temporary memory. If the limit is exceeded, check the units first, then
increase the target or minimum spacing.

### Separate flat STL patches

A flat pressure pad can meet a rounded wall so smoothly that both get one
face ID. To separate them without lowering the crease angle across the whole
part, try this `mesh` object in a study with STL geometry.

```json
{"size_mm":2.5,"min_size_mm":1.25,"curvature_samples":30,"split_stl_planes":true}
```

The importer joins source triangles only across shared edges and only when
they lie exactly in the same plane. It marks the outer rim and every hole
as edges for Gmsh. Disconnected regions on the same plane stay separate.
Marking edges adds no surface triangles and moves no vertices. Gmsh still
remeshes the shell, so curved outlines and areas can change with spacing.

The test is conservative. A region must have a loop of adjacent triangles
around an interior vertex or hole. This leaves isolated triangles and open
strips on cylinders to the usual `feature_angle_deg` classifier. It can miss
a simple two-triangle pad. Rounding can fragment an inclined plane, so the
importer also skips a region if any boundary bend is so shallow that its
cosine rounds to 1 in single precision (about 0.014° or less). It never
extends a flat patch onto nearly coplanar neighbours. Use STEP if the
intended boundary is missing from the STL.

**Reinspect after toggling this option.** It can renumber any STL face.
First clear supports, surface loads and `face_sizes`, then inspect the new
IDs, bounds, normals and areas. Split faces use ordinary `stl:<tag>` IDs
for [local sizing](local-sizing.md) and [saved checks](#saved-face-checks).
Check the load resultant after refining. A fixed pressure scales with the
remeshed area, while a total force is distributed over the selected face.

## Check mesh resolution

A small solver residual measures equilibrium on the current mesh. To check
accuracy, refine the mesh and compare the displacement or stress you care
about at the same physical location. [These convergence examples](convergence.md)
show how to compare bending and pressure results.

* **Geometry discrepancy.** If the volume or total surface area differs by
  more than 2% in either direction, the warning lists the mesh value first,
  the source value second and the signed percentage relative to the source.
  The reference is the imported STEP solid or the scaled STL shell before
  remeshing. Reduce `size_mm`, lower or clear `min_size_mm` and increase
  `curvature_samples` for curves. A high minimum can prevent curvature
  refinement. Check individual loaded faces too. Local errors can cancel
  in the totals.
* **STEP face areas.** During import, each face's triangle area sum is compared
  with its OpenCASCADE area before meshing, matched by surface tag. A difference
  over 2% in either direction counts even when the totals pass. One warning
  gives the count and up to two worst face IDs with signed percentages relative
  to the original areas. On a flat face, a 10% area loss also reduces the force
  from a uniform pressure by 10%. Clear `min_size_mm` if it limits refinement,
  [refine the loaded faces](local-sizing.md) and check the resultant again.
  STL has no matching CAD faces, so only its whole-shell measures are compared.
* **Thin spans.** A CAD solid whose shortest axis-aligned bounding-box span
  is below three times the global `size_mm` triggers a bending warning.
  This heuristic can miss angled or local thin walls. [Local sizing](local-sizing.md)
  can refine a particular face while leaving other regions coarse. The geometry
  check uses the resulting mesh, and the span check keeps the global target.
  Blocks warn when any axis has three or fewer cells. Inspect the layers
  through the thickness and compare deflections after refinement.
* **Element shape.** A minimum tetrahedron mean ratio below 0.1 triggers a
  quality warning. A regular tetrahedron scores 1 and a flat one approaches 0.
  Inspect distorted elements. For blocks, increase divisions along the axis
  with the largest cell spacing.

These warnings appear on the mesh and in the solve summary. They leave the
mesh and loads unchanged. Passing the checks does not establish convergence.

## Inspect the selection

The importer uses [OpenCASCADE STEP import](https://gmsh.info/doc/texinfo/gmsh.html#t20)
or [STL patch classification](https://gmsh.info/doc/texinfo/gmsh.html#t13), then
Gmsh's HXT volume mesher with up to eight 3D meshing threads. It uses a private
temporary directory, a generated script and fixed input names. User paths never
enter the script. The STL reader writes scaled, double-precision coordinates to
a temporary discrete surface. A smooth closed surface such as a sphere can require
extra cuts for remeshing. The importer reports this in the mesh warnings.

The suffix of `step:7` or `stl:8` is the Gmsh geometric surface tag. Faces are
ordered by numeric tag. Selections use the full ID. Recheck IDs, bounds, areas
and normals after changing the file, feature angle or Gmsh version. Those changes
can change the surface numbering. Each exterior triangle has exactly one owner
tetrahedron and outward winding. On a bore, outward points into the hole. Its
average normal can be nearly zero even though all individual triangles have
well-defined outward normals.

### Saved face checks

The desktop and MCP save one `face_checks` entry for each distinct STEP or
STL face used by a support, force, pressure or [local mesh size](local-sizing.md).
A face used for both sizing and loading shares one check. Each entry contains
the face `id`, `area_mm2`, `center_mm`, `min_mm`, `max_mm` and mean outward
`normal`. Gravity has no face. Blocks and studies without any of these face
selections omit the array. Older studies still work. Inspect selections without
measurements, including local sizes in studies that only checked supports
and loads. Saving adds the missing checks.

On reopen and before solving, the core compares the measurements for each
saved ID still in use. It allows up to 3% of the saved area, and 0.02 per
mean normal component, including on bores with nearly zero mean normal. For
each axis, the center and both bounds can move by up to 1% of the face's
saved span along that axis, with a minimum tolerance of 0.000001 mm. This
allows small changes in the triangles approximating a curve while keeping
the position of a flat end face tightly constrained.

A missing or changed face requires inspection and reselection. Changing a
local size or its recovery distance keeps the check for that ID. To reselect
the same ID, remove all references to it, including its `mesh.face_sizes`
entry, and remesh. Inspect the new face before selecting it again. Different
surfaces can have similar measurements, and unassigned features can change
without affecting these checks. Review the geometry after replacing a file.

The [original examples](../examples/cad) make useful inspection checks.

* `bar.step`, `bar.stl` and `bar-binary.stl` span 100 × 10 × 10 mm. The x end
  faces each have area 100 mm². The volume is 10,000 mm³.
* `plate.step` and `plate.stl` span 40 × 24 × 6 mm with a centred Ø8 mm through
  hole. The analytic STEP volume is `6 × (40 × 24 − π × 4²)` mm³. Expect a small
  difference in the tetrahedral mesh because the triangles approximate the bore.
* `sphere.stl` is a faceted sphere of radius 10 mm centred at the origin.

## Reproduce the checks

With the repository root as the current directory and Gmsh configured, run
the small native imports, STEP unit checks and malformed-input tests.

```sh
cargo test --locked -p rattle-core --lib cad:: -- --include-ignored --skip dense_subdivided_cube
cargo test --locked -p rattle-core --test cad -- --include-ignored
```

The first command generates a STEP cylinder with a 2 mm radius and a 20 mm
height, a 150 × 5 × 2.5 mm beam, a thin sheet, a pressure pad and a plate
with 12 bores in temporary directories. The second includes a binary STL
washer with two coplanar rings, a shallow groove and a rounded edge. It
checks the open bore, support and pressure locations, and local refinement.

For a larger example, export [the bracket](../examples/bracket/bracket.step)
to binary STL with Gmsh 5.0.0, using 1.8 mm maximum spacing, 0.45 mm minimum
and 56 curvature samples. On that export, the default 40° classifier put
the point `[-17, -15, 74]` on a 17,277 mm² patch. The [STL settings above](#separate-flat-stl-patches)
separated an 855.51 mm² ring facing −Y. The source STL ring measured
855.52 mm². The point `[0, -15, 74]` is in the open bore and must match
no surface. At 1.5 mm spacing, 0.75 mm minimum and 40 curvature samples
the remeshed ring measured 855.52 mm².

With Gmsh 5.0.0, setting both the target and minimum to 4 mm gives about
169 mm³ of mesh volume for the 251 mm³ cylinder. The beam retains its
volume at a 4 mm target, yet the 2.5 mm span still warrants a refinement check.

On the 80 × 40 × 20 mm block with a raised circular pad of radius 2 mm, the
same coarse settings keep both solid totals within 0.1%. The pad loses 12.9%
of its area. At 2 MPa, the mesh carries 21.89 N. The original STEP area gives
25.13 N. Clearing the minimum and using 40 curvature samples brings the pad
area error below 1% in both Gmsh versions listed above.

The optional dense bar test requests 0.19 mm spacing. Allow several GiB of
available memory. It checks the volume, face areas and connectivity near the
node limit without running a structural solve.

```sh
cargo test --locked -p rattle-core --test cad_large -- --ignored --nocapture
```

To rebuild the fixtures, run `python3 examples/cad/generate.py` with Gmsh 5.0.0
on `PATH` or in `RATTLE_GMSH`. The generator uses the Python standard library
and was tested with Python 3.9.6. It fixes the STEP metadata and uses a single
meshing thread. Other Gmsh or OpenCASCADE versions can change the exported data.

On Apple Silicon with the [native Rattle toolchain](rattle-toolchain.md), run the
end-to-end axial test below. It meshes each bar, selects the two end faces by
normal, fixes x = 0, and applies 1000 N at x = 100 mm. With E = 200,000 MPa and
zero Poisson ratio the exact extension is 0.005 mm. The test checks the linear
displacement field at every node, 10 MPa axial stress in every tetrahedron and
a −1000 N support reaction. This is a separate, small solve.

```sh
cargo test --locked -p rattle-core --test cad_rattle -- --ignored --nocapture
```
