# Rattle FEA

Run a linear static analysis on a solid, inspect it in a native 3D workbench,
or let an agent run it locally over the Model Context Protocol (MCP).
The desktop, command line and MCP server share one study format and solver.

[Get a native build](https://github.com/0hEve/rattle-fea/actions/workflows/native.yml) ·
[Connect an agent](docs/mcp.md) · [Use the desktop](docs/desktop.md) ·
[Run the CLI](docs/cli.md) · [Check accuracy](docs/convergence.md)

![Native Rattle FEA workbench showing the stress field, restraints, 1 kN thrust and convergence history of an aluminium bracket](docs/bracket.png)

The [bracket](examples/bracket/README.md) has two fixed bolt seats and a
1,000 N thrust on the front ring. The demo mesh predicts 0.374 mm peak
motion. The view above magnifies that motion about 21 times. Set deformation
to **1** for true scale or **0** for the undeformed part.

## Start locally

Choose a successful run under **Native builds** and extract its artifact for
Apple Silicon macOS, x64 Windows or x64 Linux. Open **Rattle FEA.app**,
`rattle-desktop.exe` or `./rattle-desktop`. The built-in cantilever opens
with results. It works offline without a CAD installation. See the
[build guide](docs/build.md) for platform requirements and signing details.

For STEP or STL, run `python3 install-gmsh.py` from the extracted folder
(`py -3 install-gmsh.py` on Windows). This installs the
[Gmsh CLI](docs/install-gmsh.md) for the current user. From a source checkout,
use the following commands after installing the [build tools](docs/build.md#build-from-source).

```sh
cargo build --release --locked --workspace
./target/release/rattle solve examples/bar.json
python3 tools/install-gmsh.py
./target/release/rattle-desktop examples/bracket/bracket.json --solve
```

In the desktop, **Import** a single STEP solid or a closed STL. Check the
units and dimensions. Pick one of six [materials](docs/materials.md) or
enter your own properties. Click a face to add a support, a total force
or pressure. Gravity acts on the whole body. **Mesh** controls global
spacing, curvature and [local refinement](docs/local-sizing.md). Choose
**Solve**, inspect the diagnostics and click the result to probe the field.

## Give an agent a study

Open a terminal in the extracted folder. To try the bundled studies, print
a configuration that limits the server's file access to `examples`.

| Terminal | Command |
| --- | --- |
| macOS or Linux | `./rattle-mcp --print-config --root examples` |
| Windows PowerShell | `.\rattle-mcp.exe --print-config --root examples` |

Review the JSON and add the `rattle-fea` entry under `mcpServers` in your
client's [stdio settings](docs/mcp.md#connect-a-client). The command prints
the absolute paths and exits without changing any settings. For your own
studies, replace `examples` with an existing folder containing only files
the agent may read and write.

Try this prompt with the connected agent.

> Open the axial_bar preset, solve it, and check extension, axial stress and
> support reaction. Give me the convergence history and flag any warnings.

The agent can start with one `study_open` call.

```json
{"preset":"axial_bar","solve":true,"request_key":"bar-1"}
```

Expect **0.005 mm**, **10 MPa** and **−1,000 N** along X. If the job is
running, call `job` with `{"request_key":"bar-1","wait_ms":500,"trace":true}`.
The [drilled plate example](examples/mcp/plate.py) shows how to select faces
geometrically, check the exact match count, apply a load and inspect results.
For a single `study_open` request, [pick faces by point and normal](docs/mcp.md#start-a-step-solve-from-known-points).
The [bracket example](examples/mcp/bracket.py) picks the metal around three
holes by point and normal, measures an [interior section](docs/sections.md)
and saves a study you can open in the desktop.
Use `study_edit` with `dry_run:true` to preview changes. Use `write` to
save the inputs for the desktop or export full fields as CSV or VTU.

The [agent guide](AGENTS.md) and [tool reference](docs/mcp.md) cover
revision checks, retries, cancellation and paged access to every node and
element. The server runs without a window or network listener.

## Solver and validation

The [element equations](crates/core/src/kernel.rt),
[conjugate-gradient solver](crates/core/src/pcg.rt) and
[standalone solver](crates/core/src/main.rt) are Rattle source. The accelerated
clients compile shared Rattle kernels through Rust and use Rust for parallel
execution, preconditioning, CAD integration and the user interfaces. The
standalone path uses community Rattle compilers for
[macOS](docs/rattle-toolchain.md) and [Windows and Linux](docs/rattle-foundation.md).
These builds use `--unproved`. They carry no formal correctness guarantee.

The model uses mm, N and MPa, double precision, four-node tetrahedra and
one homogeneous isotropic material. Inspect displacements, reactions,
von Mises and principal stresses, strain, energy, force balance and moments
in the [results guide](docs/inspection.md). The current limit is **1,000,000
nodes**. The [benchmarks](docs/performance.md) include a million-node block
and two STEP studies with more than five million elements each.

**Check mesh sensitivity before using a result.** A converged linear solve
can still underestimate bending on a coarse mesh. The fine bracket predicts
0.414 mm peak motion. Check the [beam, cylinder and hollow sphere](docs/convergence.md),
[independent direct solve](docs/sparse-performance.md#independent-field-check)
and your own load case. Sharp corners and idealized fixtures can produce
mesh-dependent peaks. Yield strength is a reference. Contact, plasticity,
large displacement, buckling and dynamics are outside this model.
