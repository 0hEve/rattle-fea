# Rattle FEA desktop

Run the native workbench from the repository root with a stable Rust toolchain.
Development checks used Rust and Cargo 1.100.0, eframe and egui 0.33.3, and Gmsh
5.0.0 for CAD. The window uses the Glow renderer. The model is drawn off screen
with a 24-bit depth buffer and up to four samples per pixel.

```sh
cargo run --locked -p rattle-desktop
cargo run --locked -p rattle-desktop -- examples/bar.json
cargo run --locked -p rattle-desktop -- examples/plate.json
```

With no argument, the app meshes and solves a 120 × 24 × 16 mm steel
cantilever. The minimum X face is fixed. A total of 500 N acts downward at the
other end. Choose **File → Cantilever example** to restore it.

A study path opens the same [study JSON](cli.md#set-up-a-study) used by the
CLI. It meshes the model and leaves the setup open for review. Check the
supports and loads, then choose **Solve**. The [drilled plate](../examples/plate.json)
and other STEP or STL studies need [Gmsh](install-gmsh.md). Blocks work
without it.

## Find your way around

The ribbon lists the commands from left to right in the order you build a
study. Every command keeps its name at the minimum window size of 820 × 520
points. **Solve** becomes **Cancel** while something is running.

The model fills the window behind two floating panels. The **browser** on the
left shows the study with the key value of each part, such as the overall
size, the node count and the size of each load. Click a row to open its panel
on the right, and click it again or press Escape to close the panel. The model
moves over to stay in view until you orbit, pan or zoom yourself. Drag the
inner edge of a panel to resize it, or collapse the browser to its title.

The status line says what to do next. While a command is waiting, it says what
for. The size of the mesh is on the right.

The colors follow the light or dark setting of the system. Choose
**File → Appearance** to switch for this session, or start with
`--theme light` or `--theme dark`.

## Build a study

1. Choose **Block** for a blank study, or **Import** for a single STEP,
   STP or closed STL solid. You can also drop a study or a solid on the window.
   STEP carries its units. For STL, select the source
   unit or enter the number of mm per source unit. For inches, use 25.4.
   If a flat seat blends into a rounded edge, try
   [**Separate flat STL faces**](cad.md#separate-flat-stl-patches) during
   import or under **Mesh**. This option is off by default.
   Inspect the resulting size, volume and mass under **Geometry**.
2. Select **Material**. Choose a [preset](materials.md) or edit the name,
   Young’s modulus in MPa, Poisson’s ratio, density in kg/m³ and optional
   reference yield strength. Changes apply to this study only.
3. Choose **Mesh**. Enter target spacing in mm or specify the three cell counts
   for a block. Explicit cell counts override spacing. CAD settings include
   a minimum target spacing, samples per full turn, optimization and the STL
   feature angle. Actual edges can be shorter or longer than the targets.
   Check **Shortest edge** and **Longest edge** under **Current mesh**.
   The node limit cannot exceed 1,000,000. Select **Apply and mesh** to commit
   a change or **Revert** to keep the current mesh.
4. Click a surface or choose **Faces** and filter by ID. Inspect its area in
   mm², center, bounds and area-weighted mean outward normal. On curved
   faces the mean normal can be short or zero. The copy button beside the
   face name copies the identifier used by the CLI and agents.
5. Choose **Support** to restrain all translations or only selected global
   axes. **Force** distributes a total vector in N by area across the face.
   **Into the face** turns it square to a flat face and **Reverse** flips it.
   Positive **Pressure** acts inward in MPa. **Gravity** applies an
   acceleration in m/s² to the whole body. The view shows the glyphs and
   values while you edit. Choose **Add**. Click an existing item in the
   browser to edit, retarget or delete it.
6. Select the study name to adjust the relative tolerance and iteration
   limit. **Solve** runs in the background. **Diagnostics** appears in the
   browser when meshing or solving reports an error or a warning.

The model uses mm, N and MPa. Vectors are in X, Y, Z order. Node and
element IDs start at zero. Store the complete face ID in a study, for example
`x-` or `step:6`. A face ID is separate from its position in the face list.

### Refine a STEP or STL face

In **Mesh → Local face sizing**, click a surface in the viewport or choose
its ID, then select **Add sizing** for that face. Set **Face size** below the
global target and at or above the optional minimum. **Distance** controls
how far from the face the mesh returns to the global target. Enter both
values in mm. You can refine up to 32 faces. Overlapping regions use the
smallest target.

Local sizing disables Gmsh’s automatic propagation of mesh sizes from the
boundary into the interior. Unselected areas can become coarser. Turn on
mesh edges to inspect the whole part after remeshing.

Select a listed face to edit its values or **Remove sizing**. Use **Apply and
mesh** to commit or **Revert** to discard the draft. Changing the geometry,
STL feature angle or **Separate flat STL faces** clears local sizes on a
successful remesh. If the source file changes externally, recheck face IDs
before reusing a saved study.
You can remove a stale size from the list even when the mesh fails to load.
Remesh before choosing a replacement face.

### Keep supports and loads during refinement

On a loaded STEP or STL study, change only **Target size**, **Min. target**,
**Curvature samples** or local face sizing. Choose **Apply and mesh**, then
**Keep assignments and mesh**. For the [thrust bracket](../examples/bracket),
try 1.5 mm target spacing, a 0.75 mm minimum and 48 curvature samples. Check
both fixed seats and the 1,000 N thrust on the front ring, then solve again.
Successful remeshing clears the old results.

The desktop keeps a private temporary copy of the imported CAD file for
the current mesh. It compares the source bytes before and after refining
that copy. The face IDs must remain stable. [Face checks](cad.md#saved-face-checks)
cover the saved measurements and the selections on screen, including unsaved
assignments and local sizes. A failed check or cancellation leaves the current
mesh, assignments and results in place.

If the current mesh is missing, a face check fails, or you change other
settings such as the STL scale, feature angle or **Separate flat STL faces**,
choose **Cancel** or **Clear assignments and mesh**. Clearing removes supports,
forces and pressures after the new mesh succeeds. Gravity stays in place.
Inspect the new faces before reassigning loads or supports.

## Inspect the solution

Drag to orbit. Shift-drag or use the middle or secondary button to pan.
Scroll or pinch to zoom at the cursor. Click a side of the view cube to align
the view. Its edges carry the global axes. The bar below the model has **Fit**
(F), the standard views and Home, and switches for mesh edges, loads and
supports, the undeformed outline and the peak locations. **?** lists the
mouse and keyboard controls.

The color scale names the field. Click the name to choose von Mises stress,
the principal stresses, the XX, YY, ZZ, XY, YZ and ZX components, displacement
magnitude or its signed components. Point at the model to read the value under
the cursor. A needle marks it on the scale. Stresses are raw element values.
Faded ends of a symmetric scale are colors that no element or node reaches.
Labels on the model point at the peak, with a hollow ring and a dashed leader
when the peak is behind the surface or cut away. The part is lightly shaded,
so compare hue, not brightness, with the scale.

The deformation scale sits beside the field. It scales peak motion to 6% of
the longest axis-aligned span. Enter `1` for true deformation or `0` for the
undeformed mesh, or pick a preset from the arrow. The visual scale
does not change numerical values or exports. A surface click reports the
picked node’s reference coordinates, displacement and reaction, plus the
incident tetrahedron’s raw stress components in MPa.

To see stress inside the part, choose **Section**. Pick an axis and drag the
round handle in the view, or enter a position in mm. The near side is removed
and the exposed face shows the field on the same scale as the surface. The cut
stays on while you use other panels. Choose **Remove** in its panel to restore
the part. The [section guide](sections.md) explains how the cut handles holes
and intersects each tetrahedron.

In **Results**, the convergence graph plots relative residual on a logarithmic
scale. Select **Iteration** (the default) or **Time** above the graph during
or after a solve. **Time** places each sample at its measured elapsed time
(µs, ms or s). The clock starts with the solve worker, so setup can
leave a gap before the first sample. The final point uses the checked residual
at completion. Hover to inspect both coordinates and the residual. The dashed
line marks the requested tolerance. Long solves keep a bounded set of samples,
including the first and most recent.

The peaks come first. Click one to show its field. The bar under the peak
stress compares it with the material’s reference yield strength, if it has
one. This is a ratio, not a safety factor. Elapsed solve time, the final
residual and strain energy follow the graph. **Equilibrium** compares applied
loads, reactions and their imbalance as forces or as moments. Check it and
[mesh convergence](convergence.md) before interpreting a stress peak. The
model assumes small displacement and linear elasticity.

## Save, transfer and export

Use **Open**, **Save** and the **File** menu. On macOS use
Command, and on Windows or Linux use Ctrl, with N for new, O for open,
S for save, Shift+S for save as and Enter for solve. Escape clears a pick
or cancels an open assignment editor. An editor you have not touched gives way
to the next command.

Study JSON stores the engineering inputs. Meshes, plots, camera position and
result arrays are regenerated locally. CAD files stay separate. Paths below
the study directory are saved relative to it. Other files retain their absolute
paths. Hover over the short file label in a panel to see the full path.
Keep the JSON and its referenced geometry together when handing it to an
agent. Open the saved file again to load changes made by another program.

Saving a CAD study records [face measurements](cad.md#saved-face-checks)
for supports, surface loads and local mesh sizes. If a face has changed on
reopen, **Diagnostics** identifies it. Delete all entries using the stale ID.
For local sizes, use **Remove sizing** in **Mesh**, then **Apply and mesh**.
**Clear assignments and mesh** removes supports and surface loads. Local sizes
can remain active. Inspect the new faces before selecting them again.
Solve and save are blocked while a selected face still fails its check.

Editing a material, solver setting, support or load invalidates the solution.
After a successful remesh, picks and results are cleared. Block face names
remain stable. For imported geometry, a reused tag may describe a different
surface. Use [checked refinement](#keep-supports-and-loads-during-refinement)
when keeping the same setup.

**Cancel** signals the solver or mesher and discards pending results. It
stops the current Gmsh process. Other meshing stages check for cancellation
between steps. Cancelling a remesh keeps the displayed mesh and solution.
If you cancel while opening another CAD study, the previous meshed study
returns unless you have edited the new study. Cancelling the initial mesh
at startup leaves the study open without a mesh.

Exports are staged beside the chosen destination. An interrupted export
leaves the previous file intact.

**Export** writes [node CSV, element CSV or ParaView VTU](cli.md#read-and-export-a-solution)
from the current solution. The CSV files contain the full nodal and elemental
fields. Choose **Volume mesh** for ASCII VTU or **Binary volume mesh** for
faster export to ParaView. Both `.vtu` files contain the same undeformed mesh,
displacements, reactions, full stress tensors, von Mises stress and IDs.

## Check the workflows

```sh
cargo test --locked -p rattle-desktop
cargo test --locked -p rattle-desktop import_solve_and_confirm_cad_remesh -- --ignored
cargo test --locked -p rattle-desktop refine_loaded_bracket -- --ignored
cargo test --locked -p rattle-desktop cancel_running_cad -- --ignored
```

The last three commands require Gmsh. The bar test checks STL units, the axial
solution and the remesh confirmation. The bracket test checks cancellation
and a changed CAD file, then refines and solves again with both fixed seats
and the original thrust. The cancellation test interrupts Gmsh during startup,
open and refinement. Tests drive egui with synthetic input. Run the
native app to inspect GPU rendering and platform file dialogs.
