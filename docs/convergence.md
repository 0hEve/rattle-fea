# Bending and pressure convergence

The [integration tests](../crates/core/tests/convergence.rs) exercise two cases from
the [verification plan](verification-plan.md). Both use the public mesh builder,
load preparation and solver. The beam uses a Cartesian grid. The cylinder goes
through STEP import and the unstructured solver.

## Reproduce the checks

Run from the repository root with the solver and mesh backends present. The
cylinder needs the native Gmsh CLI with OpenCASCADE on PATH or its absolute
executable path in `RATTLE_GMSH`. The beam runs without Gmsh.

```sh
cargo test --release -p rattle-core --test convergence cantilever -- --ignored --nocapture
cargo test --release -p rattle-core --test convergence thick_cylinder -- --ignored --nocapture
```

The full runs are opt-in because the beam reaches 1,244,160 tetrahedra and
the cylinder calls an external program. Ordinary `cargo test` checks the arc
sampler against two tetrahedra with a known linear displacement field and a
stress jump. To run all three checks together, use
`cargo test --release -p rattle-core --test convergence -- --include-ignored --nocapture --test-threads=1`.

## What must pass

Each case halves the target spacing twice. For every reported field, both
`|fine − reference| / |reference|` and `|fine − middle| / |reference|` must be
at most **2% for displacement** or **5% for stress**. Local stresses can vary
between meshes, so the comparisons use fixed physical sections.

At each level, the test checks the applied resultant and the reported free
equation residual against the requested tolerance (default `1e-8`). It also
sums the applied nodal forces and reactions about the origin. Net force must
be at most `1e-5 F`, and net moment at most `1e-5 F L`, where `F` sums the
magnitudes of the applied nodal forces and `L` is the largest model span.

### Cantilever

The 150 × 5 × 2.5 mm beam has `E = 70,000 MPa` and `ν = 0`. Clamp the
x = 0 face and distribute −5 N in y over the x = 150 mm face. Use
180 × 6 × 3, 360 × 12 × 6 and 720 × 24 × 12 cells.

- Average tip displacement by area, integrating the linear displacement
  on each end triangle. Euler–Bernoulli theory gives `−5 L³ / (3 E I)`
  with `I = 2.5 × 5³ / 12 mm⁴`.
- At x = 75 mm, integrate raw axial stress over the upper half of the section
  (2.5 ≤ y ≤ 5 mm). Both sides of the cut contribute equal area. The mean
  distance from the neutral axis is 1.25 mm, giving
  `5 × (150 − 75) × 1.25 / I = +18 MPa` in tension.

The beam estimates neglect shear deformation and local end effects. Linear
tetrahedra can be too stiff on coarse grids, even with a small solver residual.

### Thick quarter-cylinder

Gmsh exports the [original geometry](../examples/verification/quarter-cylinder.geo)
to a temporary STEP file. Each import identifies the faces from their bounds
and outward normals, then uses their IDs. The radii are 5 and 20 mm, the
height is 5 mm, `E = 1,000 MPa` and `ν = 0.3`. Restrain only normal motion on
x = 0, y = 0 and both z ends. Apply +1 MPa inward pressure on the bore and
leave the outer wall free. The resultant on the solid is (+25, +25, 0) N.
Target sizes are 2, 1 and 0.5 mm with 20, 40 and 80 curvature samples per
circle. The test checks that the bore rim gains edges.

Sample the quarter arc at r = 10 mm, z = 2.5 mm using 8,192 equal angular
midpoints. Each point must lie in a tetrahedron. Interpolate nodal displacement
with barycentric coordinates and project the raw element stress into radial
and hoop directions, including xy shear. Repeating with 4,096 points must
change each mean by at most one tenth of its allowed error.

For plane strain, Lamé’s solution has `A = 1/15 MPa` and `B = 80/3 MPa mm²`.
Radial stress is `A − B/r²`, hoop stress is `A + B/r²` and outward displacement
is `(1 + ν) ((1 − 2ν) A r + B/r) / E`.

## Example measurements

A local integration build on Apple Silicon with Rust 1.100.0 and native
Gmsh 5.0.0 gave the following results. The tests compare against the
analytical values. Mesh counts and individual results may vary by build.

| Mean field | Coarse | Middle | Fine | Reference | Fine error | Last change |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Tip y displacement (mm) | −2.82119 | −3.01515 | −3.06917 | −3.08571 | 0.536% | 1.751% |
| Upper axial stress (MPa) | 16.4180 | 17.5687 | 17.8895 | 18 | 0.614% | 1.782% |
| Radial displacement (mm) | 0.00365948 | 0.00375874 | 0.00379794 | 0.00381333 | 0.404% | 1.028% |
| Radial stress (MPa) | −0.181597 | −0.198516 | −0.200109 | −0.2 | 0.054% | 0.796% |
| Hoop stress (MPa) | 0.324669 | 0.328091 | 0.331524 | 0.333333 | 0.543% | 1.030% |

These checks cover the specified means for two linear elastic problems.
They do not establish peak stress accuracy near a clamp, accuracy on other
geometries or safety of a design.

## Optional pressurized sphere

The [study](../examples/sphere/sphere.json) models one octant of a hollow
sphere with radii 10 and 20 mm, `E = 200,000 MPa` and `ν = 0.30`. The inner
wall carries 1 MPa pressure. The outer wall is free and each cut plane
restrains only normal motion. The [STEP](../examples/sphere/octant.step) was
generated from [octant.geo](../examples/sphere/octant.geo) with Gmsh 5.0.0.
With [Gmsh installed](cad.md#install-gmsh), run from the repository root.

```sh
cargo test --release --locked -p rattle-core --test sphere -- --ignored --nocapture
```

The [test](../crates/core/tests/sphere.rs) uses the solution in
[A. F. Bower, *Applied Mechanics of Solids*, §4.1.4](https://solidmechanics.org/Text/Chapter4_1/Chapter4_1.php).
Each mesh must pass checks on face normals and areas, pressure resultant
(about +78.54 N per axis), force and moment balance, and solver residual.

Spacing halves from 1.6 to 0.2 mm as curvature samples double from 40 to
320. Relative root-mean-square errors must decrease at every step and
finish below 0.2% for nodal displacement vectors, 5% for the full symmetric
stress tensor and 2% for von Mises stress. Both stress comparisons use
tetrahedron volumes as weights and analytical values at the centroids.
Each shear component appears twice in the tensor.

### Independent check of five load revisions

Run the [MCP regression](../tools/validation/sphere.py) with Gmsh, uv and
Python 3.12 or newer. It pins its dependencies and uses a temporary study copy.

```sh
cargo build --release --locked -p rattle-mcp
uv run tools/validation/sphere.py target/release/rattle-mcp
```

The cases cover pressure alone, mixed loads with positive and negative
pressure, gravity alone and a material change. The force on x = 0 has both
normal and tangential components. After the last edit, the script
rechecks every job, reads its VTU with meshio and selects boundaries by
coordinates for an independent direct solve with scikit-fem.

Displacement vectors and magnitudes, reactions, full stress tensors and
von Mises stress must each agree within `1e-7` of the field’s absolute
reference peak. The script checks force and moment balance, strain energy
and a solver residual of at most `1e-10`. This compares solvers on one mesh.
The refinement test above measures discretization error.

The same run checks nine [sections](sections.md) per load case, three
along each coordinate axis. Two planes along each axis cross the bore.
The third passes through material beyond the bore. SciPy computes the
area of each cut polygon from the convex hull of its edge intersections.
The script uses those areas to integrate the independent stress field
and separately sums the applied forces and reactions at positive-side
nodes. Each reported force component, including the signed difference
between the two methods, must agree with its own reference within
`1e-7` N. This tolerance checks the implementation. The two force
estimates themselves can differ on a coarse mesh.
