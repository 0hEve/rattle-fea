# Run Rattle on Apple Silicon

Use an Apple Silicon Mac running macOS 13 or later with Xcode Command Line
Tools. Run these commands from the repository root.

```sh
tools/rattle/rattle-mac --setup
tools/rattle/rattle-mac tools/rattle/example/main.rt
```

The second command compiles a native arm64 executable, runs it and returns its
exit status. Expect `residual norm = 5`. Setup is optional. The first build
fetches missing assets automatically. To keep the executable for later,
provide an output path with `-o`.

```sh
mkdir -p target
tools/rattle/rattle-mac tools/rattle/example/main.rt -o target/residual
./target/residual
```

## Optimized standalone build

For repeated solves, put `--release` before the source file. The first
release build downloads an additional 142 MB. To cache those files ahead
of time, run `tools/rattle/rattle-mac --release --setup`.

```sh
mkdir -p target
tools/rattle/rattle-mac --release crates/core/src/main.rt -o target/rattle-release &&
  target/rattle-release &&
  target/rattle-release --stdin < tools/rattle/foundation/mixed-tet.txt
```

The built-in axial check should report 0.005 mm tip motion, a −1000 N X
reaction and 10 MPa axial stress. The mixed-load case should return stress
components `24 30 36 42 48 54` MPa to rounding error.

The pinned compiler rejects native ARM64 `object -O3`. Release mode follows
[MPE's experimental `--unproved-o3` route](https://github.com/punnerud/rattle-mpe/blob/bd47722632181c559a14b83027a2ad6f332b5c89/rattle/tools/rattle-mac/README.md#commands).
Rattle writes its intermediate representation (MIR) for the application and
seven library crates. MPE's Python helper translates it to LLVM and Apple
Clang compiles it at `-O3`. This uses the Xcode Command Line Tools, tested
with Python 3.9.6 and Apple Clang 21.0.0 on macOS 27.2.1. The standalone
solver remains single-threaded.

The [macOS packager](build.md#optional-standalone-rattle-solver) uses
`--release` for `rattle-native`. Unsupported operations stop the build.
There is no automatic retry. Omit `--release` from the wrapper command
to build a local baseline executable. This remains the default for
`tools/rattle/test`. Investigate any disagreement between successful
builds before using the results.

To time the two build modes, compile the same source twice with different
output paths. Prepare a [deck](cli.md#check-the-standalone-rattle-solver)
once and run each executable with `--stdin --summary` on that file. Check
both exit codes and compare the JSON before comparing wall times.

## Check both compilers

Run `tools/rattle/test` with a local Rust compiler. The script looks for
`$RUSTC`, then `rustc` on PATH, then an installed stable toolchain via
`rustup`. Only this comparison needs Rust.

Both entry points use [the same numerical source](../tools/rattle/example/residual.rt)
directly. The example computes the residual `b - A x` for a diagonal matrix,
checks the three components `[3, -4, 0]` and checks their Euclidean norm.
The script also compares each program's output to the expected line.

| Entry point | How it loads a sibling module |
| --- | --- |
| [Rattle](../tools/rattle/example/main.rt) | `mod residual;` looks for `residual.rt`. The entry point returns a `u8` exit code. |
| [Rust](../tools/rattle/example/main.rs) | `#[path = "residual.rt"] mod residual;` gives Rust the explicit extension. |

Use the same pattern for a crate with multiple modules. Pass its `main.rt`
to `tools/rattle/rattle-mac`. Keep `#[path]` in the Rust host. This Rattle
release rejects it in `.rt` files. For nested modules, `mod inner;` inside
`kernel.rt` reads `kernel/inner.rt`. The example exercises `f64`, arrays,
slices, `Vec`, indexing, loops and `sqrt`. One further difference matters
for owned data. Rattle requires a value that goes out of scope to support
`Drop`. For a custom structure containing a vector, unpack its fields with
`let Output { values, count } = compute();` or return a tuple. The Rattle
`Drop` derive is unavailable in Rust.

## What runs locally

The [wrapper](../tools/rattle/rattle-mac) uses the independent
[Rattle MPE 2026.12.23.3 prerelease](https://github.com/punnerud/rattle-mpe/releases/tag/rattle-native-aarch64-macos-2026-12-23c)
and pins the SHA-256 digests from its
[Homebrew formula](https://github.com/punnerud/homebrew-rattle/blob/f5bf69fe45f0d1a4f159bf7c357ea35df8c55e20/Formula/rattle-macos.rb).
The compiler and library bundle take about 125 MB in
`~/Library/Caches/rattle-fea/toolchains/rattle-native-aarch64-macos-2026-12-23c/`.
Release mode also checks the formula's source archive at `bd477226` before
extracting the library sources, LLVM helpers and runtime. The wrapper leaves
Homebrew, PATH and shell configuration unchanged.

Every invocation checks both the compiler and the library archive before
use. The compiler also has an ad hoc macOS signature, which checks file
integrity without authenticating a publisher. Builds extract the checked
library into a fresh private directory and clean it up on exit. Subsequent
builds work offline. For a checksum failure, remove the indicated cache file
and rerun setup. To uninstall, remove this release's cache directory.

**Use trusted source only.** The default build runs `rattle object --baseline`
and `rattle link --unproved`. Neither build mode provides a formal proof.

## Compare standalone solvers

The native `--stdin` executable runs preconditioned conjugate gradients
(PCG) in single-threaded, double-precision Rattle. All decks pass the same
element, face, connectivity and restraint checks.

The general solver stores one 3×3 stiffness block per undirected edge
and shares the graph with a zero-fill incomplete Cholesky factor.
It accumulates the nine coefficients of each block directly in element
order.

At 512 nodes and above the solver also tries a coarse correction. Each
node gets four interpolation weights from a tetrahedron in a background
grid. The solver projects the actual constrained mesh onto this basis,
including every edge across the grid. It measures the required bandwidth
from those edges before allocating the projected matrix and its factor.
Shifts for weak pivots affect only the preconditioner.

At 80,000 nodes and above the solver first checks for the
[block mesher's](../crates/core/src/mesh/block.rs) exact coordinates,
node order and six ordered tetrahedra per cell. A match can use 27 stiffness
stencils per level and a [symmetric geometric multigrid cycle](../crates/core/src/grid/standalone.rt).
It uses the [shared grid arithmetic](../crates/core/src/grid/math.rt) for Tet4
stiffness, damped Jacobi smoothing and a direct solve on at most 64 coarse
nodes. Restriction is the transpose of trilinear interpolation. Component
locks apply on every level.

The original element operator checks the free residual `b - Ku` and
recovers reactions and stresses in deck order. Any extra iterations use
the remaining budget. It handles the entire solve for meshes with fewer
than 32 nodes, limits below 16 iterations, failed factorizations or
over-budget meshes that do not match the grid.

### Limit sparse workspace

The default ceiling for **extra sparse arrays** is 2,048 MiB. The solver
allocates for the actual mesh. Input, output, validation, ordinary PCG
vectors and allocator overhead are separate, so total process memory
can exceed that ceiling. Set `RATTLE_FEA_SPARSE_MIB` on the executable
to lower it. Use `128` for the previous limit or `0` to skip sparse
assembly. The solver caps parsed limits at 2,048. Invalid values disable
sparse assembly. A budget fallback prints a diagnostic on stderr and
keeps stdout available for results. The grid solver has a separate
128 MiB bound. Below 80,000 nodes, it can still handle an exact block
when the sparse graph exceeds its allowance.

```sh
RATTLE_FEA_SPARSE_MIB=128 target/rattle-native --stdin < part.deck
```

For `N` nodes, `T` tetrahedra, `E` unique edges and `C` coarse vertices,
the conservative estimate in bytes is

```text
344 N + 24 T + 152 E + 144 C² + 36,872
```

The estimate includes both 3×3 blocks per edge, all six column IDs per
tetrahedron before compaction, refinement links, the largest possible
neighbor row and two full-width coarse matrices. The solver checks one
edge per tetrahedron before building the graph and checks the actual
count before allocating the blocks. It spends only the remaining space
on the coarse matrices, with `C ≤ 1,536`, `32 C ≤ N` and `C² ≤ 5 N`.
If even eight coarse vertices would exceed the allowance, the fine
factor still runs alone.

For example, one million nodes, six million tetrahedra, eight million
edges and 1,536 coarse vertices give an estimated 1,949.1 MiB. This is
a sizing example. Actual edge counts and peak memory depend on the mesh.

### Time matching decks

For a structured comparison, use revision `232aea0` as the reference in
the build commands below. Copy [beam.json](../examples/beam.json), set
`mesh.divisions` to `[90,18,14]` for a 25,935-node control that fits the
edge graph. Then try `[46,46,46]` with `geometry.size_mm` set to
`[100,100,100]` for 103,823 nodes. Prepare each with `rattle deck` and
time both executables on that same file. For a million nodes, set the
original beam's divisions to `[99,99,99]` and time the candidate alone.
Full output includes 5,821,794 element rows and can reach 1 GB.
Block studies need no Gmsh.

For a CAD comparison use the pinned wrapper above for both builds.
Revision `bbb75cb` has the 128 MiB limit. For an older matrix-free
baseline, substitute `87e6858`. Install [Gmsh](install-gmsh.md) first. The Rust
CLI prepares each [deck](cli.md#check-the-standalone-rattle-solver) once
so both executables receive identical mesh, load and tolerance records.

```sh
cargo build --locked --release -p rattle-cli
work=$(mktemp -d target/standalone.XXXXXX)
git archive bbb75cb crates/core/src | tar -xf - -C "$work"
tools/rattle/rattle-mac "$work/crates/core/src/main.rt" -o "$work/reference"
tools/rattle/rattle-mac crates/core/src/main.rt -o "$work/candidate"
target/release/rattle deck examples/plate.json > "$work/plate.deck"
target/release/rattle deck examples/bracket/bracket.json > "$work/bracket.deck"
for part in plate bracket; do
  for build in reference candidate; do
    "$work/$build" --stdin < "$work/$part.deck" > "$work/$part.$build"
    head -1 "$work/$part.$build"
  done
  for build in reference candidate candidate reference reference candidate; do
    echo "$part $build"
    /usr/bin/time -l "$work/$build" --stdin < "$work/$part.deck" > /dev/null
  done
done
```

Check each `solution` header against the requested iteration limit and
relative tolerance. Compare matching record IDs and compute
`‖candidate − reference‖₂ / ‖reference‖₂` separately for displacements,
reactions, the six stress components together and von Mises stress.
Report the median wall time and maximum resident set size. Timings include
startup, parsing, validation, assembly, PCG, recovery and text formatting.
Meshing and compilation happen outside the timed runs.

### Reproduce the large STEP comparison

Use the same `work` directory and candidate executable. Both cases use
the example supports and loads, a relative tolerance of `1e-8` and a
5,000-iteration limit. The old memory limit sends both decks to matrix-free
PCG, which can take tens of minutes. To isolate the other changes, build
a third executable from `1f889b8` with only its sparse allowance raised
to 2,048 MiB.

```sh
unset RATTLE_FEA_SPARSE_MIB
cp examples/cad/plate.step examples/bracket/bracket.step "$work/"
sed 's@cad/plate.step@plate.step@;s/1\.65/0.32/;s/1e-10/1e-8/' \
  examples/plate.json > "$work/large-plate.json"
sed 's/2\.5,/1.28,/;s/1\.25,/0.64,/' \
  examples/bracket/bracket.json > "$work/large-bracket.json"
git archive 1f889b8 crates/core/src | tar -xf - -C "$work"
sed -i '' 's/const BUDGET: usize = 128 /const BUDGET: usize = 2048 /' \
  "$work/crates/core/src/serial_edges.rt"
tools/rattle/rattle-mac "$work/crates/core/src/main.rt" -o "$work/raised"
for part in large-plate large-bracket; do
  target/release/rattle deck "$work/$part.json" > "$work/$part.deck"
  for build in reference raised candidate candidate raised raised candidate; do
    echo "$part $build"
    /usr/bin/time -l "$work/$build" --stdin < "$work/$part.deck" > "$work/$part.$build"
    head -1 "$work/$part.$build"
  done
done
```

On an Apple M5 Pro with 48 GiB of memory, macOS 27.2.1, Gmsh 5.0.0 and
the pinned Rattle MPE wrapper, the 0.32 mm plate had 122,683 nodes and
666,852 tetrahedra. The 1.28 mm bracket had 109,499 nodes and 557,170
tetrahedra. Each reference ran once. The other builds show median wall
time and maximum resident set size (RSS) across three runs per deck.
The machine was shared with other work. All runs wrote full fields.

| STEP | Build | Iterations | Wall (s) | Peak RSS (MiB) | True relative residual |
| --- | --- | ---: | ---: | ---: | ---: |
| Plate | Reference | 2,554 | 1,496.95 | 93.5 | 9.94e-9 |
| Plate | Raised limit only | 73 | 29.48 | 244.1 | 8.63e-9 |
| Plate | Candidate | 35 | 21.00 | 247.8 | 8.43e-9 |
| Bracket | Reference | 3,121 | 1,492.86 | 78.6 | 6.93e-9 |
| Bracket | Raised limit only | 120 | 31.99 | 215.8 | 9.63e-9 |
| Bracket | Candidate | 66 | 22.09 | 222.8 | 9.70e-9 |

Across displacements, reactions, stress tensors and von Mises stress, the
largest relative field difference from the reference was `1.73e-9` on
the plate and `2.47e-10` on the bracket. Reassembling the free forces from
the emitted stresses reproduced both candidate residuals within `1e-20`.
