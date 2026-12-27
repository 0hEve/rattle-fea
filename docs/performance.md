# Measure a complete study

The [benchmark](../tools/validation/benchmark.py) launches the release CLI
once per sample. It uses only Python's standard library. Run from the
repository root. The first command builds the executable. The second runs
the two analytical checks without CAD dependencies.

```sh
cargo build --locked --release -p rattle-cli
python3 tools/validation/benchmark.py --runs 3 --cases bar block
```

With [Gmsh](install-gmsh.md) installed, measure an imported solid too.
These cases solve the same geometry at two resolutions. Allow several GiB
of free memory for the fine models. On Windows use `py -3` for Python.
Use `--cli /path/to/rattle` to test an extracted package.

```sh
python3 tools/validation/benchmark.py --runs 3 --cases plate bracket plate-fine bracket-fine
```

Progress goes to stderr. The JSON on stdout includes the individual samples
and medians. **Wall** starts before launching a fresh process and stops
after it returns the JSON summary. **Mesh** covers geometry import, volume
meshing and mesh statistics. **Solve** covers load preparation, assembly,
the linear solve and field recovery. The wall time includes both stages.
No field files are written. There is no discarded warm-up. File and system
caches may still affect later runs.

The script rejects a failed process, a missed residual target or a failed
force or moment balance. The axial cases must recover 0.005 mm extension
and 10 MPa axial von Mises stress. The block must also have exactly one
million nodes. CAD cases report the actual discretization and warnings.
For comparisons, record the Gmsh version, thread count, machine, operating
system, Rust version and commit. See [process memory measurements](cli.md#reproduce-the-axial-benchmark)
and [paired sparse solver tests](sparse-performance.md) for additional checks.

## Example run

The [individual samples](benchmark-6ade4dd.json) came from an Apple M5 Pro
with 18 CPU cores and 48 GiB on macOS 27.2.1. The release executable at
`6ade4dd` used Rust 1.100.0, Gmsh 5.0.0 and automatic thread selection.
Each column is the median of three runs of the given case. The cases ran
sequentially in table order. Other work on the machine can affect timings.

| Case | Mesh (s) | Solve (s) | Wall (s) | Iterations |
|---|---:|---:|---:|---:|
| `block` | 0.025 | 0.241 | 0.276 | 17 |
| `bracket` | 0.349 | 0.075 | 0.428 | 73 |
| `plate-fine` | 4.294 | 1.112 | 5.385 | 49 |
| `bracket-fine` | 7.028 | 2.305 | 9.373 | 107 |

The regular block uses a structured operator. Its timing does not predict
the cost of an imported part. For the two large STEP cases, meshing took
more time than the solve. Editing a load on an open MCP study reuses the
mesh. The command-line benchmark remeshes on each run.

## What mesh refinement changes

These field results use the same release CLI. The regular block is an
analytical check with Poisson ratio zero. The STEP models include curved
surfaces. Gmsh versions and thread counts can change the tetrahedra and
local peak stresses.

| Study | Nodes | Tetrahedra | Peak motion (mm) | Peak von Mises (MPa) |
|---|---:|---:|---:|---:|
| [Axial block](../examples/axial-1m.json) | 1,000,000 | 5,821,794 | 0.005000 | 10.00 |
| [Plate, 1.65 mm](../examples/plate.json) | 2,178 | 8,465 | 0.001630 | 21.61 |
| [Plate, 0.16 mm](../examples/plate-fine.json) | 895,619 | 5,216,860 | 0.001666 | 25.12 |
| [Bracket, 2.5 mm](../examples/bracket/bracket.json) | 25,133 | 114,602 | 0.374259 | 98.64 |
| [Bracket, 0.66 mm](../examples/bracket/bracket-fine.json) | 926,883 | 5,257,554 | 0.413645 | 109.52 |

Both bracket solves balance a 1,000 N thrust. The peak motion increases
by about 10.5% between meshes. The [bracket study](../examples/bracket/README.md)
also measures average motion on the loaded ring and stress away from the
fixtures. Repeat at several spacings and track the quantity that matters
for the design. A raw element peak beside a sharp corner or idealized
restraint can keep increasing with refinement.

Use the [independent direct solve](sparse-performance.md#independent-field-check)
to check the algebra on a particular mesh. Use the [analytical convergence
tests](convergence.md) to check the approximation as mesh size changes.

## Check bracket refinement through MCP

With [Gmsh](install-gmsh.md) and uv installed, run the [stdio example](../tools/validation/bracket.py)
from the repository root. It uses Python 3.11+ and the official MCP SDK 2.4.1.

```sh
cargo build --locked --release -p rattle-mcp
uv run tools/validation/bracket.py target/release/rattle-mcp
uv run tools/validation/bracket.py target/release/rattle-mcp --fine
```

The default run checks the same [STEP bracket](../examples/bracket/README.md)
at 2.5, 1.5 and 1.2 mm. Each mesh must reproduce the two fixed bolt seats,
the front ring and its 1,000 N load along +Y. The script checks solver tolerance,
force and moment balance, and `1000 × ring_mean_uy_mm = 2 × strain_energy_n_mm`.

`--fine` adds 0.66 mm with 109 curvature samples. Allow several GiB of RAM.
If the measured node count exceeds the cap on this step, the script records
the rejection and retries once at 0.72 mm with 100 samples. The JSON on stdout
reports the actual settings and counts. Wall time includes meshing, any retry,
setup checks, solving and probes within one server session.

`relative_change` is `(finer − previous) / finer` for two area-weighted means,
the ring's Y displacement and von Mises stress on the [Z = 32 mm cut](sections.md).
The first row has no comparison. These changes measure sensitivity to spacing
without establishing an error bound. Use the raw peak, its location and the
number of restrained vertices to inspect local effects. A peak alone cannot
establish design safety.
