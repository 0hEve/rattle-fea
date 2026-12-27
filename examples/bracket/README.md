# Thrust bearing bracket

Run [bracket.json](bracket.json) for the loaded study or import [bracket.step](bracket.step)
to pick the faces yourself. Keep the two files together. The original STEP model is
one solid with 38 faces, 134 × 42 × 97 mm overall. A tapered web with a 34 × 20 mm
window carries a Ø46 mm collar. The web blends into both the foot and the collar
with 4 mm fillets.

## Pick three faces

Look from **+X, −Y, +Z**. The centre of each ring is in a hole. Aim at the flat
metal at the sample point instead. Coordinates are in mm.

| Face ID | Where to click | Sample point (X, Y, Z) | Action |
| --- | --- | --- | --- |
| `step:16` | Floor of the left counterbore | (−52, 6, 10) | Fix X, Y and Z |
| `step:21` | Floor of the right counterbore | (40, 6, 10) | Fix X, Y and Z |
| `step:36` | Front ring around the Ø26 bore | (−17, −15, 74) | Apply (0, 1000, 0) N total |

The seats at X = ±46 have Ø11 holes and Ø22 recesses. Their normals point up
(+Z) and each has area 285.10 mm². The thrust ring lies at Y = −15, faces −Y and
has area 854.51 mm² after the outer round. The curved bore wall is `step:38`.
Check these landmarks on reimport. Surface IDs can change with the file or
importer. Flat triangles approximate the circular boundaries, so the demo mesh
reports 283.12 mm² per seat and 856.90 mm² for the thrust ring.

## Run and check the study

With [Gmsh installed](../../docs/install-gmsh.md), open the study from the
repository root. Choose **Faces** to inspect a selection by ID, then **Solve**.

```sh
cargo run --locked -p rattle-desktop -- examples/bracket/bracket.json
```

The [CLI](../../docs/cli.md) can inspect all 38 faces, validate the supports and
load, and solve the same file.

```sh
cargo build --release --locked -p rattle-cli
./target/release/rattle inspect examples/bracket/bracket.json --limit 100
./target/release/rattle validate examples/bracket/bracket.json
./target/release/rattle solve examples/bracket/bracket.json
```

For an [MCP server](../../docs/mcp.md) rooted at `examples`, call `study_open`
with `{"study_path":"bracket/bracket.json","solve":true,"request_key":"bracket-1"}`.
The `faces` tool can find the two seats by plane Z = 10 and normal (0, 0, 1),
and the thrust ring by plane Y = −15 and normal (0, −1, 0).

The [6061-T6 aluminium preset](../../docs/materials.md) models elastic bending.
The thrust acts uniformly into the front ring, equivalent to about 1.17 MPa.
Only the two seats are fixed. This idealizes a rigid fixture and leaves the
underside free. Bolt preload, friction and contact are outside this model.

* The collar centre is 74 mm above the underside. Expect a support reaction of
  **−1000 N in Y** and a reaction moment of **+74,000 N·mm in X** about (0, 0, 0).
  The [core summary](../../docs/inspection.md) uses node 0 as its moment origin.
  At (−46, 19, 14) mm this gives (60,000, 0, −46,000) N·mm of reaction moment.
* The model volume is about 122,463 mm³. On the 2.5 mm demo mesh the top of
  the collar moves about 0.374 mm. Look for higher stresses on either side of
  the window. The largest raw element von Mises stress was 98.64 MPa at
  (−17.43, 6.55, 31.94) mm.

The [standalone Rattle solver](../../docs/cli.md#check-the-standalone-rattle-solver)
also reproduced both peaks to the precision shown. To repeat that check on Apple
Silicon, use `examples/bracket/bracket.json` in the linked `deck` command.

## Check equilibrium independently

With Gmsh, uv and the release CLI above, run the
[optional check](../../tools/validation/bracket_equilibrium.py) on the demo or
use `--fine` for the bundled 0.66 mm study.

```sh
uv run tools/validation/bracket_equilibrium.py --cli target/release/rattle
uv run tools/validation/bracket_equilibrium.py --cli target/release/rattle --fine
```

The Python 3.12 script reads a temporary binary VTU with VTK. It locates the two seats and
the thrust ring by their dimensions and distributes 1,000 N by triangle area.
NumPy rebuilds every stress tensor from the displacement gradients in batches,
then checks strain energy, seat reactions and force balance at every node.
This tests the equations on the exported mesh. It cannot establish mesh convergence.

## Compare mesh sizes

In the desktop, open the loaded study and choose **Mesh**. Set the target
to 1.5 mm, the minimum to 0.75 mm and curvature samples to 48. Select
**Apply and mesh**, then **Keep assignments and mesh**. Verify the three
rings above and solve again. See [desktop checks](../../docs/desktop.md#keep-supports-and-loads-during-refinement)
or the [MCP refinement example](../../docs/mcp.md#refine-a-checked-cad-study).

The [optional test](../../crates/core/tests/bracket.rs) reads the study, checks
the selected rings and equilibrium, then repeats the solve on two finer meshes.

```sh
cargo test --locked --release -p rattle-core --test bracket -- --ignored --nocapture
```

Results with Gmsh 5.0.0, OpenCASCADE 8.0.1 and Rust 1.100.0 on Apple Silicon
are shown below. The minimum size is half the target spacing. Samples are per
full turn. Counts and field values can vary with the mesher.

| Target (mm) | Samples | Nodes | Tetrahedra | Peak motion (mm) | Ring mean Y motion (mm) | Web mean von Mises (MPa) |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 2.5 (demo) | 30 | 25,133 | 114,602 | 0.374259 | 0.244333 | 35.9434 |
| 1.5 | 48 | 96,426 | 490,958 | 0.397360 | 0.259444 | 37.1210 |
| 1.2 | 60 | 174,853 | 922,979 | 0.403914 | 0.263740 | 37.5226 |

For this single uniform load, twice the strain energy divided by 1000 N gives
the area-mean Y displacement of the ring. The web statistic weights each raw
element stress by volume, using tetrahedra with centres at 26 ≤ Z ≤ 38 mm.
This keeps the comparison away from the fixed edges, where local peaks can be
mesh-sensitive.

Relative to the finest row, the demo underestimates the two means by 7.36%
and 4.21%. The last refinement changes them by 1.63% and 1.07%. These figures
measure mesh sensitivity. They do not establish an error bound or safety margin.

For a larger check, [bracket-fine.json](bracket-fine.json) uses 0.66 mm
spacing, a 0.33 mm minimum and 109 samples per turn. On the [benchmark
system](../../docs/performance.md) it generated 926,883 nodes. Peak motion
was 0.413645 mm and the area-mean ring displacement was 0.270235 mm.
The same 1,000 N thrust produced another 2.4% change in the ring mean
relative to the finer value. Check this quantity against your required
tolerance before drawing a conclusion from the demo.

## Rebuild the STEP file

Run `python3 examples/bracket/generate.py` with Gmsh 5.0.0 on `PATH` or set
`RATTLE_GMSH` to its absolute executable path. The [generator](generate.py)
uses the Python standard library (tested with 3.9.6) and fixes the STEP metadata.
The checked-in STEP also passed the three-mesh test with Gmsh 4.15.2 and
OpenCASCADE 7.8.1.
