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
and pins the two SHA-256 digests from its
[Homebrew formula](https://github.com/punnerud/homebrew-rattle/blob/f5bf69fe45f0d1a4f159bf7c357ea35df8c55e20/Formula/rattle-macos.rb).
It downloads about 125 MB into
`~/Library/Caches/rattle-fea/toolchains/rattle-native-aarch64-macos-2026-12-23c/`.
It leaves Homebrew, PATH and shell configuration unchanged.

Every invocation checks both the compiler and the library archive before
use. The compiler also has an ad hoc macOS signature, which checks file
integrity without authenticating a publisher. Builds extract the checked
library into a fresh private directory and clean it up on exit. Subsequent
builds work offline. For a checksum failure, remove the indicated cache file
and rerun setup. To uninstall, remove this release's cache directory.

**Use trusted source only.** The wrapper runs `rattle object --baseline`
and `rattle link --unproved`. This smoke test checks one numerical example.
It provides no formal proof or validation of a finite element solver.

## Compare standalone solvers

The native `--stdin` executable runs preconditioned conjugate gradients
(PCG) in single-threaded, double-precision Rattle. All decks pass the same
element, face, connectivity and restraint checks.

The general solver stores one 3×3 stiffness block per undirected edge
and shares the graph with a zero-fill incomplete Cholesky factor.
At 512 nodes and above it also tries a coarse correction. Four interpolation
weights per node come from a tetrahedron in a grid of at most 144 vertices.
The coarse stiffness comes from projecting the actual constrained mesh
onto this basis. Shifts for weak pivots affect only the preconditioner.

When the graph exceeds its 128 MiB budget, the solver checks for the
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
over-budget meshes that do not match the grid. The 128 MiB limit on
extra arrays excludes input, output, validation and ordinary PCG workspace.

For a structured comparison, use revision `232aea0` as the reference in
the build commands below. Copy [beam.json](../examples/beam.json), set
`mesh.divisions` to `[90,18,14]` for a 25,935-node control that fits the
edge graph. Then try `[46,46,46]` with `geometry.size_mm` set to
`[100,100,100]` for 103,823 nodes. Prepare each with `rattle deck` and
time both executables on that same file. For a million nodes, set the
original beam's divisions to `[99,99,99]` and time the candidate alone.
Full output includes 5,821,794 element rows and can reach 1 GB.
Block studies need no Gmsh.

For a CAD comparison use the pinned wrapper above. Revision `87e6858` provides
the matrix-free baseline. Install [Gmsh](install-gmsh.md) first. The Rust
CLI prepares each [deck](cli.md#check-the-standalone-rattle-solver) once
so both executables receive identical mesh, load and tolerance records.

```sh
cargo build --locked --release -p rattle-cli
work=$(mktemp -d target/standalone.XXXXXX)
git archive 87e6858 crates/core/src | tar -xf - -C "$work"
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
