# Working with Rattle FEA

## Run a study

Prefer the local `rattle-fea` MCP server when available. Start with
`study_open` and `{"preset":"axial_bar","solve":true,"request_key":"bar-1"}`.
Expect 0.005 mm extension, 10 MPa axial stress and a −1000 N X reaction.
For a saved study, pass `study_path` instead of `preset`. Paths are relative
to the configured study directory. Load JSON and CAD only from authorized roots.
If a client still shows an old tool list after an upgrade, reconnect it and
check for `view`, `section`, `faces.point_mm` and `probe.include_means`.
Save open studies before reconnecting.

1. For a new part, open `geometry` with its units and mesh settings. Inspect
   the bounds, volume, material and warnings. For a known point inside a
   face, pass `point_mm` and `expect_count:1` to `faces`. Check the area and
   normal. Use `view` with the face ID to see the selection. Recheck after remeshing.
   If an STL seat shares a face with its fillet, try `"mesh":{"split_stl_planes":true}`
   and reselect supports, loads and local sizes on the new faces.
2. Send constraints and loads together in `study_edit` with `expected_revision`.
   Check the resultant before `solve`. Specify the total force **per face**.
3. If running, call `job` with `wait_ms`. Request `trace:true` for convergence
   over time. Check force and moment balance and warnings. For a face mean,
   call `probe` with `include_means:true`. Use `section` for an interior cut and
   `results` with IDs for individual records. These queries avoid paging the
   full mesh. Report raw peaks with units, coordinates, mesh size and whether
   the peak element touches a restraint.
   Check mesh refinement separately before drawing engineering conclusions.
4. Use `write` with a new path relative to the server root to save a study
   for the desktop. For full fields, prefer `vtu_binary` or the two CSV tables.
   Close finished studies. Handles expire on server exit.

See [MCP tools](docs/mcp.md), [plane selection](examples/mcp/plate.py),
[point selection and sections](examples/mcp/bracket.py) and the [CLI](docs/cli.md).
If MCP is unavailable, the CLI supports the same
study JSON with `inspect`, `validate` and `solve`.

### Bracket shortcut

With Gmsh installed and the server rooted at this repository, pass this to
`study_open` to fix both bolt seats, check the open bore and load the front ring.

```json
{
  "geometry":{"kind":"step","path":"examples/bracket/bracket.step"},
  "material":"Aluminium 6061-T6",
  "mesh":{"size_mm":2.5,"min_size_mm":1.25,"curvature_samples":30},
  "constraints":[
    {"face":{"point_mm":[-52,6,10],"normal":[0,0,1]},"lock":[true,true,true]},
    {"face":{"point_mm":[40,6,10],"normal":[0,0,1]},"lock":[true,true,true]}
  ],
  "loads":[{"kind":"force","face":{"point_mm":[-17,-15,74],"normal":[0,-1,0]},"total_n":[0,1000,0]}],
  "expect_faces":[{"point_mm":[0,-15,74],"expect_count":0}],
  "solve":true,"request_key":"bracket-step-1"
}
```

Check for three distinct IDs in `resolved_faces`. Poll `job` if running.
Expect a −1000 N reaction in Y.

## Develop the application

Use small, tested changes. Keep user geometry, local paths and generated artifacts out of Git.
All geometry uses mm, loads use N, and stress and pressure use MPa. A positive pressure acts inward.
Node, element and face-array indices start at zero. Use face IDs to store selections.

The core owns the engineering model. The desktop, CLI and MCP must use its validated inputs
and the same solution. Keep solver arithmetic in the Rust-compatible subset of Rattle.
Check shared .rt files with Rattle as well as running the Rust tests. Avoid claims of formal proof
or measured performance unless there is reproducible evidence.

For desktop development use cargo run -p rattle-desktop. Run cargo fmt --all --check
and cargo test --workspace before integration. Focused changes can use cargo test -p <package>.
Avoid committing unrelated lockfile or formatter churn. Document external tools and versions.
