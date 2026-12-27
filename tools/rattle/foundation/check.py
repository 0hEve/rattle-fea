"""Build and test the standalone solver with Rattle Foundation on x86-64."""

import argparse
import hashlib
import math
import platform
import shutil
import subprocess
import sys
import tarfile
import tempfile
import urllib.request
import zipfile
from pathlib import Path


ROOT = Path(__file__).resolve().parents[3]
RELEASE = "https://github.com/rattle-foundation/rattle/releases/download/v0.1.0-preview.3"
PACKAGES = {
    "Linux": (
        "rattle-x86_64-linux.tar.xz",
        "4da9a5f0d677e3e6c56fc35fc55dec74e419c25be3ac5f7b04e38fb0ba0eff5c",
    ),
    "Windows": (
        "rattle-x86_64-windows.zip",
        "24a5d4f15f8e4712d31774f7571c2892dad3d7e10b92c27a9a87917ee1acf698",
    ),
}
LIBRARIES = "core,os,access,heap,global,alloc,std"


def unpack(work, system, local_archive):
    name, expected = PACKAGES[system]
    archive = work / name
    if local_archive:
        shutil.copyfile(local_archive, archive)
    else:
        print(f"Downloading {name}", flush=True)
        url = f"{RELEASE}/{name}"
        with urllib.request.urlopen(url, timeout=90) as src, archive.open("wb") as dst:
            shutil.copyfileobj(src, dst)

    with archive.open("rb") as src:
        actual = hashlib.file_digest(src, "sha256").hexdigest()
    if actual != expected:
        raise SystemExit(f"SHA-256 mismatch for {name}: got {actual}, expected {expected}")
    print(f"Verified {name}  {actual}", flush=True)

    if system == "Windows":
        with zipfile.ZipFile(archive) as package:
            package.extractall(work)
    else:
        # Skip the multi-gigabyte proof kit. Keep the standard library's relative symlinks.
        with tarfile.open(archive, "r|xz") as package:
            for entry in package:
                name = entry.name.removeprefix("rattle-x86_64-linux/")
                if name == "rattle" or name.startswith("std/"):
                    package.extract(entry, work, filter="data")


def build(work, system):
    target = f"x86_64-{system.lower()}"
    suffix = ".exe" if system == "Windows" else ""
    kit = work / f"rattle-{target}"
    compiler = kit / f"rattle{suffix}"
    executable = work / f"solver{suffix}"
    interfaces = [f"{lib}={kit / 'std' / lib}.rti" for lib in LIBRARIES.split(",")]
    subprocess.run([compiler, "--version"], check=True)
    subprocess.run(
        [
            compiler, "build", "--unproved", "-O3", "--target", target,
            "--library-crates", LIBRARIES, "--crate-name", "app", "--output", executable,
            *interfaces, f"app=crates/core/src/main.rt,{LIBRARIES}",
        ],
        cwd=ROOT, check=True, timeout=300,
    )
    return executable


def check_bar(executable):
    # main.rt checks all nodes, stresses, reactions, energy and convergence before printing.
    bar = subprocess.run([executable], check=True, text=True, stdout=subprocess.PIPE, timeout=30)
    print(bar.stdout, end="", flush=True)
    if not bar.stdout.startswith("Axial bar: 8 nodes, 6 Tet4 elements\n"):
        raise SystemExit("Missing axial bar results")
    values = dict(field.split("=") for field in bar.stdout.partition("\n")[2].split())
    if not 0 < int(values["iterations"]) <= 100 or not 0 <= float(values["relative_residual"]) <= 1e-11:
        raise SystemExit("Axial bar failed to converge")
    for key, expected in {
        "mean_tip_ux_mm": 0.005,
        "reaction_x_n": -1000,
        "sigma_xx_mpa": 10,
        "max_von_mises_mpa": 10,
        "strain_energy_n_mm": 2.5,
    }.items():
        if not math.isclose(float(values[key]), expected, rel_tol=1e-8):
            raise SystemExit(f"Expected {key}={expected}, got {values[key]}")


def check_rejected(command, deck, reason):
    rejected = subprocess.run(command, input=deck, text=True, capture_output=True, timeout=30)
    if rejected.returncode != 1 or rejected.stdout or reason not in rejected.stderr:
        raise SystemExit(f"Expected rejection for {reason!r}, got {rejected}")


def check_deck(executable):
    # Same mixed traction case as the Apple Silicon test in crates/core/tests/numerics.rs.
    deck = Path(__file__).with_name("mixed-tet.txt").read_text(encoding="ascii")
    command = [executable, "--stdin"]
    result = subprocess.run(
        command, input=deck, text=True, stdout=subprocess.PIPE, check=True, timeout=30
    )
    print(result.stdout, end="", flush=True)
    header, *rows = [line.split() for line in result.stdout.splitlines()]
    if (
        len(header) != 3 or header[0] != "solution"
        or not 0 < int(header[1]) <= 20 or not 0 <= float(header[2]) <= 1e-12
    ):
        raise SystemExit(f"Unexpected convergence record: {header}")
    expected = [
        ("node", "0", 0, 0, 0, -20, -20, -23),
        ("node", "1", 0.0075, 0, 0, 0, 7, 9),
        ("node", "2", 0.105, 0.015, 0, 0, 0, 8),
        ("node", "3", 0.135, 0.12, 0.0225, 0, 0, 0),
        ("tet", "0", 24, 30, 36, 42, 48, 54, math.sqrt(21060)),
    ]
    for row, reference in zip(rows, expected, strict=True):
        if tuple(row[:2]) != reference[:2] or not all(
            math.isclose(float(value), want, rel_tol=1e-10, abs_tol=1e-12)
            for value, want in zip(row[2:], reference[2:], strict=True)
        ):
            raise SystemExit(f"Expected {reference}, got {row}")

    check_rejected(command, deck.replace("0 1 2 3", "0 1 2 4"), "invalid zero-based node index")

    # A clamped unit tet with +1 N at its tip used to converge even with a
    # duplicated element or an unloaded body free to rotate about edge 0-1.
    base = [
        "0 0 0 1 1 1 0 0 0",
        "1 0 0 1 1 1 0 0 0",
        "0 1 0 1 1 1 0 0 0",
        "0 0 1 0 0 0 0 0 1",
    ]
    for points, extra, reason in [
        ([], ["1 2 0 3"], "duplicate tetrahedron"),
        (["0 -1 0", "0 0 -1"], ["0 1 4 5"], "full faces"),
        (["0 0 2"], ["1 2 0 4"], "same side"),
        (["0 0 -1", "0 0 -2"], ["1 0 2 4", "1 0 2 5"], "non-manifold"),
    ]:
        nodes = base + [f"{point} 0 0 0 0 0 0" for point in points]
        header = f"{len(nodes)} {1 + len(extra)} 200000 0 1e-12 20"
        check_rejected(command, "\n".join([header, *nodes, "0 1 2 3", *extra, ""]), reason)
    print("Axial bar, mixed traction, invalid index and mesh topology checks passed")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", type=Path, help="use a local copy of the release archive")
    parser.add_argument("-o", "--output", type=Path, help="save the executable at a new path")
    args = parser.parse_args()
    if sys.version_info < (3, 12):
        parser.error("requires Python 3.12 or newer")
    system = platform.system()
    if system not in PACKAGES or platform.machine().lower() not in ("x86_64", "amd64"):
        parser.error("requires x86-64 Linux or Windows")
    if args.output and args.output.exists():
        parser.error(f"refusing to overwrite {args.output}")
    with tempfile.TemporaryDirectory(prefix="rattle-fea-") as directory:
        work = Path(directory)
        unpack(work, system, args.archive)
        executable = build(work, system)
        check_bar(executable)
        check_deck(executable)
        if args.output:
            with executable.open("rb") as src, args.output.open("xb") as dst:
                shutil.copyfileobj(src, dst)
            args.output.chmod(0o700)


if __name__ == "__main__":
    main()
