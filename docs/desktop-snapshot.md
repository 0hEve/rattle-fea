# Solve on open and save a workbench PNG

The [native workbench](desktop.md) needs a graphical desktop with a working
OpenGL display. With no arguments it solves the built-in cantilever. Opening
a study normally meshes it for inspection. Add `--solve` to open **Results**
and keep the window open after solving.

```sh
cargo run --locked -p rattle-desktop -- examples/plate.json --solve
```

Use `--snapshot <new.png>` to solve, save one frame and exit. From the
repository root on macOS or Linux, capture the cantilever and the drilled
plate in a fresh directory. STEP and STL studies need [Gmsh](install-gmsh.md).

```sh
out=$(mktemp -d)
cargo run --locked -p rattle-desktop -- --snapshot "$out/cantilever.png"
cargo run --locked -p rattle-desktop -- examples/plate.json \
  --field displacement --no-outline --snapshot "$out/plate.png"
```

The default field is `--field von-mises` (MPa). Displacement shows magnitude
in mm. `--no-outline` hides the undeformed reference. `--theme light` or
`--theme dark` fixes the colors, which otherwise follow the system. These
options only change the initial view. The PNG includes the actual Glow surface,
color scale, browser and Results panel with the convergence plot. eframe reads the app
frame at the display's pixel density. Other windows and the OS desktop stay
outside the image. Snapshot mode ignores pointer input, keyboard input and file drops.

Choose a new `.png` name in an existing writable directory. Relative output
paths use the working directory. The app stages the PNG beside the destination
and refuses to replace an existing file, even one created during the solve.
Check the exit status before using the image. Invalid input, a failed or
cancelled solve, early close, capture timeout and write errors return nonzero.
Snapshots allow ten minutes for the study and 15 seconds for the frame reply.

## Open a study saved by an agent

Use [MCP write](mcp.md) with `format: "study_json"`, the current `study_id`
and `expected_revision`, and a fresh JSON path in the authorized workspace.
Pass that file to the desktop as a separate process. The JSON contains inputs.
The desktop rebuilds and solves the model locally, even after the server exits.
The [CLI](cli.md) and MCP remain headless.

Only open trusted studies. Check referenced CAD files, units and assigned
faces before using automatic solve. Relative CAD paths resolve beside the JSON.
A changed part can reuse a face ID for a different surface. Review the PNG
before sharing it because it shows study names, geometry and results.

## Verify the native renderer

```sh
cargo test --locked -p rattle-desktop --test native_snapshot -- --ignored
```

This opt-in test opens the real window and checks the decoded PNG for result
colors in the center of the canvas. Development checks used macOS on Apple
Silicon, Rust and Cargo 1.100.0, eframe 0.33.3, png 0.18.1 and Gmsh 5.0.0.
