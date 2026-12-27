# Install Gmsh for STEP and STL meshing

Gmsh is optional. You can mesh built-in blocks without it. To install
[Gmsh 5.0.0](https://gmsh.info/) for your account, run this from the
repository root using Python 3.8 or later.

```sh
python3 tools/install-gmsh.py
```

On Windows, run `py -3 tools/install-gmsh.py`. On Apple Silicon, use a
native Python to select the arm64 build. The installer uses only the Python
standard library. It needs no administrator privileges, invokes no shell
and leaves `PATH` unchanged.

| Platform | Default executable | Official SDK checksum |
| --- | --- | --- |
| macOS arm64 | `$HOME/Library/Application Support/Rattle FEA/gmsh/bin/gmsh` | [MacOSARM](https://gmsh.info/bin/MacOSX/gmsh-5.0.0-MacOSARM-sdk.tgz.sha256) |
| macOS x64 | `$HOME/Library/Application Support/Rattle FEA/gmsh/bin/gmsh` | [MacOSX](https://gmsh.info/bin/MacOSX/gmsh-5.0.0-MacOSX-sdk.tgz.sha256) |
| Windows x64 | `%LOCALAPPDATA%\Rattle FEA\gmsh\bin\gmsh.exe` | [Windows64](https://gmsh.info/bin/Windows/gmsh-5.0.0-Windows64-sdk.zip.sha256) |
| Linux x64 | `${XDG_DATA_HOME:-$HOME/.local/share}/rattle-fea/gmsh/bin/gmsh` | [Linux64](https://gmsh.info/bin/Linux/gmsh-5.0.0-Linux64-sdk.tgz.sha256) |

The [installer](../tools/install-gmsh.py) checks the download against the
pinned SHA-256 before opening it. It stages just the executable and its
shared library, runs `gmsh -version`, then moves the pair into place. Keep
them together. A repeat run checks both files offline. If the destination
already contains a different installation or other files in place of the
expected pair, the installer stops and leaves the directory untouched.

The [CAD importer](cad.md#install-gmsh) checks `RATTLE_GMSH` and `PATH`
before the default location. To select this copy explicitly, set
`RATTLE_GMSH` to the absolute executable path printed by the installer.
Use that override if you install elsewhere with `--prefix DIR`. Choose a
new directory outside the repository. The installer creates `DIR/bin`.

For an offline install, pass `--archive FILE` with the original 5.0.0 SDK
archive for your platform. The same checksum applies. If verification
fails, download the matching SDK again from [Gmsh](https://gmsh.info/).

## Linux startup errors

The Linux SDK needs glibc and native graphics libraries even for batch
meshing. If startup reports a missing library, use your distribution's
package lookup or ask your administrator for the package that provides
that file, then rerun the installer. On Debian, `libGLU.so.1` comes from
[`libglu1-mesa`](https://packages.debian.org/trixie/amd64/libglu1-mesa/filelist),
`libXinerama.so.1` from [`libxinerama1`](https://packages.debian.org/trixie/amd64/libxinerama1/filelist)
and `libgomp.so.1` from [`libgomp1`](https://packages.debian.org/trixie/amd64/libgomp1/filelist).
The installer does not change system packages.

## Test in a temporary directory

Run `python3 tools/test_install_gmsh.py` for offline tests. Set
`RATTLE_GMSH_SDK` to the path of a matching local SDK archive to include
the native test. It checks the version, writes a 2 mm cube to STEP,
imports it again and checks the mesh for tetrahedra.
