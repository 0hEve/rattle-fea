# Refine a CAD face

Use `mesh.face_sizes` to resolve a bore, fillet or contact area while keeping a
larger spacing elsewhere. This works on a single STEP solid or a closed STL
shell. Leave the list out or use `[]` for the original mesh settings. Blocks
reject a nonempty list.

## Try the drilled plate

With [Gmsh installed](cad.md), run these commands from the repository root.

```sh
cargo build --locked -p rattle-cli
target/debug/rattle inspect examples/plate.json
target/debug/rattle inspect examples/plate-local.json
target/debug/rattle validate examples/plate-local.json
target/debug/rattle solve examples/plate-local.json
```

On the supplied plate, look for the bore wall near X = 16–24 mm, Y = 8–16 mm
and Z = 0–6 mm. Its average normal is nearly zero. The [local study](../examples/plate-local.json)
uses the following `mesh` object.

```json
{
  "size_mm": 2.0,
  "face_sizes": [
    {"face": "step:7", "size_mm": 0.5, "distance_mm": 4.0}
  ]
}
```

This targets 0.5 mm on the wall and returns to 2 mm at a distance of 4 mm.
A longer distance makes the transition more gradual and usually adds nodes.
Distance is measured through space, so refinement can reach the opposite
side of a thin wall. Overlapping regions use the smallest target.

- Copy exact face IDs from `inspect`. Use up to 32 distinct faces. The suffix in
  `step:7` or `stl:8` is a positive surface tag. A page offset or face-array
  index cannot identify a face. Missing, malformed and duplicate IDs fail.
- Both local dimensions must be finite and between `1e-9` and `1e9` mm inclusive.
  The local spacing must be smaller than the global `size_mm` and at least
  `min_size_mm` when supplied. STL distances use mm after `scale_to_mm`.
- After changing the CAD file, STL feature angle, `split_stl_planes` or Gmsh
  version, inspect again with the list removed. An existing tag can now refer
  to a different face. Recheck supports and loads after remeshing.
- Compare the quantities you care about across several refinements. A converged
  linear solve alone cannot establish that the mesh resolves a stress peak.
  Refining STL preserves the limits of the original faceted geometry.

## How the targets work

A [Gmsh Constant field](https://gmsh.info/doc/texinfo/gmsh.html#Gmsh-mesh-size-fields)
sets the spacing on the face and its boundary. A sampled Distance field and
[linear Threshold field](https://gmsh.info/doc/texinfo/gmsh.html#t10) control
the transition. Sampling is bounded at 96 per direction per face, so the
off-face distance is approximate. With local sizing enabled, automatic
interpolation from boundaries is disabled to keep refinement local. Curvature
sizing still applies. Actual edge lengths can vary and other areas may change
density, especially on classified STL patches.

The importer screens the selected areas and transition regions for grossly
excessive requests before generating the surface mesh. The estimate uses CAD
area for STEP and bounding-box projections for STL. It can be conservative
for overlapping regions or narrow, tilted patches. The importer also checks
`max_nodes` after surface and volume meshing and when reading the result.
These checks do not cap Gmsh's temporary memory. If the mesh is too large,
check units, increase local spacing or shorten the transition.

## Reproduce the mesh comparison

```sh
cargo test --locked -p rattle-core --test local_sizing -- --include-ignored --nocapture
```

The test turns curvature sizing off to isolate the explicit control. It compares
2 mm everywhere, 2 mm with the 0.5 mm bore target above, and 0.5 mm everywhere.
The example JSON keeps the default curvature setting. These are counts from
Gmsh 5.0.0 on Apple Silicon. The tests also passed with Gmsh 4.15.2. Counts can
vary by version.

| Import | Bore triangles at 2 mm | Bore triangles with local sizing | Bore triangles at 0.5 mm | Nodes with local sizing | Nodes at 0.5 mm |
| --- | ---: | ---: | ---: | ---: | ---: |
| STEP | 106 | 1,422 | 1,482 | 2,245 | 35,980 |
| STL | 116 | 1,516 | 1,610 | 2,286 | 36,159 |

For a larger mesh check, copy [bar-step.json](../examples/bar-step.json) beside
the original and replace its `mesh` object with the following. Allow several
GiB of available memory. Run `validate` on the copy to mesh and check the loads
and supports without solving. One Gmsh 5.0.0 run produced 954,176 nodes and
5,528,889 tetrahedra.

```json
{
  "size_mm": 0.195,
  "face_sizes": [
    {"face": "step:1", "size_mm": 0.1, "distance_mm": 3.0}
  ]
}
```
