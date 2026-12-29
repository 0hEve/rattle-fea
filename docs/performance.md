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

## Check million-node bending

Run the [steel cantilever](../examples/cantilever-1m.json) explicitly.
Its 1 mm grid must produce 1,000,000 nodes and 5,694,624 Tet4 elements.

```sh
python3 tools/validation/benchmark.py --runs 1 --cases cantilever
```

The only load is a uniform force `Fz = −1000 N` on `x+`. The signed mean Z
displacement over that face is `tip_mean_uz_mm = 2U / Fz`, where `U` is strain
energy in N·mm. The Euler–Bernoulli estimate is `euler_bernoulli_uz_mm = Fz L³ / (3 E I)`
with `I = b h³ / 12`. A mean of −2.09169 mm differs from the estimate of
−2.10051 mm by about 0.42%. Each sample's `relative_discrepancy` (absolute
difference divided by the magnitude of the estimate) must be at most 2%.
Shear deformation, 3D end effects and mesh discretization all affect this comparison.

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

## Repeated MCP load cases

The [paired benchmark](../tools/validation/repeated_loads.py) uses the Python
standard library to compare two builds or configurations of the [stdio server](mcp.md).
Each pair starts fresh processes, opens the same STEP study once per server
and solves the original load. It then applies four different, non-collinear
force vectors on the original loaded face. For the three smaller cases it
alternates which server goes first at each revision and each pair. For
`bracket-fine` it finishes one server before launching the second, reversing
the order each pair. The solves run sequentially.

Run from the repository root with [Gmsh](install-gmsh.md) installed. Use
the same toolchain, Gmsh and thread count for both builds.

```sh
before=$(mktemp -d)
git archive 0869f04 | tar -xf - -C "$before"
cargo build --release --locked --manifest-path "$before/Cargo.toml" -p rattle-mcp
cargo build --release --locked -p rattle-mcp
for model in bracket plate large-plate; do
    RAYON_NUM_THREADS=4 python3 tools/validation/repeated_loads.py \
        --before "$before/target/release/rattle-mcp" --case "$model" --runs 10
done
cargo test --release --locked -p rattle-core --lib retained_step_fields -- --ignored --nocapture
```

The script checks the selected faces against known points on each part.
It also checks the revision, applied load, true residual, force and moment
balance. All summary fields and sampled residuals except elapsed time must agree
exactly for each load. It reports samples and medians as JSON. Wall time covers the
`study_edit` and `solve` round trips through completion. The first solve is
timed separately after opening the mesh. Setup time ends at the first solver
trace point. Trace queries and resident memory measurements are outside the
timed calls. The Rust test checks every displacement, support reaction and
element stress against independent fresh solves on the same mesh. It measures
the full matrix size even above the default retention limit. Allow several
GiB of RAM for the fine bracket in that test.

These measurements compare `0869f04` with the same revision plus the
changes for repeated loads. The machine was an 18-core Apple M5 Pro with 48 GiB,
macOS 27.2.1, Rust 1.100.0, Python 3.9.6 and Gmsh 5.0.0. Each row shows
medians in milliseconds for ten first solves and 40 edit-and-solve samples
per build with four Rayon workers. Other work was running on the machine.

| STEP case | Nodes | First solve, before → after | Edit + solve, before → after | Faster edits | Retained setup |
|---|---:|---:|---:|---:|---:|
| Bracket, 2.5 mm | 25,133 | 105.7 → 95.7 | 105.3 → 76.4 | 35/40 | 37.5 MiB |
| Plate, 0.45 mm | 48,254 | 183.1 → 181.9 | 217.3 → 140.1 | 35/40 | 76.2 MiB |
| Plate, 0.32 mm | 122,683 | 280.8 → 254.3 | 318.2 → 283.0 | 38/40 | 0 MiB |

The 96 MiB cap admits both smaller setups and skips the 199.2 MiB matrix
and factors on the finer plate. That plate still benefits from using the
validated boundary once per revision. The cap counts vector capacities
and the partition tree. The script also samples process resident memory with
`ps` on macOS and Linux after five jobs, before closing each study. The
median samples in table order were 104.3 → 88.0, 195.7 → 178.6 and
514.2 → 525.2 MiB. These snapshots include meshes, results and memory the
allocator may keep after freeing work buffers. They cannot establish peak
memory or show how much storage belongs to the operator.

To isolate the benefit of the operator itself on current builds, use
`--before target/release/rattle-mcp --before-cache-mib 0 --runs 8` with
the same four workers. The original comparison used a zero-budget build.
With both builds using the faster boundary preparation, median edit + solve
time fell from 57.7 to 43.9 ms for the bracket and from 80.1 to 50.6 ms for
the 0.45 mm plate. All 32 paired edits per part were faster with retention.

Repeating the comparison against `0869f04` with `RAYON_NUM_THREADS` unset
and `--runs 8` gave 85.6 → 68.4 ms for the bracket (32/32 pairs faster)
and 104.3 → 71.4 ms for the 0.45 mm plate (30/32 pairs faster). Machine
load varied between runs. Compare times within each paired experiment.

### Fine bracket with a larger cache

Compare the default 96 MiB with 2048 MiB using the same executable. These
commands select the [Gmsh installation](install-gmsh.md) on macOS. Adjust
the path for other systems. Run the field comparison separately so file I/O
between loads cannot affect the timing run.

```sh
cargo build --release --locked -p rattle-mcp
mcp=target/release/rattle-mcp
gmsh="$HOME/Library/Application Support/Rattle FEA/gmsh/bin/gmsh"
RATTLE_GMSH="$gmsh" python3 tools/validation/repeated_loads.py \
    --before "$mcp" --after "$mcp" --case bracket-fine --after-cache-mib 2048 --runs 6
RATTLE_GMSH="$gmsh" python3 tools/validation/repeated_loads.py \
    --before "$mcp" --after "$mcp" --case bracket-fine --after-cache-mib 2048 --runs 1 --check-fields
```

The [fine bracket](../examples/bracket/bracket-fine.json) had 927,594 nodes
and 5,261,936 tetrahedra on Windows 11 with Gmsh 5.0.0. The Rust test above
measured 1,617,704,384 bytes (1,542.8 MiB) for the matrix and preconditioners.
Mesh counts and storage can vary across platforms. On this mesh a
1,536 MiB budget requires rebuilding on every load change. The first
solve always builds the matrix. Retention keeps it live through stress
recovery and between solves, in addition to the mesh and completed results.

`--check-fields` writes one temporary binary VTU at a time under `examples`,
hashes it in 1 MiB chunks and deletes it. Allow 1 GiB of free disk space.
The SHA-256 digests matched between budgets for all five loads, covering
mesh coordinates, connectivity, nodal displacements, reactions and element
stresses.

### Test a budget just below and above the matrix size

On the same Windows machine (Ryzen 9 5950X, Rust 1.100.1, Python 3.11.7,
eight Rayon workers), the 0.32 mm plate had 122,545 nodes and required
208,573,168 bytes (198.91 MiB) of operator storage. Run the following in
PowerShell with Gmsh installed.

```powershell
$env:RAYON_NUM_THREADS = "8"
python tools/validation/repeated_loads.py --before target/release/rattle-mcp.exe --case large-plate --before-cache-mib 198 --after-cache-mib 199 --runs 4
```

In this run all 16 paired edits finished sooner at 199 MiB. Median setup
time fell from 103.7 to 2.0 ms and median edit plus solve time from 603.6
to 505.8 ms. First solves took 520.6 and 544.3 ms respectively. The
machine was shared. These times apply to this plate and load sequence.
