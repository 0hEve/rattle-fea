# Sparse Tet4 performance

The imported-solid solver uses preconditioned conjugate gradients (PCG).
The new preconditioner combines a local block incomplete Cholesky solve
with a correction for displacement errors that vary slowly across the part.
It leaves the tetrahedral stiffness, component constraints, loads, PCG
iteration and true residual test unchanged.

## How it works

The existing graph separators divide the incomplete factor into independent
subtrees. Counting their row lengths first lets workers factor both children
concurrently, then process the separator. Weak pivots still trigger a full
restart with a shift, with diagonal scaling as the last fallback.

Starting at 8,192 nodes, a second solve runs alongside the local one.
A Cartesian grid over the bounding box supplies eight trilinear weights
per mesh node. The interpolation matrix `P` uses these weights separately
for each displacement component and has zero rows at locked components.
Before masking, it can represent every affine displacement, including
translations and infinitesimal rotations.

The coarse stiffness is assembled from the actual mesh as `G = Pᵀ K P`.
A grid cell over a hole contributes no invented material. Restriction uses
the transpose of the same interpolation. On the free components the
combined inverse approximation is

```text
B = B_local + 0.5 P (G + δ I)⁻¹ Pᵀ
```

The fixed positive weight damps overlap with the local solve. The second
term is positive semidefinite and the local term is positive definite.
The shift `δ = 1e-10 × max(diag(G))` handles unused or weakly supported
basis functions. It is applied only to the coarse factor.

The grid grows along its longest spacing, up to 1,536 vertices and at
most one vertex per 64 fine nodes. Its banded Cholesky factor uses at
most the storage of one fine displacement vector. Each fine node stores
one grid index and three local coordinates. Long edges that exceed the
band, invalid extents or a failed coarse factorization disable the entire
coarse term. The fine operator always keeps all edges.

The background grid can represent bending cheaply along a long straight
part. On geometries with narrow gaps, disconnected pieces or a large
fraction of empty space, it can have too few independent modes for some
regions. Iteration counts depend on the part and its supports.

## Reproduce the comparison

Use an optimized build and run the cases one at a time on the same machine.
Set `RATTLE_GMSH` to an absolute [Gmsh CLI path](cad.md) for the STEP cases.
Use the same Gmsh build, thread count and Rust toolchain for both revisions.
The CAD test prints a fingerprint of node coordinates, connectivity and
boundary tags to check that the plate meshes match.

To isolate the preconditioner, make two clean copies of main at `53e44a1`,
which includes the PCG residual update. Add the same test harness to
both and copy the new solver into the second one. The million-node test
is already in that revision. Run these commands from the repository root.

```sh
reference=$(mktemp -d)
candidate=$(mktemp -d)
git archive 53e44a1 | tar -xf - -C "$reference"
git archive 339eb61c crates/core/tests/sparse_cad.rs | tar -xf - -C "$reference"
cp -R "$reference/." "$candidate/"
git archive 339eb61c crates/core/src/sparse.rs crates/core/src/sparse | tar -xf - -C "$candidate"
```

In each directory, prebuild the tests and then run them separately.
To measure maximum resident memory on macOS, prefix each timed command
with `/usr/bin/time -l`. Leave `RAYON_NUM_THREADS` unset for the default
worker count.

```sh
cargo test --release -p rattle-core --test sparse --test sparse_cad --no-run
cargo test --release -p rattle-core --test sparse million_nodes -- --ignored --nocapture
cargo test --release -p rattle-core --test sparse_cad plate_025 -- --ignored --nocapture
cargo test --release -p rattle-core --test sparse_cad plate_016 -- --ignored --nocapture
cargo test --release -p rattle-core --test sparse_cad thin_025 -- --ignored --nocapture
cargo test --release -p rattle-core --test sparse_cad thin_016_stopping_decision -- --ignored --nocapture
```

Run `cargo test -p rattle-core --test sparse` for the smaller numerical
checks. On Apple Silicon the shared kernels can also be exercised with
`cargo test -p rattle-core --test sparse rattle_sparse_kernels -- --ignored`
using the [pinned Rattle toolchain](rattle-toolchain.md).

## Measured results

These are single paired release runs on an 18-core Apple M5 Pro with
48 GiB of memory running macOS 27.2.1, Rust 1.100.0, Rayon 1.12.0 and
the Gmsh 5.0.0 arm64 SDK with OpenCASCADE 8.0.1. The importer used HXT
with a limit of eight meshing threads. Other work was running on the
machine, so wall time and peak resident memory can vary. The reference
and two-level runs used the same `53e44a1` source outside the sparse solver
and tests. All runs used the same true relative residual target of `1e-8`.

| Case | Nodes | Tetrahedra | Iterations before → after | Solve in s before → after | Speedup | True residual after |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Warped, shuffled bending | 1,000,000 | 5,821,794 | 742 → 59 | 22.462 → 2.089 | 10.8× | 8.68e-9 |
| STEP plate, 0.25 mm | 246,954 | 1,382,596 | 886 → 40 | 4.086 → 0.320 | 12.8× | 8.45e-9 |
| STEP plate, 0.16 mm | 895,619 | 5,216,860 | 1,403 → 49 | 27.529 → 1.285 | 21.4× | 7.60e-9 |
| STEP cantilever, 0.25 mm | 102,326 | 498,959 | 3,954 → 36 | 8.079 → 0.140 | 57.8× | 6.51e-9 |

For shuffled bending, solve time adds setup and PCG. Setup fell from
1.468 to 0.534 s and PCG from 20.994 to 1.555 s. A separate element loop
recovered the free residual as 8.68e-9 and the net Y force as 3.74e-7 N.
Maximum resident memory rose from 1,982 to 2,075 MiB, about 4.7%.

For STEP, solve time is the integrated `solve_seconds` including setup,
stress and reaction recovery. Each run imported the original geometry.
The plate used [the example STEP file](../examples/cad/plate.step),
a fully fixed negative X end, +1,000 N total on the positive X end,
Young's modulus 200,000 MPa and Poisson's ratio 0.3.

| Plate size | Matching mesh fingerprint | Mesh + solve in s before → after | Speedup | Peak MiB before → after |
| --- | --- | ---: | ---: | ---: |
| 0.25 mm | `24609530b02c6d2a` | 5.463 → 1.781 | 3.1× | 672 → 692 |
| 0.16 mm | `91897d26de8cdcf4` | 32.506 → 5.875 | 5.5× | 2,174 → 2,088 |

Meshing took 4.590 s of the 5.875 s on the finer plate. Its maximum
displacement was 0.001665828 mm and its peak element von Mises stress
was 25.124066 MPa. Compared with the reference, the absolute changes were
below 4e-14 mm and 2.5e-8 MPa respectively. The X reaction was
−999.99999997 N. Fingerprints use Rust's `DefaultHasher` and are meant
for same-toolchain comparisons. Mesh counts can vary with Gmsh builds.

### Slender beam and stopping accuracy

The cantilever test generates a temporary 150 × 5 × 2.5 mm STEP box,
fixes `step:1` at X = 0 and applies −5 N total in Y on `step:2` at
X = 150 mm. Young's modulus is 70,000 MPa and Poisson's ratio is zero.
At 0.25 mm the mean Y displacement of tip nodes was −3.06144 mm in both
runs. The Euler–Bernoulli estimate was −3.08571 mm. The Y reaction was
+5.00000000003 N with the two-level solver.

At 0.16 mm the two-level solver alone stalled near `1.15e-8`, consistent
with small displacement updates rounding away in double precision.
Restarting PCG from the recomputed residual did not reach the requested
`1e-8` in 5,000 iterations.

The sparse solver now tries **one coordinate sweep** if a failed true
residual check is no better than the previous failed check and is within
twice the tolerance. For each free component with stiffness column `c`,
it adds `(cᵀr)/(cᵀc)` to the stored displacement and updates the working
residual with the actual rounded change. It reuses two PCG vectors and
counts the sweep as one iteration. Only an improvement measured by a
fresh `b − Ku` is kept. If the result still misses tolerance, ordinary
PCG restarts with the remaining budget. A solve can still fail.

On the machine above, both builds meshed 351,453 nodes and 1,864,082
tetrahedra with fingerprint `d3569c9c2c9e8cd7`. In one release run with
the default budget, the baseline returned no fields after 72.446 s at
`1.14357e-8`. The updated solve took 0.652 s and reached `9.49156e-9`
at iteration 53. A separate assembly from element stresses measured
`9.49157e-9`. Mean tip motion was −3.07666 mm and the Y reaction was +5 N.

The diagnostic normally caps this case at 96 iterations. In three pairs
of runs, median time in `solve` was 1.013 s before (limit reached) and
0.613 s after (converged). The 0.25 mm control took 36 iterations and
reached `6.51032e-9` in both builds, with medians of 0.130 and 0.132 s.
These timings exclude meshing and independent verification. Mesh and
rounding differences can change the stopping point on another build.

To isolate the sweep, use the same test on two copies of `6ade4dd`.
Run from the repository root with `RATTLE_GMSH` set as above.

```sh
before=$(mktemp -d)
after=$(mktemp -d)
git archive 6ade4dd | tar -xf - -C "$before"
git archive a042dd44 crates/core/tests/common crates/core/tests/sparse_cad.rs | tar -xf - -C "$before"
cp -R "$before/." "$after/"
git archive a042dd44 crates/core/src/lib.rs crates/core/src/solve.rs crates/core/src/pcg.rt \
    crates/core/src/sparse.rs crates/core/src/sparse/blocks.rt | tar -xf - -C "$after"
for dir in "$before" "$after"; do
    (cd "$dir" && cargo test --release --locked -p rattle-core --test sparse_cad thin_ -- --ignored --nocapture --test-threads=1)
done
```

For the longer comparison, change `Some(96)` to `Some(5000)` in both
temporary copies of `crates/core/tests/sparse_cad.rs` and rerun the loop.
The [small regression](../crates/core/tests/pcg_residual.rs) needs no Gmsh.

### Independent field check

The [validation script](../tools/validation/plate.py) uses a temporary
copy of the plate with 0.76 mm spacing and the example's `1e-10` target
when run with `--two-level`. It checks which solver actually ran and pins
the Python dependencies, including scikit-fem 13.0.0 and SciPy 1.18.1.
From the repository root, run the following command with uv.

```sh
uv run tools/validation/plate.py --two-level --cli target/release/rattle
```

On the resulting 11,984 nodes and 55,671 elements, PCG reached 8.47e-11
in 45 iterations. Against the independent assembly and direct solve, the
maximum absolute differences were 9.44e-15 mm in displacement, 3.30e-11 N
in reactions, 6.09e-10 MPa in the stress tensor and 5.28e-10 MPa in
von Mises stress.
