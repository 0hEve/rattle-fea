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

Extract the whole archive. The versioned folder also contains the `rattle`
command and the `rattle-mcp` server (`.exe` on Windows). When configuring an
MCP client, point its command at the absolute path of the extracted server.
The desktop uses native eframe with the glow OpenGL renderer. On Linux, run
it in an X11 or Wayland session with working OpenGL drivers and a desktop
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
- **Ubuntu 24.04** — Install the native libraries used by the desktop build.

```sh
sudo apt-get update
sudo apt-get install -y --no-install-recommends \
  build-essential pkg-config libgl-dev libegl-dev libssl-dev \
  libx11-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev \
  libxkbcommon-dev libwayland-dev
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

On Apple Silicon, also run `tools/rattle/test`. When the core entry point is
present, run `tools/rattle/rattle-mac crates/core/src/main.rt`. The macOS job
runs these same checks using the [pinned Rattle MPE compiler](rattle-toolchain.md).
Rust builds the portable binaries on all three platforms. The separate Rattle
run checks shared numerical source and supplies no formal proof.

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

The [packager](../packaging/package.py) builds
the release binaries with `--locked` for the native Rust host, so a separate
release build is optional. It writes one archive to `dist/`. Use
`--out-dir PATH` to choose another folder.

The packager renders the [original mesh icon](../packaging/rattle-fea.svg)
with hash-pinned resvg-py 0.6.0. It uses `iconutil` for the Mac bundle,
links a multi-size icon into the Windows desktop executable with the Windows
SDK and includes a 512 px PNG for a Linux launcher. It normalizes archive
metadata, extracts the archive and compares each file with its staged copy.
On macOS it also checks the extracted plist and signature. Native SDK and
linker versions can still affect binary contents.

## Optional Gmsh

For STEP and STL meshing, install the standalone [Gmsh executable](https://gmsh.info/#Download)
separately. Download the build for your architecture, extract it and add the
directory containing `gmsh` or `gmsh.exe` to the launching process's `PATH`.
For a Mac app bundle the executable is inside `Gmsh.app/Contents/MacOS/`.
Check `gmsh -version` in the same environment that launches Rattle FEA.
A graphical launcher or MCP client can have a different search path from
your terminal. Gmsh is external and the archives never include it.

## What a successful job verifies

Check the job for each target separately. A green job covers the tests
present in that revision, a native release build and archive checks. A stub
can build and run zero tests. Verify desktop launch, rendering, CLI and MCP
behavior, CAD import and [engineering results](verification-plan.md) separately
on the intended system.
