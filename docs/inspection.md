# Inspect a linear static solution

Read `solution.summary` first. Check the residual, warnings and both equilibrium
balances. All vectors use global X, Y, Z axes. Node and element IDs start at zero.

## Desktop and MCP

In the [desktop](desktop.md), open **Summary** and expand **Yield and moment
balance** below the force table. The origin is in mm and the moments are in
N·mm. Choose **Max principal** or **Min principal** above the viewport to see
the largest or smallest signed stress in each tetrahedron. Click the surface
and scroll to **Surface probe** for all three principal stresses and the six
stress and strain components of the adjacent element.

With [MCP](mcp.md#inspect-numbers-and-export), use `probe` with
`{"job_id":"JOB","field":"principal_min_mpa"}` and pass the returned `min.id`
to `results` in the `elements` table. Each row gives `principal_mpa` in
descending order and `engineering_strain` by component. Strain uses the
material from that job, even if the study has since changed.

For the `axial_bar` preset, expect principal stresses near [10, 0, 0] MPa and
XX strain near 0.00005 mm/mm. Replacing the tensile load with 10 MPa of
inward pressure on `x+` gives [0, 0, −10] MPa and −0.00005 mm/mm.

## Restraints at the peak

The CLI and MCP report `summary.max_von_mises_restrained_vertices` for the
raw peak element. Each of its four vertices counts once if the solved study
locks any axis there, even if the reaction is zero. In the desktop, hover
over **Peak von Mises** for the count.

A nonzero count alone does not establish a singularity. Even a uniformly
stressed bar can have a peak at its support. Refine the mesh and compare
the peak value and location. A count of zero does not establish convergence.

## Forces and moments

`applied_n` includes loads on supports. `reaction_n` sums support reactions.
Their sum is `imbalance_n`. The corresponding moments in N·mm are
`applied_moment_n_mm`, `reaction_moment_n_mm` and `imbalance_moment_n_mm`.
Each uses the right-hand rule and the undeformed position of node 0,
`moment_origin_mm`, which can change when remeshing.

The core sums `(position − origin) × force` at each node, so a pure couple
has a moment even when its total force is zero. It accumulates the net moment
separately to limit roundoff. In the [beam example](../examples/beam.json),
−500 N along Z at [120, 12, 8] mm produces [−6000, 60000, 0] N·mm about
[0, 0, 0]. The supports should supply the opposite moment.

## Inspect one tetrahedron

Use the raw, constant element stress and the same material used for the solve.
Both inspection helpers run on demand.

```rust
let s = solution.stress[solution.summary.max_von_mises_element];
let principal_mpa = rattle_core::principal_stresses(s);
let m = &study.material;
let strain = rattle_core::elastic_strain(s, m.young_mpa, m.poisson);
```

Principal stresses are ordered largest to smallest, with tension positive.
Stress and strain use `xx, yy, zz, xy, yz, zx`. Shear stress is in MPa.
Strain is dimensionless and uses engineering shear (γxy = 2εxy).

The solver warns if any element's strain tensor has a Frobenius norm
above 5%. Its square is the sum of squared normal strains plus half the
sum of squared engineering shears. This check can flag local compression
in a thin part even when displacement is small relative to its length.
The threshold is a heuristic for reviewing the small-strain assumption.

`yield_ratio` is the maximum raw von Mises stress divided by the [material's
reference yield strength](materials.md), or JSON `null` if unspecified.
A ratio above 1 triggers a warning. An overflowing ratio produces `null`
with a numeric range warning. The model remains linear elastic and
cannot predict permanent deformation. A low ratio alone cannot establish
design safety. Check [mesh convergence](convergence.md) near stress peaks.
