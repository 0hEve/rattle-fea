# Working with Rattle FEA

## Run a study

Prefer the local `rattle-fea` MCP server when available. Start with
`study_open` and `{"preset":"axial_bar","solve":true,"request_key":"bar-1"}`.
Expect 0.005 mm extension, 10 MPa axial stress and a −1000 N X reaction.
For a saved study, pass `study_path` instead of `preset`. Paths are relative
to the configured study directory. Load JSON and CAD only from authorized roots.

1. For a new part, open `geometry` with its units and mesh settings. Inspect
   the bounds, volume, material and warnings. Resolve supports and loads with
   `faces` using geometry and `expect_count`. Recheck every selection after remeshing.
   If an STL seat shares a face with its fillet, try `"mesh":{"split_stl_planes":true}`
   and reselect supports, loads and local sizes on the new faces.
2. Send constraints and loads together in `study_edit` with `expected_revision`.
   Check the resultant before `solve`. Specify the total force **per face**.
3. If running, call `job` with `wait_ms`. Check convergence, force balance and
   warnings. Use `probe` for face extrema and `results` with IDs for individual
   records. Use `section` for an interior cut, then request the element IDs
   it returns. Report raw peaks with units, coordinates and mesh size.
   Check mesh refinement separately before drawing engineering conclusions.
4. Use `write` to save a study for the desktop or export VTU/CSV. Prefer new
   paths under `Studies/`. Close finished studies. Handles expire on server exit.

See [MCP tools](docs/mcp.md), [plane selection](examples/mcp/plate.py),
[point selection and sections](examples/mcp/bracket.py) and the [CLI](docs/cli.md).
If MCP is unavailable, the CLI supports the same
study JSON with `inspect`, `validate` and `solve`.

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
