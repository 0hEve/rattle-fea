# Inspect a section through a solid

Open the [drilled plate](../examples/plate.json) in the [desktop](desktop.md).
In the bottom viewport toolbar, open the orientation menu next to **Fit**
(initially **Home**) and choose **Section inspector**. The window can be
moved and resized. Drag the slider or click its value to enter a coordinate
in mm. Changing axes starts at the middle of the part.
On meshes with one million or more tetrahedra, release the slider to update
the cut.

* **Z = 3 mm** shows the plate in plan, including the open bore. Its ideal
  area is `40 × 24 − π × 4² ≈ 909.73 mm²`.
* **X = 20 mm** shows two strips on opposite sides of the bore. Together
  they have an ideal area of `(24 − 8) × 6 = 96 mm²`. The finite mesh
  approximates the circular wall with flat faces.

Before solving, the cut shows element boundaries. After **Solve**, the
legend runs from zero to the highest raw von Mises stress on this cut.
Hover to see the sampled undeformed coordinates, zero-based element ID and
stress. Hover over the minimum or maximum below the plot to locate its
element. The 3D field, camera and deformation scale do not affect the cut.

## Query the same section through MCP

Call [study_open](mcp.md) with
`{"preset":"axial_bar","solve":true,"request_key":"bar-1"}`. If it returns
`running`, call `job` with that job ID until it succeeds. Then call
`section` with the actual job ID in place of `JOB`.

```json
{"job_id":"JOB","axis":"x","at_mm":50}
```

Expect an area of 100 mm², an area mean near 10 MPa and a resultant near
[1000, 0, 0] N. The query accepts `x`, `y` or `z`. It reads the job's pinned
mesh and solution, even after the study is edited. The response includes
`study_id`, `revision`, `job_id`, `axis`, `at_mm` and the following values.

| Field | Meaning |
| --- | --- |
| `area_mm2` | Total solid area across every region of the cut |
| `element_count`, `triangle_count` | Contributing tetrahedra and positive-area triangles. One quadrilateral produces two triangles. |
| `mean_von_mises_mpa` | Sum of area times raw element von Mises stress, divided by total area |
| `min`, `max` | Each has `von_mises_mpa`, `element_id` and a representative point `xyz_mm` on the cut |
| `normal`, `resultant_n` | Positive unit axis and integrated traction in global X, Y, Z order, in N |

Use the returned `max.element_id` or `min.element_id` in the `ids` array of
`results` with the same `job_id` and `"table":"elements"` for the full
stress tensor. That record gives the tetrahedron centroid, which can be
off the plane. An `invalid_section` error includes `range_mm`. Choose a
coordinate within those bounds that crosses solid material.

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
Raw stresses can jump between tetrahedra, so this estimate can differ from
the applied force. Check [equilibrium](inspection.md) and
[mesh refinement](convergence.md) before interpreting peaks or forces.
A section alone cannot establish design safety.

The desktop caches a nearest-sample image and element IDs for the current
mesh, solution and plane. A screen sample can miss features smaller than a
pixel. All reported integrals and extrema use the actual triangles, including
those smaller than a display sample. MCP returns only the summary.
