# Rattle FEA MCP · v0.1

`rattle-mcp` runs static, small-displacement solid studies locally. It uses the
same `rattle-core` study, mesher, load preparation, solver and export writers
as the native clients. It needs no desktop, display, account or listening port.

## Connect a client

Open a terminal in the [extracted build](build.md). Start with the bundled
`examples` folder, or replace it with an existing directory containing only
files the agent may read and write. Quote paths with spaces, like `"My Studies"`.

| Terminal | Command |
| --- | --- |
| macOS or Linux | `./rattle-mcp --print-config --root examples` |
| Windows PowerShell | `.\rattle-mcp.exe --print-config --root examples` |

`--print-config` checks the directories, prints one [JSON configuration](../examples/mcp/client.json)
with absolute paths and exits. It creates no folders and changes no settings.
Review the output and add the `rattle-fea` entry under `mcpServers` in your
client's stdio settings. If the client has separate fields, use `command`
and enter each item in `args` as its own argument. The client launches the
server without `--print-config` to handle newline-delimited requests.

Repeat `--root` for more directories, for example
`--root "My Studies" --root "Shared CAD"`. The server resolves relative
study paths against the first root. Without `--root`, the current working
directory is the only root. The printed configuration records its absolute
path so the client can launch the server from another folder.

From a source checkout, build with stable Rust and Cargo (tested with 1.100.0).
Run these commands from the repository root. In PowerShell, use
`.\target\release\rattle-mcp.exe` for the executable.

```sh
cargo build --release --locked -p rattle-mcp
./target/release/rattle-mcp --print-config --root examples
```

Blocks work with the executable alone. For STEP and STL, follow the
[Gmsh installation guide](install-gmsh.md). The core finds that installation
automatically. To use another [compatible Gmsh CLI](cad.md), set the child
process environment variable `RATTLE_GMSH` to its absolute executable path.
Import tests used Gmsh 4.15.2 and 5.0.0 on Apple Silicon.

### Check the connection

The [Python example](../examples/mcp/axial.py) uses the official MCP SDK 2.4.1
and a temporary workspace. It checks extension, stress and reaction with a
relative tolerance of 10⁻⁶. Python is optional. These example commands used
Python 3.12 and uv 0.13.5.

```sh
uv run examples/mcp/axial.py target/release/rattle-mcp
uv run examples/mcp/axial.py target/release/rattle-mcp --mode legacy
uv run examples/mcp/axial.py target/release/rattle-mcp --mode 2026-07-28
```

For a complete geometry-driven example, the [drilled plate](../examples/mcp/plate.py)
opens STEP, finds both end faces by plane, area and normal, checks the load,
solves and probes the support and the most highly stressed element. It uses
the [local Gmsh installation](install-gmsh.md). It writes no files.

```sh
uv run examples/mcp/plate.py target/release/rattle-mcp
```

The [bracket example](../examples/mcp/bracket.py) starts from raw STEP. It
picks the two bolt seats and the front ring by point and normal, checks that
the bore center is empty and previews a 1 kN thrust. It verifies the reaction,
checks the ring's mean Y motion against strain energy and looks up the full
stress tensor at the peak on a Z = 32 mm cut.

```sh
uv run examples/mcp/bracket.py target/release/rattle-mcp --output bracket-run
./target/release/rattle-desktop bracket-run/loaded.json --solve
```

Choose a new directory for `--output`. Keep the copied STEP file with the
saved study. Omit the option for a temporary workspace.

## Solve in one call

Call `study_open` with these arguments.

```json
{"preset":"axial_bar","solve":true,"request_key":"bar-1"}
```

This verification case fixes the minimum X face of a 100 × 10 × 10 mm bar
and spreads +1,000 N over the opposite face. Its Young's modulus is 200,000 MPa
and Poisson ratio is zero. Expect 0.005 mm extension, 10 MPa axial stress and
−1,000 N X reaction. Use the returned `study_id`, `revision` and `job_id` as
opaque references. The example IDs below are placeholders.

If `state` is `running`, call `job` with `{"request_key":"bar-1","wait_ms":500}`
until it finishes. On success, `summary` includes the backend, solve time,
iterations, relative residual and tolerance, [force and moment balances](inspection.md),
yield ratio, strain energy, displacement and von Mises peaks, their IDs and
undeformed locations, and the signed vector or tensor there.
`summary.max_von_mises_restrained_vertices` counts the [restrained vertices
of the peak element](inspection.md#restraints-at-the-peak) (0–4) for that job.
Use `probe` for a face check or `results` for individual records.

### Start a STEP solve from known points

With the server rooted at `examples`, this `study_open` fixes both bolt seats
on the [filleted bracket](../examples/bracket/README.md) and applies 1 kN to
the front ring. No STEP tags are needed.

```json
{
  "geometry":{"kind":"step","path":"bracket/bracket.step"},
  "material":"Aluminium 6061-T6",
  "mesh":{"size_mm":2.5,"min_size_mm":1.25,"curvature_samples":30},
  "constraints":[
    {"face":{"point_mm":[-52,6,10],"normal":[0,0,1]},"lock":[true,true,true]},
    {"face":{"point_mm":[40,6,10],"normal":[0,0,1]},"lock":[true,true,true]}
  ],
  "loads":[{"kind":"force","face":{"point_mm":[-17,-15,74],"normal":[0,-1,0]},"total_n":[0,1000,0]}],
  "solve":true,"request_key":"bracket-1"
}
```

Check `resolved_faces` for each inline pick, for example
`{"field":"loads[0].face","id":"step:36"}`. Poll `job` if running. If the
solve fails during `study_open`, the picks appear in `error.resolved_faces`.

To **review before solving**, omit `solve` and `request_key`. Check the three
IDs with `faces`, confirm `applied_n` is approximately `[0,1000,0]` and review
warnings. Then call `solve` with the returned `study_id` and `expected_revision`
set to the reviewed revision.

## Tools

| Tool | Purpose |
| --- | --- |
| `materials` | List named material presets and their numeric properties. |
| `study_open` | Mesh a preset, explicit geometry or saved study. Optionally start a solve. |
| `study_inspect` | Get current setup, mesh quality, counts, bounds, integrated load and warnings. |
| `faces` | Find face IDs with geometric filters and exact match counts. |
| `study_edit` | Preview or commit validated settings, supports and loads together. |
| `solve` | Start or reuse a solve for one revision. |
| `job` | Poll, wait briefly or request cancellation by job ID or request key. |
| `probe` | Find extrema, IDs, locations and optional area or volume means. |
| `section` | [Cut through a solid](sections.md) to measure area, stress and integrated traction. |
| `results` | Page nodes, elements, support reactions, boundary triangles or warnings. |
| [`view`](#inspect-a-surface-or-result) | See the exterior, highlight a face or inspect a solved surface or [section](#see-inside-a-solid) in a PNG. |
| `write` | Save a study or stream a completed job to VTU or CSV. |
| `study_close` | Release a study, its jobs and request keys. Save first. |

## Build and verify a study

Choose one source for `study_open`. With no source the default is `cantilever`.
Supply setup fields in the same call to override defaults.

| Source | Arguments |
| --- | --- |
| Preset | `{"preset":"cantilever"}`, `{"preset":"axial_bar"}` or `{"preset":"blank"}` |
| Block from the origin | `{"geometry":{"kind":"block","size_mm":[100,10,10]}}` |
| Single STEP solid | `{"geometry":{"kind":"step","path":"part.step"},"mesh":{"size_mm":2}}` |
| Closed STL in inches | `{"geometry":{"kind":"stl","path":"part.stl","scale_to_mm":25.4}}` |
| Saved core study | `{"study_path":"bar.json","solve":true,"request_key":"reopened-1"}` |

STEP uses the declared length unit and converts to mm. STL requires an
explicit positive `scale_to_mm`, such as 1 for mm. Check the returned bounds
and volume. An explicit geometry or the blank preset starts without supports
or loads. `ready:false` means the mesh is available for inspection.
`ready:true` means the core accepted the setup. Check convergence after solving.

Use `study_inspect` with `{"study_id":"STUDY"}` to get the current revision.
The default preview includes up to four constraints and four loads. Add
`section` equal to `constraints`, `loads`, `warnings`, `nodes`, `elements` or
`facets` to page the full setup and mesh, even before solving.

### Select by geometry

For the block above, find the loaded end with `faces`.

```json
{
  "study_id":"STUDY","expected_revision":1,
  "plane":{"axis":"x","at_mm":100},"tolerance_mm":0.001,
  "normal":[1,0,0],"normal_tolerance":0.000001,
  "min_area_mm2":99.99,"max_area_mm2":100.01,"expect_count":1
}
```

The result includes the ID, zero-based face index, area, center, bounds,
a point on the surface, triangle count and area-weighted mean outward normal.
For a direct pick use **the full string ID**. Blocks have `x-`, `x+`,
`y-`, `y+`, `z-`, `z+`. For CAD use the IDs returned for that mesh.

`study_open` and `study_edit` also accept a filter object in `face` for
constraints, forces and pressures. Include at least one of `point_mm`,
`plane`, `center_mm`, `normal`, `id`, `min_area_mm2` or `max_area_mm2`.
Each must match exactly one face on the resulting mesh. Omit `expect_count`
and paging fields. A miss or ambiguity returns `face_count` with the row in
`field`, `observed` and up to six `candidate_ids`. Up to 16 inline picks can
be mixed with IDs across both arrays per call. Dry runs also report
`resolved_faces`. Saved studies keep concrete IDs and CAD face checks.
`mesh.face_sizes` needs IDs before meshing.

Filters combine with AND. Optional `id` tests equality. Plane tests cover
the entire face. `center_mm` and `normal` compare components individually.
Length and normal tolerances default to 10⁻⁶. A curved face can have a short
or zero mean normal. `expect_count` applies before pagination. A mismatch
returns the observed count and up to six candidate IDs.

Use `point_mm:[x,y,z]` inline, in `faces` or in `expect_faces` to pick a face
at a known location. A face matches if the shortest Euclidean distance to any of its
undeformed mesh triangles is at most `tolerance_mm` (default 10⁻⁶ mm).
An edge or vertex can match several faces. Aim inside the face.

Each `faces` row includes a `point_mm` sample at the centroid of one of the
face's undeformed mesh triangles, in mm. Pass it back to `faces` with
`expect_count:1` and compare the ID. Another face within `tolerance_mm` can
still match, especially on thin parts.

`sample_facet_id` identifies that triangle and `sample_element_id` identifies
the tetrahedron that owns it. Both IDs start at zero. Use them with a job
solved for the same `study_id` and `revision` as the `faces` response.
For example, if the `x+` row of `axial_bar` reports facet 79 and element 114,
these `results` calls read the triangle and its owner.

```jsonl
{"job_id":"JOB","table":"facets","ids":[79]}
{"job_id":"JOB","table":"elements","ids":[114]}
```

The facet's `face_id` and `owner_element_id` confirm the mapping. For the
adjacent tetrahedron's raw stress in MPa, the second call alone is enough.
Using the ID avoids roundoff that can put a boundary coordinate just outside
the solid on a sloping triangle. Recheck the face and get fresh sample IDs
after remeshing.

For the [STEP bracket](../examples/bracket/README.md), root the server at
`examples` and call `study_open` with `{"study_path":"bracket/bracket.json"}`.
This `faces` call picks the flat metal on the front ring (`step:36`).

```json
{"study_id":"STUDY","point_mm":[-17,-15,74],"expect_count":1}
```

The ring center `[0,-15,74]` is in the hole and matches zero faces. On curves,
allow for the gap between the CAD surface and its flat triangles. On this
mesh, `"point_mm":[13,0,74],"tolerance_mm":0.1` picks the bore wall (`step:38`).

### Inspect a surface or result

Call `view` when a picture helps. It renders in memory without a display,
network access or file writes. For the exterior, use the current study ID
and revision for geometry, or a successful job ID and field for results.

| What to inspect | Arguments |
| --- | --- |
| Undeformed geometry | `{"study_id":"STUDY","expected_revision":1}` |
| Bracket ring selected above | `{"study_id":"STUDY","expected_revision":1,"face":"step:36","direction":"y-"}` |
| Raw von Mises stress | `{"job_id":"JOB","field":"von_mises_mpa"}` |
| Displacement magnitude with motion enlarged 20 times | `{"job_id":"JOB","field":"displacement_mm","deformation_scale":20}` |

`direction` places the camera at `iso` (default, +X −Y +Z), `x+`, `x-`,
`y+`, `y-`, `z+` or `z-`, looking toward the part. For example, use `z+`
to look through the drilled plate. Only visible portions of the chosen
face turn orange. If `face_visible` is false, try another direction.
Confirm the ID, normal and area with `faces` before applying a load.

The job keeps its solved mesh and revision after edits. Stress uses the
owning tetrahedron's constant value in MPa. Displacement interpolates nodal
magnitudes in mm. `range` gives the full solution's [minimum, maximum],
including hidden values. The blue-to-red `legend_range` extends to zero for
nearly uniform fields to avoid exaggerating numerical noise. Use `probe`
for exact values and locations. `deformation_scale` changes the displayed
positions only. Use 0 for undeformed (default), 1 for true motion, or a
factor up to 1,000,000. Large factors can fold the displayed surface.

The first content block mirrors the metadata as JSON text, including
IDs, revision, field, direction, deformation scale, pixel dimensions and
`mm_per_pixel` in the projection plane. The second is an MCP `image` block
with `mimeType` of `image/png` and base64 `data`. Only this block carries the
PNG (at most 800 × 704 pixels and 512 KiB before base64). The 32 KiB text
limit still applies. For `invalid_view` or `view_limit`, try a different
direction, smaller deformation or coarser mesh. Errors carry no image.

### See inside a solid

Pass a successful job ID and a `section` plane to `view`. For example, on the
solved [drilled plate](../examples/plate.json), the end face hides the bore.
This cut at X = 20 mm shows two strips of material separated by the bore.

```json
{"job_id":"JOB","section":{"axis":"x","at_mm":20}}
```

The PNG shows only the triangles where the undeformed tetrahedra cross the
plane. Voids stay empty. Each triangle takes its element's raw von Mises
stress in MPa. Omit `face`, `direction` and `deformation_scale`. The only
optional field is `"field":"von_mises_mpa"`.

- `range` gives the minimum and maximum **on the cut**. Like the desktop
  inspector, `legend_range` runs from zero to the cut maximum. Check the
  scale before comparing colors across cuts.
- `section` echoes the plane. `area_mm2`, `element_count` and `facets` match
  the area, element count and triangle count from the [numeric section
  query](sections.md#query-the-same-section-through-mcp). Use that query
  for exact extrema and forces. A pixel can miss a small feature.
- X, Y and Z cuts use cameras `x+`, `y-` and `z+` respectively. The positive
  axes pointing right and up are Y/Z, X/Z and X/Y. The center of the cut's
  bounds in world coordinates (`center_mm`) maps to `center_px` measured
  from the PNG's top-left corner. Use `mm_per_pixel` along both axes.
  To check a location, pass its XYZ coordinates to [`results` with
  `point_mm`](#read-individual-records). A point in a void has no owners.

### Apply a checked batch

This `study_edit` previews a change to the example block. Use the actual IDs
found above. Replay with `dry_run:false` and the same expected revision to
commit. The default is to commit.

```json
{
  "study_id":"STUDY","expected_revision":1,"dry_run":true,
  "mesh":{"size_mm":2.5},
  "material":{"name":"Verification","young_mpa":200000,"poisson":0,"density_kg_m3":7850},
  "expect_faces":[
    {"id":"x-","plane":{"axis":"x","at_mm":0},"expect_count":1},
    {"id":"x+","plane":{"axis":"x","at_mm":100},"expect_count":1}
  ],
  "constraints":[{"face":"x-","lock":[true,true,true]}],
  "loads":[{"kind":"force","face":"x+","total_n":[1000,0,0]}]
}
```

- `material` accepts an exact name from `materials` or a complete object.
  Optional `yield_mpa` is a reference value for a linear analysis.
- Mesh and solver objects patch existing fields. Explicit block cell
  counts `divisions:[nx,ny,nz]` override spacing. Setting `size_mm` alone
  clears previous divisions. Use `null` to clear `divisions` or `min_size_mm`.
  On STEP and STL, `min_size_mm` limits the smallest spacing the mesher
  targets. The finished mesh can have shorter edges than `min_size_mm` and
  longer edges than `size_mm`. Read `mesh.min_edge_mm` and `mesh.max_edge_mm`
  after each remesh to check the actual range.
  [CAD sizing](cad.md) also supports `curvature_samples`, `feature_angle_deg`
  and `optimize`. Each mesh is capped at `max_nodes`, at most 1,000,000.
  When a request exceeds the cap, `mesh_error` reports `stage`, `max_nodes`
  and `observed_nodes`. Counts are exact for `block`, `surface` or `volume`.
  Preflight checks (`preflight`, `face_sizes`) return a null count because
  the mesh does not yet exist. Use the hint to adjust spacing and retry the
  same revision. A failed edit leaves the previous mesh intact.
- If a flat STL seat and its fillet share one face, try
  `"mesh":{"split_stl_planes":true}` on `study_open` or `study_edit`.
  This [STL-only option](cad.md#separate-flat-stl-patches) defaults to false.
  Switching it on or off can renumber faces. Clear `constraints` and `loads`
  with `[]`, then use `faces` with
  `point_mm` and `expect_count:1` to check the area and normal before reselecting.
- On STEP and STL, `study_open` and `study_edit` accept [local sizes](local-sizing.md)
  for up to 32 distinct faces. For example, add
  `"face_sizes":[{"face":"step:7","size_mm":0.5,"distance_mm":4}]` to `mesh`
  to target 0.5 mm on that face and return to the global size 4 mm away.
  Supply the entire list to replace it or `[]` to clear it. Changing the STL
  feature angle or `split_stl_planes` clears inherited sizes unless you
  supply a replacement list.
  Local sizing disables Gmsh’s automatic boundary size propagation, so
  unselected areas can be coarser. Recheck them with `faces`.
- Constraints and loads replace their respective arrays. Each accepts up to
  256 entries. Supply both when starting from a blank setup or clearing it.
  `lock` follows global X, Y, Z. A force is the total in N distributed over
  **one** face by area. Positive pressure acts inward in MPa. Other load
  examples are `{"kind":"pressure","face":"x+","mpa":2}` and
  `{"kind":"gravity","acceleration_m_s2":[0,0,-9.80665]}`.
- `solver.relative_tolerance` ranges from 10⁻¹⁴ to 10⁻². Set a positive
  `solver.max_iterations`. Review the integrated `applied_n` and warnings.
- Up to 16 `expect_faces` checks run on the candidate mesh. A failed edit
  leaves the study unchanged. A successful change increments the revision
  once. A dry run or identical edit keeps it unchanged. On
  `revision_conflict`, inspect again before retrying.
- Remeshing a loaded STEP/STL model requires explicit constraints and loads,
  including when changing settings on reopen. To rediscover faces, clear
  both arrays with `[]` and query `faces` again. Recheck IDs whenever the
  source, STL classification settings or mesher version changes.

### Refine a checked CAD study

On the same open study, use `study_inspect` to get the current revision and
the **complete** constraint and load arrays. Page the sections if needed.
Verify the selections with `faces`, then send both arrays again in
`study_edit`, including any gravity load. The server checks previously
selected faces against the refined mesh. Use `expect_faces` to verify the
landmarks you care about on that mesh as well.

For the [thrust bracket](../examples/bracket), after confirming the two
seats and front ring, preview the next mesh with the following arguments.
Replace the study ID and revision with the current values.

```json
{
  "study_id":"STUDY","expected_revision":1,"dry_run":true,
  "mesh":{"size_mm":1.5,"min_size_mm":0.75,"curvature_samples":48},
  "constraints":[
    {"face":"step:16","lock":[true,true,true]},
    {"face":"step:21","lock":[true,true,true]}
  ],
  "loads":[{"kind":"force","face":"step:36","total_n":[0,1000,0]}],
  "expect_faces":[
    {"id":"step:16","center_mm":[-46,0,10],"tolerance_mm":0.01,"normal":[0,0,1],"expect_count":1},
    {"id":"step:21","center_mm":[46,0,10],"tolerance_mm":0.01,"normal":[0,0,1],"expect_count":1},
    {"id":"step:36","plane":{"axis":"y","at_mm":-15},"normal":[0,-1,0],"expect_count":1}
  ]
}
```

Check the mesh, warnings and applied force of `[0,1000,0]` N. Commit with
`dry_run:false` and the same expected revision. Recheck the faces on the
returned revision before solving with a new request key. If a selection
fails, inspect and reselect it before proceeding.

## Jobs and retries

`solve` requires the current revision, for example
`{"study_id":"STUDY","expected_revision":2,"request_key":"pull-2","wait_ms":0}`.
A worker solves an immutable snapshot. The server processes commands in order
and runs one solver at a time. A different solve while busy returns the active
job ID. New edits leave retained older results tied to their original revision.

- `study_open` with `solve:true` and `solve` wait up to 250 ms by default
  after setup. `job` returns immediately by default. Use `wait_ms` from 0 to
  1,000. Meshing, preparation and file export are synchronous.
- Poll `job` by **one** of `job_id` or `request_key`. Running jobs report
  iteration and relative residual when available. `cancel:true` requests
  cancellation. Wait for `cancelled` if the state is `cancelling`.
  Only `succeeded` exposes results. Solver failures return a tool error with
  the job ID, revision and diagnostic.
- On timeout, retry with the same key and arguments. Only `wait_ms` may
  change. A different input yields `key_conflict`. A keyed retry refers to the
  original snapshot even after edits. Use a fresh key after cancellation or
  failure. Repeated solves of the same running or successful revision share
  a job even without a key.
- IDs, revisions and caches are process-local. Save before exit. Up to 16
  studies totaling 2,000,000 nodes can be open. The cache keeps up to 16
  jobs totaling 2,000,000 nodes, dropping the oldest finished jobs first.
  Evicted keys return an error instead of silently resubmitting. Up to 256
  keys are retained until `study_close` or exit. Closing a study requires
  `study_id` and `expected_revision`, and all its jobs must have stopped.

### Changing loads on one mesh

Keep the study open, change `loads` with `study_edit`, then solve the returned
revision with a fresh request key. For each new load case the core checks
the material, solver options, face selections and forces. With the same
immutable mesh, identical support assignments and zero net gravity, the core
can reuse the earlier topology and rigid-motion checks. It integrates the new
surface loads in the original order. The worker uses the validated boundary
from that revision. Its `summary.solve_seconds` excludes the time spent in
`study_open` or `study_edit`.

The server can keep **one** sparse stiffness matrix and its preconditioners
across jobs. Reuse requires the same mesh allocation, identical locks on all
three axes at every node and bit-identical Young's modulus and Poisson's ratio.
Each changed revision starts from zero displacement and recomputes convergence,
reactions, stress and warnings with its own inputs. Previous results and retries
stay pinned to their jobs.

The default budget is **96 MiB per server**. For repeated loads on a
[large STEP mesh](performance.md#fine-bracket-with-a-larger-cache), set
`--operator-cache-mib` to a whole number from 0 to 2048 when launching the
server. Zero disables retention between solves. To print a client configuration
with a 2 GiB budget, run
`./rattle-mcp --root examples --operator-cache-mib 2048 --print-config`.
The printed arguments include the budget only when you supply it.

The budget covers the matrix and factors, including spare vector capacity.
It reserves no memory up front. Allow extra RAM for meshes, solve workspace
and completed results. The worker releases operators that exceed the budget
and all block-grid operators before recovering stress.
Starting a new solve for another study replaces the slot. Closing the owner,
remeshing, changing locks or elastic constants, or clearing the setup discards
it. Failed and cancelled solves leave it empty. A dry run, rejected edit
or cancelled remesh leaves the committed revision and its setup intact.

### Plot solver convergence

Call `job` with `trace:true` during a solve or after it finishes. For example,
to graph the verification bar, use `{"request_key":"bar-1","trace":true}`.
You can also use `{"job_id":"JOB","trace":true,"wait_ms":500}`. Only `job`
accepts this option. Omit it for a compact status or summary.

Plot each `trace` entry's `relative_residual` against `elapsed_ms` or
`iteration`. Time starts when the worker begins, includes solver setup and
can include fractions of a millisecond. The array is empty until the first
solver callback. Iterations increase strictly, but residuals can rise.
On success the last point gives the completion time and the independently
checked `summary.relative_residual` at `summary.iterations`.

Replace the graph on each poll. The server keeps up to 128 samples per job,
including the first and latest. When it drops intermediate points to stay
within that limit, `trace_downsampled` is true. Cancelled jobs keep the
samples collected so far. For `solve_failed`, read `error.trace` and
`error.trace_downsampled` alongside the diagnostic.

## Inspect numbers and export

Use `probe` with `{"job_id":"JOB","field":"ux_mm","face":"x+"}`.
Omit `face` for global extrema. The result names the table and returns
`min` and `max`, each with `value`, `id` and `xyz_mm`. Ties use the lowest
ID. Face queries use distinct boundary nodes or adjacent tetrahedra.

| Probe fields | Values |
| --- | --- |
| `displacement_mm`, `ux_mm`, `uy_mm`, `uz_mm` | Magnitude or signed nodal displacement |
| `reaction_n`, `rx_n`, `ry_n`, `rz_n` | Magnitude or signed reaction at restrained nodes, plus vector sum `resultant_n` |
| `von_mises_mpa`, `xx_mpa`, `yy_mpa`, `zz_mpa`, `xy_mpa`, `yz_mpa`, `zx_mpa` | Raw constant stress in each tetrahedron, located at its centroid |
| `principal_max_mpa`, `principal_mid_mpa`, `principal_min_mpa` | Largest, middle or smallest principal stress per element in MPa, tension positive |
| `strain_xx`, `strain_yy`, `strain_zz` | Signed normal strain per element, dimensionless (mm/mm) |
| `gamma_xy`, `gamma_yz`, `gamma_zx` | Engineering shear strain per element, dimensionless (γxy = 2εxy) |

### Get weighted means from the same job

Set `include_means:true` on a displacement or element probe to get all four
means alongside the usual extrema. For example, on the solved
[STEP bracket](../examples/bracket/README.md), probe the loaded ring.

```json
{"job_id":"JOB","face":"step:36","field":"uy_mm","include_means":true}
```

- `mean_displacement_mm` is the signed [X, Y, Z] vector. Read index 1 for Y.
  The demo ring moves about +0.244 mm in Y. For this single uniform load,
  compare with `2 * summary.strain_energy_n_mm / 1000`. The `displacement_mm`
  field still uses magnitudes for its extrema. No mean magnitude is reported.
- `mean_stress_mpa` gives the signed raw stress components `xx`, `yy`, `zz`,
  `xy`, `yz`, `zx` in global axes, with tension positive.
- `mean_strain` uses the same keys for dimensionless strain, with engineering
  shear (γxy = 2εxy). The job's homogeneous linear material law converts
  mean stress to mean strain.
- `mean_von_mises_mpa` averages each tetrahedron's raw von Mises stress.
  This can differ from von Mises stress calculated from `mean_stress_mpa`.
- With `face`, the weight is undeformed triangle area. Each triangle contributes
  the average of its three nodal displacement vectors and its owner's raw
  stress. All matching triangles count, even when they share an owner. The
  response includes their total `area_mm2`.
- Omit `face` to weight by undeformed tetrahedron volume and get `volume_mm3`.
  Each tetrahedron contributes the average of its four nodal vectors and its
  own raw stress. Both rules integrate the linear displacement field
  exactly on the mesh. Check mesh refinement separately.

For an axial check, use `{"job_id":"JOB","field":"zz_mpa","include_means":true}`.
If all Z reactions act at one end and the only load is a signed Z force
`F` on the opposite end at distance `L` in mm, compare `mean_stress_mpa.zz`
with `F * L / volume_mm3`. Use the meshed volume, including for a part with a bore.
Read `mean_strain.zz` for the axial strain, which includes the effect of
transverse stresses through Poisson's ratio.

The option defaults to false. It leaves `count`, `min` and `max` tied to the
requested field's distinct IDs. Reaction probes sum nodal forces in
`resultant_n` and reject `include_means:true`.

### Read individual records

Use `results` with `{"job_id":"JOB","table":"elements","offset":0,"limit":8}`
or request exact IDs with `{"job_id":"JOB","table":"nodes","ids":[0,1,7]}`.
IDs start at zero. Exact IDs are sorted and deduplicated. A face filter
restricts membership. IDs outside the selected table or face are rejected.

| Table | Contents |
| --- | --- |
| `nodes` | Reference coordinates, fixed axes, applied forces, signed displacement, magnitude and reaction |
| `elements` | Four node IDs, centroid, `stress_mpa`, `von_mises_mpa`, `principal_mpa` [max, middle, min] and `engineering_strain` with the same six component names as stress |
| `reactions` | Node records with at least one restrained axis |
| `facets` | Exterior triangle node IDs, face ID and owner element ID |
| `warnings` | Job warnings, each capped at 4 KiB with a truncation flag |

To sample inside the solid, pass `point_mm` in undeformed XYZ coordinates
on the job's mesh. Use `table:"elements"` and omit `face` and `ids`. This
point on the `axial_bar` job has about +0.00215 mm of X displacement.

```json
{"job_id":"JOB","table":"elements","point_mm":[43,2,1]}
```

The page echoes `point_mm`. Each containing tetrahedron keeps its original
`centroid_mm` and fields, plus `barycentric_weights` in `node_ids` order and
`point_displacement_mm`, the signed XYZ displacement interpolated from those
four nodes. On a shared face, edge or vertex, read all owners in element ID
order. Stress and strain can differ between them. A point outside the mesh
or in a hole returns `total:0`. The query never snaps to nearby material.

All pages return `total`, `offset`, `rows` and `next_offset`. Repeat the
same query with `offset` set to `next_offset` until it is null. Solved element
pages default to 6 rows, other pages to 8. The maximum is 128 rows.
A 24 KiB row budget can shorten any page. The structured
tool response limit is 32 KiB. Summary warning samples include up to three
entries of 160 UTF-8 bytes with a count and truncation flag.

Use `write` for full files. Choose a new filename in an existing directory.
The returned byte count is for the published file.

| Output | Arguments |
| --- | --- |
| Study JSON | `{"format":"study_json","study_id":"STUDY","expected_revision":2,"path":"bar.json"}` |
| ASCII ParaView grid | `{"format":"vtu","job_id":"JOB","path":"bar.vtu"}` |
| Binary ParaView grid | `{"format":"vtu_binary","job_id":"JOB","path":"bar-fast.vtu"}` |
| Nodal CSV | `{"format":"nodes_csv","job_id":"JOB","path":"nodes.csv"}` |
| Element CSV | `{"format":"elements_csv","job_id":"JOB","path":"elements.csv"}` |

Both VTU formats include the [same fields and mesh order](cli.md#read-and-export-a-solution).
Use `vtu_binary` to stream raw, uncompressed arrays at full precision.

The study file is the core `Study` JSON with no server wrapper or result
arrays. Reopening creates a new ID at revision 1. CAD files remain external.
A relative CAD reference resolves from the JSON file's directory. The server
saves relative references below that directory and authorized absolute paths
otherwise. A private copy pins geometry while a study is open. If the original
changes, saving fails until the source is restored or reopened.

For CAD, `study_json` includes [geometric checks](cad.md#saved-face-checks)
for supports, surface loads and local mesh sizes. If a saved ID now describes
a different surface, `study_open` returns `reselect_faces` before starting a
solve. Reopen for inspection with
`{"study_path":"bar.json","constraints":[],"loads":[]}`. If the study also
has stale local sizes, include `"mesh":{"face_sizes":[]}`. Query `faces`,
apply the confirmed setup with `study_edit` (including any gravity load),
then save a new study. Editing a force magnitude alone keeps its face check.

Other relative paths use the first root. Absolute paths must fall inside an
authorized root. Parent traversal, symlinks, Windows reparse points, special
files and mismatched extensions are rejected. Only `overwrite:true` allows
replacing a regular file. Files are staged in the destination directory and
published individually after successful writing. JSON inputs are limited to
1 MiB and imported CAD to 512 MiB. Keep private geometry and exports out of Git.

## Protocol and verification

Follow the [2026-07-28 stdio binding](https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/stdio).
Every request is one UTF-8 JSON-RPC 2.0 line of at most 1 MiB including the
newline. Stdout carries only protocol frames. Diagnostics use stderr. Close
stdin to exit. Modern requests carry the [per-request metadata](https://modelcontextprotocol.io/specification/2026-07-28/basic)
even after discovery.

```jsonl
{"jsonrpc":"2.0","id":1,"method":"server/discover","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}}}}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"study_open","arguments":{"preset":"axial_bar","solve":true,"request_key":"bar-1"},"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}}}}
```

Discovery is optional. Modern results include `resultType:"complete"`.
An unsupported version returns `-32022` with supported versions. The
[legacy handshake](https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle)
supports `2025-11-25` and `2025-06-18` via `initialize` followed by
`notifications/initialized`. Both modes support `tools/list` and `tools/call`.
A `progressToken` in `params._meta` opts a waiting request into solver
progress notifications. Send `notifications/cancelled` with the original
JSON-RPC ID in `params.requestId` to suppress the reply. During meshing,
this also stops that request's Gmsh process and discards the candidate
study or revision. You can send another request immediately. To stop a
background solve that has already started, use `job` with `cancel:true`.

[Tool results](https://modelcontextprotocol.io/specification/2026-07-28/server/tools)
mirror `structuredContent` as JSON text. On `isError:true`, inspect
`error.code`, `error.message`, `error.hint` and any conflict or field details.
Malformed protocol requests and unknown tools use JSON-RPC errors.

```sh
cargo test --locked -p rattle-mcp
cargo test --locked -p rattle-mcp --test analysis imported_bar -- --ignored
cargo test --locked -p rattle-mcp --test point_faces -- --ignored
cargo test --locked -p rattle-mcp --test inline_faces -- --ignored
cargo test --locked -p rattle-mcp --test means -- --ignored
cargo test --locked -p rattle-mcp million_node -- --ignored
```

The first command launches real stdio processes for both protocol versions,
including retries, cancellation, numeric checks and file safety. The bar and
bracket tests require Gmsh. The final opt-in checks solve a million-node block
and check bounded pages at both ends of the result tables.

The optional [SDK image check](../crates/mcp/tests/sdk_view.py) exercises
both auto and legacy mode. With `--million` it reports five round trips per
view after solving, including stdio and SDK handling. The Rust image tests
decode the PNGs and check pixels. The ignored plate tests need Gmsh.

```sh
uv run crates/mcp/tests/sdk_view.py target/release/rattle-mcp
uv run crates/mcp/tests/sdk_view.py target/release/rattle-mcp --million
cargo test --locked -p rattle-mcp --test view -- --include-ignored
```
