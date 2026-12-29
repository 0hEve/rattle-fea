# Inspect a section through a solid

Open the [drilled plate](../examples/plate.json) in the [desktop](desktop.md)
and choose **Section**. The side nearer to you is removed. Drag the round
handle on the plane in the view or the slider in the panel, or click the value
to enter a coordinate in mm. The mirror button shows the other side of the
same cut. Changing axes starts at the middle of the part.
On meshes with one million or more tetrahedra, release the handle or slider to
update the cut. The view shows the open shell until then.

* **Z = 3 mm** shows the plate in plan, including the open bore. Its ideal
  area is `40 × 24 − π × 4² ≈ 909.73 mm²`.
* **X = 20 mm** shows two strips on opposite sides of the bore. Together
  they have an ideal area of `(24 − 8) × 6 = 96 mm²`. The finite mesh
  approximates the circular wall with flat faces.

Before solving, the exposed face is hatched in the view and the plot in the
panel shows element boundaries. After **Solve**, the view colors the exposed
face with the chosen field, on the same scale as the surface and moving with
the deformed elements.

The plot in the panel always shows the undeformed plane straight on. Its
legend runs from zero to the highest raw von Mises stress on this cut.
Hover to see the sampled undeformed coordinates, zero-based element ID and
stress. Hover over the minimum or maximum below the plot to locate its
element. The 3D field, camera and deformation scale do not affect the plot or
its numbers. The table under **Force through the cut, N** compares the
integrated **Cut** force with the **Nodal** sum on the positive side. Hover
over the heading for their meaning or a number for the value before display
rounding.

## Query the same section through MCP

Call [study_open](mcp.md) with
`{"preset":"axial_bar","solve":true,"request_key":"bar-1"}`. If it returns
`running`, call `job` with that job ID until it succeeds. Then call
`section` with the actual job ID in place of `JOB`.

```json
{"job_id":"JOB","axis":"x","at_mm":50}
```

Expect an area of 100 mm², an area mean near 10 MPa and both force vectors
near [1000, 0, 0] N, with **Cut − nodal** near zero.
The query accepts `x`, `y` or `z`. It reads the job's pinned
mesh, loads and solution, even after the study is edited. The response includes
`study_id`, `revision`, `job_id`, `axis`, `at_mm` and the following values.

| Field | Meaning |
| --- | --- |
| `area_mm2` | Total solid area across every region of the cut |
| `element_count`, `triangle_count` | Contributing tetrahedra and positive-area triangles. One quadrilateral produces two triangles. |
| `mean_von_mises_mpa` | Sum of area times raw element von Mises stress, divided by total area |
| `min`, `max` | Each has `von_mises_mpa`, `element_id` and a representative point `xyz_mm` on the cut |
| `normal`, `resultant_n` | Positive unit axis and integrated traction in global X, Y, Z order, in N |
| `positive_side_nodal_n` | Applied forces plus support reactions at positive-side nodes, in global X, Y, Z order, in N |
| `resultant_minus_nodal_n` | `resultant_n` minus `positive_side_nodal_n`, component by component in N |

Use the returned `max.element_id` or `min.element_id` in the `ids` array of
`results` with the same `job_id` and `"table":"elements"` for the full
stress tensor. That record gives the tetrahedron centroid, which can be
off the plane. An `invalid_section` error includes `range_mm`. Choose a
coordinate within those bounds that crosses solid material.

## Compare the two forces

At an interior cut, the positive-side free body has outward normal `−n`.
Its cut force balances the external forces on that side. The table uses
`+n` for **Cut**, so compare **Cut** and **Nodal** directly.
The signed difference stays in N even when the nodal sum is zero.

The nodal sum includes each node whose undeformed axis coordinate is
strictly greater than `at_mm`. Only at the global maximum does it include
nodes exactly on the plane. A load applied at a support counts along with
the reaction there. If a face load, pressure, gravity or restraint spans the
plane, each node contributes its full share or none. This discrete split can
jump as the cut crosses a layer of nodes. On coarse meshes it can differ
substantially from clipping a loaded face or integrating gravity over the
volume on one side.

For example, cut the [bracket](../examples/bracket/bracket.json) at
**Z = 32 mm**. The entire thrust ring is above the cut and both seats are
below it, so **Nodal** is [0, 1000, 0] N. With Gmsh 5.0.0, the 2.5 mm
mesh gave **Cut** of 915.0 N in Y and **Cut − nodal** of −85.0 N in Y.
The [0.66 mm mesh](../examples/bracket/bracket-fine.json) gave 1003.9 N
and +3.9 N respectively. Global reactions balanced in both solves. Values
can vary with the mesh.

## Interpretation and limits

The [core](../crates/core/src/section.rs) intersects tetrahedron edges
with the undeformed plane. It keeps positive-area triangles and leaves
holes empty. At an exactly coincident face the element on the positive side
supplies the stress. At the mesh's global maximum the inward element supplies
it. This counts a shared face once and excludes a local ledge that ends at
the plane with no material above it. Point and edge contacts contribute
zero area. Equal extrema use the first contributing element in mesh order.

Each Tet4 has constant stress. The force is `Σ Aᵢ (σᵢ · n)` with areas in
mm² and stresses in MPa. The normal always points along the positive selected
axis, even at the upper bound. Reversing the normal would reverse the force.
Raw stresses can jump between tetrahedra. The difference between the two
forces measures neither local stress error nor a safety margin. Even close
agreement can hide local errors that cancel. Check [equilibrium](inspection.md) and
[mesh refinement](convergence.md) before interpreting peaks or forces.
A section alone cannot establish design safety.

The desktop caches a nearest-sample image and element IDs for the current
mesh, solution and plane. A screen sample can miss features smaller than a
pixel. All reported integrals and extrema use the actual triangles, including
those smaller than a display sample. The MCP `section` tool returns the
numeric summary. For a PNG of the same plane, pass the job ID and plane
to [`view`](mcp.md#see-inside-a-solid).
