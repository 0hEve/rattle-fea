# Build and package Rattle FEA

The [Native builds workflow](../.github/workflows/native.yml) runs on pull
requests into `main`, pushes to `main` and manual dispatch. Open a run in
**Actions → Native builds** and download the archive for your machine from
**Artifacts**. Each successful job keeps its archive for 14 days. The workflow
doesn't publish GitHub releases.

| Native runner | Archive suffix | Desktop entry point |
| --- | --- | --- |
| macOS 15, Apple Silicon | `macos-arm64.zip` | `Rattle FEA.app` |
| Windows Server 2025, x64 MSVC | `windows-x64.zip` | `rattle-desktop.exe` |
| Ubuntu 24.04, x64 GNU | `linux-x64.tar.gz` | `./rattle-desktop` |

Extract the whole archive and read `GETTING_STARTED.txt`. The versioned folder
also contains the `rattle` command and the `rattle-mcp` server (`.exe` on
Windows), the standalone `install-gmsh.py` script and compact example studies.
Every archive includes `THIRD-PARTY-NOTICES.txt` for the Rust dependencies
and egui's bundled Hack, Noto Emoji, Ubuntu Light and emoji-icon-font.
Keep the `examples/` layout intact. The [CLI](cli.md) resolves CAD paths
relative to the study file. To try the block without Gmsh, run
`./rattle solve examples/bar.json` in the extracted folder. In PowerShell,
use `.\rattle.exe solve examples\bar.json`.

In your [MCP client](mcp.md), use the absolute path of the extracted server
as the command. Pass `--root` and the path to a dedicated study directory
as separate arguments.

The desktop uses native eframe with the glow OpenGL renderer. On Linux,
run it in an X11 or Wayland session with working OpenGL drivers and a desktop
portal for file dialogs. The Linux package uses system libraries, so older
distributions may need a local build.

The macOS app has an ad hoc signature. It has no Developer ID signature or
Apple notarization, so macOS may block a downloaded copy. The Windows build
is unsigned. Build from a trusted checkout if needed.

## Build from source

Install [rustup](https://rustup.rs/) and the platform build tools. Use a
native shell and run the commands below from the repository root.

- **macOS** — Install the Xcode Command Line Tools with `xcode-select --install`.
  The Rattle compiler check needs Apple Silicon and macOS 13 or later.
- **Windows** — Install Visual Studio Build Tools with **Desktop development
  with C++**, the x64 MSVC toolchain and the Windows SDK, including `rc.exe`.
- **Ubuntu 24.04** — Install the desktop build tools and the native libraries
  for the Gmsh tests, including OpenGL and OpenMP for headless meshing.

```sh
sudo apt-get update
sudo apt-get install -y --no-install-recommends \
  build-essential pkg-config libgl-dev libegl-dev libssl-dev \
  libx11-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev \
  libxkbcommon-dev libwayland-dev libglu1-mesa libgl1 libgomp1 \
  libx11-6 libxext6 libxinerama1 libxfixes3 libxcursor1 libxft2 \
  libxrender1 libfontconfig1 zlib1g
```

CI pins Rust 1.100.0. Select it for the current shell with
`export RUSTUP_TOOLCHAIN=1.100.0` on macOS and Linux or
`$env:RUSTUP_TOOLCHAIN = "1.100.0"` in PowerShell.

```sh
rustup toolchain install 1.100.0 --profile minimal --component rustfmt
cargo fmt --all --check
cargo test --workspace --locked
cargo build --workspace --release --locked
```

For desktop development, use `cargo run -p rattle-desktop`. The unbundled
release binaries are in `target/release/` with Cargo's default settings.

On Apple Silicon, run `tools/rattle/test` to compare the Rust and Rattle
examples. To check the standalone solver directly, run
`tools/rattle/rattle-mac crates/core/src/main.rt` from a trusted checkout.

## Check desktop rendering

Each native job reuses the debug build for the [snapshot test](../crates/desktop/tests/native_snapshot.rs).
It opens an OpenGL window, solves the cantilever and checks a temporary PNG
for stress colors in the middle of the viewport, away from the legend.
A blank view or an outline alone fails. Run it locally in a desktop session.

```sh
cargo test --locked -p rattle-desktop --test native_snapshot -- --ignored
```

macOS uses system OpenGL. On headless Ubuntu 24.04, add Xvfb and Mesa
[LLVMpipe](https://docs.mesa3d.org/drivers/llvmpipe.html) to the build dependencies.

```sh
sudo apt-get install -y --no-install-recommends libxi6 libxrandr2 libxkbcommon-x11-0 \
  xvfb xauth libgl1-mesa-dri libglx-mesa0 libegl-mesa0
env -u WAYLAND_DISPLAY -u WAYLAND_SOCKET LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe \
  xvfb-run -a -s '-screen 0 1600x1000x24' \
  cargo test --locked -p rattle-desktop --test native_snapshot -- --ignored
```

The Windows runner uses LLVMpipe from the
[mesa-dist-win 26.3.3 MSVC release](https://github.com/pal1000/mesa-dist-win/releases/tag/26.3.3).
CI checks the [published SHA-256](https://api.github.com/repos/pal1000/mesa-dist-win/releases/tags/26.3.3)
before extracting the two [x64 OpenGL DLLs](https://docs.mesa3d.org/drivers/llvmpipe.html#windows)
beside the debug executable. It removes both when the step exits. No driver
is installed system-wide or included in the release archive.

## Make a portable package

Use CPython 3.14.8 to match CI. Create a virtual environment and activate it
in the shell where you will run the packager.

| Shell | Create | Activate |
| --- | --- | --- |
| macOS or Linux | `python3.14 -m venv .venv` | `source .venv/bin/activate` |
| Windows PowerShell | `py -3.14 -m venv .venv` | `.\.venv\Scripts\Activate.ps1` |

Run the same two commands on every platform.

```sh
python -m pip install --only-binary=:all: --require-hashes -r packaging/requirements.txt
python packaging/package.py
```

The [packager](../packaging/package.py) builds the release binaries with
`--locked` for the native Rust host, so a separate release build is optional.
It writes one archive to `dist/`. Use `--out-dir PATH` to choose another folder.

The packager renders the [original mesh icon](../packaging/rattle-fea.svg)
with hash-pinned resvg-py 0.6.0. It uses `iconutil` for the Mac bundle,
links a multi-size icon into the Windows desktop executable with the Windows
SDK and includes a 512 px PNG for a Linux launcher. It normalizes archive
metadata, extracts the archive and compares each file with its staged copy.
On macOS it also checks the extracted plist and signature. Native SDK and
linker versions can still affect binary contents.

### Dependency notices

The [notice generator](../packaging/dependency_notices.py) matches Cargo's
release build output to locked metadata for the native target. It includes
build dependencies and procedural macros. Each crate version appears once
across the three programs, and identical texts share a number. The generator
reads the registry sources Cargo fetched, including the four font notices.
For crates that omit upstream files, it uses version-specific entries and
[bundled texts](../packaging/notices/). Review those entries when updating
dependencies. A missing license text stops packaging.

Run `python packaging/test_notices.py` in the packaging environment to test
the generator. To package offline, install the pinned Python wheel and run
`cargo fetch --locked` first. Then set `CARGO_NET_OFFLINE=true` in your shell
and run `python packaging/package.py`. The optional standalone compiler and
Gmsh have separate setup steps below.

## Optional standalone Rattle solver

Run `python packaging/package.py --with-rattle` to add `rattle-native`
(`rattle-native.exe` on Windows) and [runtime notices](../packaging/RATTLE-NOTICES.txt).
The desktop, `rattle` and `rattle-mcp` still use the accelerated Rust host.
The extra binary runs the serial [Rattle solver](../crates/core/src/main.rt).
It takes a prepared Tet4 mesh through `--stdin`. Use `rattle solve` for
large studies such as `examples/axial-1m.json` and the fine CAD examples.

Use trusted source and inputs only. Neither preview build provides a
formal proof. The build downloads and verifies the pinned
toolchain for your platform. The archive excludes the compiler.

- On Apple Silicon, the packager uses [Rattle MPE's optimized build](rattle-toolchain.md#optimized-standalone-build)
  with Apple Clang at `-O3`. It requires macOS 13 or later and Xcode Command
  Line Tools. Before packaging offline, run `tools/rattle/rattle-mac --release --setup`
  once online to cache the compiler, libraries and LLVM helper sources.
  A build or numerical check failure stops packaging. For a local baseline
  comparison, run `tools/rattle/rattle-mac crates/core/src/main.rt -o target/rattle-baseline`.
- [Rattle Foundation](rattle-foundation.md) requires Python 3.12 or newer
  to build. Use x64 Windows 10, 11 or Server 2022 and later, or x86-64 Linux
  with AVX2.

Run `./rattle-native` or `.\rattle-native.exe` inside the extracted folder
for an axial check. See the [deck format and mesh limits](cli.md#check-the-standalone-rattle-solver)
before piping a study into the solver.

CI enables the flag for pushes and manual runs on `main`, and for pull
requests from owners, members or collaborators using branches in this
repository. Other runs skip the preview compiler and build the three Rust
programs. Trusted Mac builds also run the two-compiler example.

## Optional Gmsh

The portable packages exclude Gmsh. To mesh STEP and STL models, install
the official Gmsh 5.0.0 runtime for your account with Python 3.8 or later.
The [installer](install-gmsh.md) checks the SDK download and extracted files
against pinned SHA-256 digests and leaves your `PATH` unchanged.

| Working directory | macOS or Linux | Windows PowerShell |
| --- | --- | --- |
| Extracted download | `python3 install-gmsh.py` | `py -3 install-gmsh.py` |
| Repository root | `python3 tools/install-gmsh.py` | `py -3 tools/install-gmsh.py` |

If another Gmsh is already on `PATH`, set `RATTLE_GMSH` to the absolute
executable path printed by the installer to select that installation.
See the [CAD guide](cad.md) for lookup order and mesh settings.

To reproduce the CI checks after installation, run the following from the
repository root in the packaging environment. Omit `--with-rattle` to test
CAD without the preview compiler.

```sh
python -I tools/test_install_gmsh.py
cargo test --locked -p rattle-core --test cad -- --ignored
cargo test --locked -p rattle-cli --test cli cad_bars -- --ignored
cargo test --locked -p rattle-mcp -- --ignored --skip million_node --test-threads=1
python packaging/package.py --check-cad --check-scale --with-rattle
```

## What a successful job verifies

Each native runner tests the locked workspace, installs Gmsh, exercises STEP
and STL import and checks the end faces and solutions of both CAD bars.
Before uploading, the packager extracts the archive and runs each program.

- The desktop must accept `--help` and reject an unknown option. Both checks
  use process exit codes so they also work with the Windows GUI executable.
- The CLI solves `examples/bar.json`. CI adds `--check-cad` to solve both
  CAD bars and the [pressurized sphere](convergence.md#optional-pressurized-sphere).
  The sphere checks outward motion, projected loads, support reactions and
  moment balance with three separate symmetry planes.
- CI also passes `--check-scale` to solve the [million-node cantilever](performance.md#check-million-node-bending)
  with the extracted CLI. It checks the node and element counts, residual,
  force and moment balance, bending direction and mean tip displacement.
  Leave this flag off to package locally without the large solve.
- The packager runs `rattle-mcp --print-config --root examples`, verifies
  both absolute paths and uses that configuration from a different working
  directory. It checks tool discovery, point selection and weighted mean
  parameters, then solves the bar over stdio and checks the final trace sample.
- With `--with-rattle`, the extracted solver must pass the built-in axial bar
  and [mixed-load mesh and invalid input checks](rattle-foundation.md#build-and-test).
  For each CLI study above, the packager also prepares a temporary deck and
  runs the extracted `rattle-native --stdin --summary`. It checks mesh counts,
  convergence, force balance, peak displacement, peak von Mises stress and
  strain energy against the CLI. This compares two implementations on the
  same problem. Mesh convergence needs a separate check.

Each bar must meet its residual target and reproduce 0.005 mm extension,
10 MPa peak von Mises stress and a −1,000 N X reaction within the
[axial test tolerances](../crates/cli/tests/cli.rs). Check each platform's
job separately. Verify interactive graphics, client configuration and
[engineering results](verification-plan.md) on the intended system.
