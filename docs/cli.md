# Static studies with the Rattle CLI

Build the native CLI from the repository root with a stable Rust toolchain.
These commands use Rust and Cargo 1.100.0. On Windows use
`target\release\rattle.exe` in place of `./target/release/rattle`.

```sh
cargo build --release --locked -p rattle-cli
./target/release/rattle materials
./target/release/rattle demo --out target/my-beam.json
./target/release/rattle inspect target/my-beam.json
./target/release/rattle validate target/my-beam.json
./target/release/rattle solve target/my-beam.json --summary target/beam-results.json --vtu target/beam.vtu --nodes-csv target/beam-nodes.csv --elements-csv target/beam-elements.csv
```

Successful study commands print one JSON value to stdout, except `deck` below.
Progress, solver iterations, timings and errors go to stderr. Check the process
exit status before consuming results. Use `rattle solve --help` for the flags.

Every output path is optional. Paths are relative to the working directory
unless absolute. Use **new file names in existing directories**. The CLI
checks for collisions before meshing, stages files beside their destinations
and publishes each without replacing existing files or symlinks. Publication
is per file. A late filesystem error can leave earlier complete files in place.
Shell redirection with `>` happens outside these checks.

## Set up a study

`demo` prints the complete editable study even without `--out`. The JSON uses
the core `Study` type directly. `materials` lists objects you can copy into
`material`. See the [beam](../examples/beam.json) and [axial bar](../examples/bar.json).

- Lengths are in mm. Block dimensions follow X, Y, Z. The origin is at the
  minimum corner. Set `mesh.size_mm` for a target cell spacing or use explicit
  block cell counts in `mesh.divisions`. Explicit counts take precedence.
- Young’s modulus and yield strength are in MPa, density in kg/m³ and Poisson’s
  ratio is dimensionless. The linear elastic solve does not model yielding.
- A constraint `{"face":"x-","lock":[true,false,false]}` fixes X motion on
  that face. Provide enough constraints to prevent rigid motion.
- A force `{"kind":"force","face":"x+","total_n":[1000,0,0]}` distributes
  1,000 N across the face. A pressure `{"kind":"pressure","face":"x+","mpa":2}`
  acts inward, along negative X here. Gravity uses
  `{"kind":"gravity","acceleration_m_s2":[0,0,-9.80665]}`.

For STEP or STL, replace `geometry` with `{"kind":"step","path":"cad/part.step"}`
or `{"kind":"stl","path":"cad/part.stl","scale_to_mm":1}`. Geometry paths
resolve from the **study file’s directory**. Give a conversion factor for STL,
such as 1 for mm or 25.4 for inches. Remove block-only `divisions`. CAD import
requires [Gmsh with OpenCASCADE and HXT](cad.md). Set `RATTLE_GMSH` to its
absolute executable path if needed. Block examples run without Gmsh.

To refine selected CAD faces, set [`mesh.face_sizes`](local-sizing.md) using
the face IDs returned by `inspect`.

1. Run `inspect` with empty `constraints` and `loads` to discover selectable faces.
   It returns mesh counts, quality, volume and a page of face IDs, areas,
   centres, bounds, average outward normals and triangle counts. A curved
   face’s average normal can have length less than one.
2. Copy the exact face `id` strings into the study. For example, `x-` and `x+`
   select the minimum and maximum X faces of a block. Use `--offset 0 --limit 25`
   to page through descriptors, passing `next_offset` until it is null.
   The limit is 1–100. Offsets and node and element IDs start at zero.
   Recheck selections after changing geometry or mesh settings.
3. Run `validate` to prepare the supports and loads without solving. Review
   `locked_dofs` (restrained displacement components), `loaded_nodes` and
   warnings. A successful preflight cannot guarantee solver convergence.

If a [saved face check](cad.md#saved-face-checks) fails, `validate`, `deck`
and `solve` stop. Use `inspect` on the same JSON to find the current faces.
If an unknown ID in `mesh.face_sizes` prevents meshing, remove that local
size from a copy of the study before running `inspect`.
After confirming each affected assignment, update its ID and replace the
matching `face_checks` entry with the new face measurements from `inspect`,
omitting `triangles`. The desktop or MCP can also save a fresh set of checks.

The [STEP bar](../examples/bar-step.json) and [STL bar](../examples/bar-stl.json)
use the same load and reference values as the small block below. Inspect
the end faces before solving, especially when changing Gmsh versions.
Each should have area 100 mm² and lie at X = 0 or X = 100 mm.
The optional test checks the selections and the numerical results.
It passed with Gmsh 4.15.2 and 5.0.0 on Apple Silicon.

```sh
./target/release/rattle inspect examples/bar-step.json
./target/release/rattle inspect examples/bar-stl.json
cargo test --locked -p rattle-cli --test cli cad_bars -- --ignored
```

## Read and export a solution

`solve` runs the core solver once. With no file flags, only the bounded
JSON report is returned. It includes mesh quality, solver settings, backend,
iteration count, final relative residual, extrema with IDs and undeformed
locations, applied and reaction resultants, imbalance and strain energy.
`summary.max_displacement_vector_mm` gives the signed displacement at the
peak node. `summary.stress_at_max_von_mises_mpa` gives all six stress
components at the element with the largest equivalent stress.
`summary.max_von_mises_restrained_vertices` counts its [vertices with at
least one locked axis](inspection.md#restraints-at-the-peak) (0–4).
Each warning list includes up to four entries of up to 192 UTF-8 bytes.
A sibling `warnings_truncated` flag marks shortened lists or entries.

| Flag | File content |
| --- | --- |
| `--summary FILE` | Exactly the JSON written to stdout |
| `--nodes-csv FILE` | Node ID, original XYZ in mm, signed XYZ displacements and magnitude in mm, XYZ support reactions in N |
| `--elements-csv FILE` | Element ID, four node IDs in mesh order, centroid XYZ in mm, xx, yy, zz, xy, yz, zx stresses and von Mises stress in MPa |
| `--vtu FILE` | ASCII [VTK XML unstructured grid](https://docs.vtk.org/en/latest/vtk_file_formats/vtkxml_file_format.html) with the undeformed coordinates, tetrahedra and all result fields |
| `--vtu-binary FILE` | The same grid and fields with uncompressed binary arrays for faster export |

Use a `.vtu` filename for either grid. You can request both formats from one
solve by giving them distinct paths. For example, run
`./target/release/rattle solve examples/beam.json --vtu-binary target/beam-fast.vtu`.
The binary file appends raw little-endian arrays with UInt64 byte counts.
Each `DataArray` offset points to its byte count. The blocks appear in
reverse declaration order to avoid offset collisions when meshio converts
the data to base64. Node and element order within each array stays the same.
Both formats use Float64 for coordinates and results, Int64 for IDs,
connectivity and offsets, and UInt8 for cell types. Choose ASCII for tools
that require a plain XML document. Raw binary data needs a VTK-aware reader.

For meshio 5.3.5, use Python 3.12 or choose ASCII. On Python 3.13.14 and
3.13.17, meshio can raise a base64 padding error while reading raw binary
arrays. This also occurred with a file written by VTK 9.7.3 on Python 3.13.14.

CSV rows after the header are entirely numeric. All exports stream to disk
with a fixed-size buffer and round-trip precision for floating-point values.
Each tetrahedron has one constant, unsmoothed stress tensor. In the VTU,
`stress_mpa` uses all nine entries of the symmetric matrix in row order.
Shear components are physical stresses.

Open the VTU in ParaView, click **Apply** and colour by cell data
`von_mises_mpa`. For deformation, choose **Warp By Vector** with point
vectors `displacement_mm`. A scale factor of 1 shows physical displacements.
Label any exaggeration. Point data also includes `displacement_magnitude_mm`,
`reaction_n` and `node_id`. Use `element_id` to match a cell to its CSV row.
Check force balance and mesh refinement before interpreting stress peaks.

To compare the two encodings, build the release CLI and run
`uv run --python 3.12 tools/validation/vtu.py --runs 3` from the repository root.
The [reader check](../tools/validation/vtu.py) compares all 11 arrays in
VTK 9.7.3 and checks that meshio 5.3.5 reads the same tetrahedra, coordinates
and fields in both encodings. It uses NumPy 2.5.5 for exact comparisons.
The cases include four small grids that previously failed in meshio, the
example beam and a refined beam with four times as many divisions per axis.
For both beams it reports file sizes and median writing times from the CLI's
per-file staging messages. These exclude meshing, solving, publication and
reading the results. Each run uses a temporary directory.

## Check the standalone Rattle solver

`deck` builds the mesh and prepares the boundary conditions through the same
core as `solve`. It streams **plain text** to stdout and diagnostics to stderr.
On Apple Silicon, build the standalone program with the
[Rattle MPE wrapper](rattle-toolchain.md) and pipe the small bar into it.

```sh
tools/rattle/rattle-mac crates/core/src/main.rt -o target/rattle-native
./target/release/rattle deck examples/bar.json | ./target/rattle-native --stdin
./target/release/rattle deck examples/bar.json | ./target/rattle-native --stdin --summary
```

For larger decks, use the [optimized standalone build](rattle-toolchain.md#optimized-standalone-build)
by adding `--release` before `crates/core/src/main.rt`. The deck format and
solver options stay the same.

Use `--stdin --summary` for one compact JSON line on stdout. The standalone
solver validates the same deck, solves it and recovers all fields, then skips
formatting the individual node and element records. This flag takes no file
argument. Check the exit status first. Invalid input, a failed solve or a
nonfinite summary produces a diagnostic on stderr and no JSON.

The JSON uses a subset of the `rattle solve` report. `mesh.nodes` and
`mesh.elements` give the counts. The `summary` object contains these values.

- `iterations` and `relative_residual` describe convergence.
- `max_displacement_mm` is the displacement magnitude at `max_displacement_node`.
  `max_von_mises_mpa` is the raw equivalent stress at `max_von_mises_element`.
  Both IDs are zero-based. The first ID wins an exact tie.
- `applied_n`, `reaction_n` and their sum `imbalance_n` are XYZ vectors in N.
  The applied total includes forces on restrained components.
- `strain_energy_n_mm` is half the sum of force times displacement over
  all nodes and axes, in N·mm.

The deck contains whitespace-separated numbers, one record per line.
The header is `node_count tet_count young_mpa poisson relative_tolerance max_iterations`.
Each node follows as `x_mm y_mm z_mm lock_x lock_y lock_z fx_n fy_n fz_n`.
A lock is 1 for fixed and 0 for free. Forces include loads on supports so
the reader can recover reactions. Finally, each tetrahedron lists its four
zero-based node IDs. This route also works with a prepared CAD mesh.

For `--stdin`, supply one conforming solid with positive signed volumes and
no unused nodes. Every tetrahedron must be reachable from every other one
through complete triangular faces. A boundary face has one owner. A shared
face has two owners with opposite outward windings. Duplicate tetrahedra,
same-side neighbors, faces with more than two owners and bodies joined only
at an edge or vertex fail before the solve, with no solution on stdout.

These checks use node IDs. They do not merge coincident nodes, search for
intersections between unrelated faces or detect every gap or overlap in a
mesh. Check geometry and mesh quality before preparing a deck.

The [standalone solver](../crates/core/src/serial.rt) checks the final
relative residual with the original element forces in input order. Large
ordered blocks can use [geometric multigrid](../crates/core/src/grid/standalone.rt).
For general solids it can [assemble one block per mesh edge](../crates/core/src/serial_edges.rt).
The default allowance for extra sparse arrays is 2,048 MiB. The deck,
results and working vectors need additional memory. Set
[`RATTLE_FEA_SPARSE_MIB`](rattle-toolchain.md#limit-sparse-workspace) to a
smaller value to limit those arrays. If neither acceleration fits, the
matrix-free element solver can take much longer. See the
[standalone benchmark](rattle-toolchain.md#compare-standalone-solvers)
to time two Rattle builds on the same prepared decks.

## Reproduce the axial benchmark

Run the small example first. The large case is a regular block with exactly
**1,000,000 nodes**. Leave the field export flags off to time the solve
without writing millions of rows.

```sh
./target/release/rattle solve examples/bar.json
./target/release/rattle solve examples/axial-1m.json --summary target/axial-1m-results.json
```

For an automated check of the million-node counts, residual, peak displacement,
stress components and reaction, run the opt-in release test.

```sh
cargo test --release --locked -p rattle-cli --test cli million_node_axial_benchmark -- --ignored --nocapture
```

| Study | Dimensions (mm) | Cells per axis | Nodes | Tetrahedra | Applied X force (N) |
| --- | --- | --- | ---: | ---: | ---: |
| [Small bar](../examples/bar.json) | 100 × 10 × 10 | 40 × 4 × 4 | 1,025 | 3,840 | 1,000 |
| [Million-node block](../examples/axial-1m.json) | 100 × 100 × 100 | 99 × 99 × 99 | 1,000,000 | 5,821,794 | 100,000 |

Both studies fix the entire `x-` end and pull on `x+`. The test material
uses `E = 200000 MPa` and `ν = 0` so there is no lateral contraction.
For length `L`, cross-section `A` and axial force `F`, the analytical
extension `FL/(EA)` is **0.005 mm** and `σxx = F/A` is **10 MPa**.
All other stress components vanish, so von Mises stress is also 10 MPa.
The X reaction should equal `−F`. Check the residual against the requested
tolerance and compare these values with the [verification targets](verification-plan.md).
The small bar uses a tighter `1e-10` relative tolerance for comparing fields
on imported meshes. The large case uses the default `1e-8`. A residual measures
how closely the forces balance on free components. Check displacement and
stress errors separately against the analytical solution.

`mesh.mesh_seconds` covers meshing and statistics. `summary.solve_seconds`
comes from the core. `solve_wall_seconds` independently times the call to
the core, including preparation and recovery. These two intervals overlap.
`field_export_seconds` covers writing the requested field files before
publication. For a reproducible measurement, record the revision, hardware,
OS, Rust version, release profile, thread count, residual and peak memory.
On macOS prefix the solve command with `/usr/bin/time -l`. On Linux with GNU
time use `/usr/bin/time -v`. The block case measures the structured mesh path.
Record separate results for imported parts.

The [benchmark runner](performance.md) automates repeat measurements of the
block, drilled plate and thrust bracket and reports the median for each stage.
