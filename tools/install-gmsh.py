#!/usr/bin/env python3
"""Install the optional Gmsh command-line runtime for this user."""

import argparse
import hashlib
import os
import platform
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import urllib.request
import zipfile
from http.client import HTTPException
from pathlib import Path
from typing import NamedTuple

VERSION = "5.0.0"


class SDK(NamedTuple):
    archive: str
    sha256: str  # From the adjacent .sha256 file on gmsh.info.
    # Hashes of the two regular files in that verified SDK. These let us
    # recognize a repeat install offline without running an unknown program.
    executable_sha256: str
    library_sha256: str


SDKS = {
    ("Darwin", "arm64"): SDK(
        "MacOSX/gmsh-5.0.0-MacOSARM-sdk.tgz",
        "ebdb1faaee67b3e9f2f7627c4c6b381661437c2c8c4b4a512be7dbb1939f3c88",
        "d0e36d1db53cc15f1e1b276f494b1fbf3a7798aebd372e7c589f3c4a753c28cf",
        "d389b4a501f29f94224b707bbf4a42cae103f5566aa5985271b7c9e517d8bb80",
    ),
    ("Darwin", "x86_64"): SDK(
        "MacOSX/gmsh-5.0.0-MacOSX-sdk.tgz",
        "1999fb78b183b4a50a34753ad23aba6bebd844b855b914e822443c6d7c0baefe",
        "c8c1c132939b843c5b17e2fd1809e24847153a3f93bff8a52edf021959b6e1d4",
        "2fccf0504c818c61d8cd36f403faf1cd22836e1e6ae0b5f601412cb8e46e3aea",
    ),
    ("Windows", "x86_64"): SDK(
        "Windows/gmsh-5.0.0-Windows64-sdk.zip",
        "0d23773b69d41e14169dbb66ff87c9d73d31872f0ae2ac1f415f77ea598b917d",
        "baa5659f41907a6448ffb7e9b1ec96e72e1d69e2ffe552bbcf215ab6487f497a",
        "acc233a368982d54594cdde166fe39056bbc0f01dfde23b9786b6cc08b85482b",
    ),
    ("Linux", "x86_64"): SDK(
        "Linux/gmsh-5.0.0-Linux64-sdk.tgz",
        "647bb248323c01e15798eb5883405d0caff7f43c254d92181323cded1d3a39d4",
        "f273004df99d3b7a94ae3b95d8a8533eeaf026ddbd5229ddb70ae35d4f0093ba",
        "29b1e9c6951c954fe5c78c761d6778c7c40f32b882f7d300372a307feff95866",
    ),
}

# Read only the full, regular library file. Give it the name and location
# the native loader needs, without extracting any links from the archive.
LIBRARIES = {
    "Darwin": ("lib/libgmsh.5.0.0.dylib", "lib/libgmsh.5.0.dylib"),
    "Linux": ("lib/libgmsh.so.5.0.0", "lib/libgmsh.so.5.0"),
    "Windows": ("lib/gmsh-5.0.dll", "bin/gmsh-5.0.dll"),
}


def default_prefix(system):
    if system == "Windows":
        base = Path(os.environ.get("LOCALAPPDATA", ""))
        if not base.is_absolute():
            raise ValueError("Set LOCALAPPDATA or use --prefix.")
        return base / "Rattle FEA/gmsh"
    base = Path(os.environ.get("XDG_DATA_HOME", ""))
    if system == "Linux" and base.is_absolute():
        return base / "rattle-fea/gmsh"
    home = Path.home()
    if not home.is_absolute() or home == home.parent:
        raise ValueError("Set HOME to an absolute user directory or use --prefix.")
    if system == "Darwin":
        return home / "Library/Application Support/Rattle FEA/gmsh"
    return home / ".local/share/rattle-fea/gmsh"


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args):
        raise ValueError("Refusing a redirect from gmsh.info.")


def matches(path, expected):
    if path.parent.is_symlink() or path.is_symlink() or not path.is_file():
        return False
    digest = hashlib.sha256()
    with path.open("rb") as source:
        while chunk := source.read(1024 * 1024):
            digest.update(chunk)
    return digest.hexdigest() == expected


def fetch(sdk, local, destination):
    url = "https://gmsh.info/bin/" + sdk.archive
    if local:
        local = local.expanduser()
        if not local.is_file():
            raise ValueError(f"Expected an SDK archive file at {local}")
        source = local.open("rb")
    else:
        source = urllib.request.build_opener(NoRedirect).open(url, timeout=60)
    with source, destination.open("xb") as output:
        while chunk := source.read(1024 * 1024):
            if output.tell() + len(chunk) > 64 * 1024 * 1024:
                raise ValueError("Gmsh SDK exceeds 64 MiB.")
            output.write(chunk)
    if not matches(destination, sdk.sha256):
        raise ValueError(f"SHA-256 mismatch. Expected the unmodified SDK from {url}")


def extract(archive, sdk, system, exe, lib):
    root = Path(sdk.archive).stem
    windows = system == "Windows"
    reader = zipfile.ZipFile if windows else tarfile.open
    with reader(archive) as package:
        for src, dst in (("bin/" + exe.name, exe), (LIBRARIES[system][0], lib)):
            name = f"{root}/{src}"
            if windows:
                entry = package.getinfo(name)
                if entry.is_dir() or stat.S_IFMT(entry.external_attr >> 16) not in (0, stat.S_IFREG):
                    raise ValueError(f"Expected a regular file for {name}")
                stream = package.open(entry)
            else:
                entry = package.getmember(name)
                if not entry.isfile():
                    raise ValueError(f"Expected a regular file for {name}")
                stream = package.extractfile(entry)
            with stream:
                dst.parent.mkdir(exist_ok=True)
                with dst.open("xb") as output:
                    shutil.copyfileobj(stream, output)
    exe.chmod(0o755)


def check_version(exe, system):
    try:
        result = subprocess.run(
            [str(exe), "-version"], cwd=exe.parent, timeout=30,
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace",
        )
        if result.returncode or VERSION not in result.stdout.splitlines():
            raise ValueError(result.stdout.strip() or f"exit code {result.returncode}")
    except (OSError, ValueError, subprocess.TimeoutExpired) as error:
        hint = ""
        if system == "Linux":
            hint = " For missing native libraries (GLU, OpenGL, X11 or OpenMP), see docs/install-gmsh.md."
        raise ValueError(f"Gmsh {VERSION} failed its startup check. {error}{hint}") from error


def install(prefix=None, archive=None):
    system = platform.system()
    machine = platform.machine().lower()
    arch = {"amd64": "x86_64", "aarch64": "arm64"}.get(machine, machine)
    sdk = SDKS.get((system, arch))
    if not sdk:
        raise ValueError(f"No pinned Gmsh SDK for {system} {machine}.")
    prefix = (prefix or default_prefix(system)).expanduser().absolute()
    exe = Path("bin") / ("gmsh.exe" if system == "Windows" else "gmsh")
    lib = Path(LIBRARIES[system][1])

    def verified(root):
        return (
            not root.is_symlink()
            and matches(root / exe, sdk.executable_sha256)
            and matches(root / lib, sdk.library_sha256)
        )

    if os.path.lexists(prefix):
        if verified(prefix) and os.access(prefix / exe, os.X_OK):
            return prefix / exe
        raise FileExistsError(f"Leaving {prefix} untouched. Choose an unused --prefix.")

    prefix.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=prefix.parent, prefix=".gmsh-") as work:
        package = Path(work) / "sdk"
        stage = Path(work) / "runtime"
        fetch(sdk, archive, package)
        stage.mkdir(mode=0o700)
        extract(package, sdk, system, stage / exe, stage / lib)
        if not verified(stage):
            raise ValueError("SHA-256 mismatch in the extracted Gmsh runtime.")
        check_version(stage / exe, system)
        if os.path.lexists(prefix):
            raise FileExistsError(f"Destination appeared during installation. Leaving {prefix} untouched.")
        stage.rename(prefix)
    return prefix / exe


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--prefix", type=Path, help="install directory containing bin/ (default per user)")
    parser.add_argument("--archive", type=Path, help="use a local SDK archive with the same SHA-256 check")
    args = parser.parse_args()
    try:
        print(f"Gmsh {VERSION} at {install(args.prefix, args.archive)}")
    except (OSError, ValueError, RuntimeError, HTTPException, tarfile.TarError,
            zipfile.BadZipFile, KeyError) as error:
        sys.exit(f"install-gmsh: {error}")


if __name__ == "__main__":
    main()
