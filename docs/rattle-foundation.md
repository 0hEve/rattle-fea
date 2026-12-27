# Run the Rattle solver on Linux and Windows

Use Python 3.12 or newer on x86-64 Linux with AVX2 or x64 Windows 10,
Windows 11 or Windows Server 2022 and later. Run the commands from the
repository root. On Apple Silicon, use [Rattle MPE](rattle-toolchain.md).

**Use trusted source and inputs only.** This independent compiler is an
unaudited preview. The builds use `--unproved` and provide no formal proof.

## Build and test

On Linux, run `python3 -I tools/rattle/foundation/check.py`. In Windows
PowerShell, run `python -I tools/rattle/foundation/check.py`. The
[script](../tools/rattle/foundation/check.py) downloads the matching release
archive, checks its SHA-256 before extraction and runs the compiler in a
temporary setup. It makes no global installation or PATH changes. For an
offline build, pass `--archive PATH` with the original archive. The same
checksum check applies.

The script compiles [main.rt](../crates/core/src/main.rt) with `kernel.rt`,
`pcg.rt`, `serial.rt`, `serial_edges.rt` and the shared Rattle kernels in
`sparse/blocks.rt` and `sparse/transfer.rt`. It calls `rattle` or
`rattle.exe` directly with `build --unproved -O3`, an explicit
`--target x86_64-linux` or `--target x86_64-windows` and the release's
precompiled standard library. No Cargo or Rust compiler is required.

The script checks the compiled executable with the following cases.

1. The built-in 8-node, 6-element axial bar must converge to a relative
   residual of at most 1e-11. Expect 0.005 mm mean tip displacement,
   −1000 N reaction, 10 MPa axial and von Mises stress, and 2.5 N·mm
   strain energy.
2. The [external mesh](../tools/rattle/foundation/mixed-tet.txt) exercises
   `--stdin` with the mixed loads from the [Mac test](../crates/core/tests/numerics.rs).
   The script checks the relative residual against 1e-12, all four nodes'
   displacements and reactions, all six stress components and von Mises stress.
3. Columns of 100 and 1,028 nodes exercise the edge factor and the coarse
   correction. Check all fields against a 1 MPa axial solution with Poisson
   contraction and an extra 7 N applied at a support. Both must reject a
   16-step budget and a missing restraint without writing a solution.
4. An out-of-range index, a duplicate tetrahedron, an edge-only connection,
   two owners on the same side of a face and three owners of a face must each
   produce exit code 1, a diagnostic and no solution output. See the
   [standalone mesh requirements and limitations](cli.md#check-the-standalone-rattle-solver).

## Keep the tested executable

Use `-o` with a new filename in an existing folder. Only the tested solver
is kept. These examples send the external mesh to it again.

Linux

```sh
mkdir -p target
python3 -I tools/rattle/foundation/check.py -o target/rattle-native
target/rattle-native --stdin < tools/rattle/foundation/mixed-tet.txt
```

Windows PowerShell

```powershell
New-Item -ItemType Directory -Force target | Out-Null
python -I tools/rattle/foundation/check.py -o target/rattle-native.exe
Get-Content -Raw tools/rattle/foundation/mixed-tet.txt | .\target\rattle-native.exe --stdin
```

Run the executable with `--help` for the node, load and tetrahedron record
format. It reads a prepared mesh in mm, N and MPa.

## Pinned toolchain and CI

[Rattle Foundation v0.1.0-preview.3](https://github.com/rattle-foundation/rattle/releases/tag/v0.1.0-preview.3)
publishes these [SHA-256 checksums](https://github.com/rattle-foundation/rattle/releases/download/v0.1.0-preview.3/SHA256SUMS).
The script pins both values. A mismatch stops the build.

| Archive | SHA-256 |
| --- | --- |
| `rattle-x86_64-linux.tar.xz` | `4da9a5f0d677e3e6c56fc35fc55dec74e419c25be3ac5f7b04e38fb0ba0eff5c` |
| `rattle-x86_64-windows.zip` | `24a5d4f15f8e4712d31774f7571c2892dad3d7e10b92c27a9a87917ee1acf698` |

The [Rattle numerics workflow](../.github/workflows/rattle-numerics.yml)
uses Python 3.14.8 on Ubuntu 24.04 and Windows Server 2025. It runs on
manual dispatch from `main` and relevant pull requests to `main` from
owners, members and collaborators using branches in this repository.
It skips fork pull requests, requests read-only access to repository
contents, persists no checkout credentials and uses no repository secrets.
