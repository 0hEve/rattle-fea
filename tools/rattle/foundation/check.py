"""Build and test the standalone solver with Rattle Foundation on x86-64."""

import argparse
import hashlib
import json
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


def check_summary(command, deck, header, rows):
    result = subprocess.run(
        [*command, "--summary"], input=deck, text=True, capture_output=True, check=True, timeout=30
    )
    if not result.stdout.endswith("\n") or any(c.isspace() for c in result.stdout[:-1]):
        raise SystemExit(f"Expected one compact JSON line, got {result.stdout!r}")
    report = json.loads(result.stdout)
    summary = report["summary"]

    # Reduce the original deck and full field records independently.
    lines = deck.splitlines()
    n, m = map(int, lines[0].split()[:2])
    forces = [list(map(float, line.split()[6:])) for line in lines[1:n + 1]]
    nodes = [list(map(float, row[2:])) for row in rows[:n]]
    lengths = [math.hypot(*node[:3]) for node in nodes]
    vm = [float(row[-1]) for row in rows[n:]]
    work = math.fsum(f[k] * u[k] for f, u in zip(forces, nodes, strict=True) for k in range(3))
    applied = [math.fsum(axis) for axis in zip(*forces)]
    reaction = [math.fsum(node[k] for node in nodes) for k in range(3, 6)]
    if (
        report["mesh"] != {"nodes": n, "elements": m}
        or summary["iterations"] != int(header[1])
        or summary["relative_residual"] != float(header[2])
        or summary["max_displacement_node"] != lengths.index(max(lengths))
        or not math.isclose(summary["max_displacement_mm"], max(lengths), rel_tol=1e-13)
        or summary["max_von_mises_element"] != vm.index(max(vm))
        or summary["max_von_mises_mpa"] != max(vm)
        or not math.isclose(summary["strain_energy_n_mm"], 0.5 * work, rel_tol=1e-13)
    ):
        raise SystemExit(f"Summary disagrees with full fields: {report}")
    for key, expected in {
        "applied_n": applied,
        "reaction_n": reaction,
        "imbalance_n": [f + r for f, r in zip(applied, reaction)],
    }.items():
        if not all(
            math.isclose(x, y, rel_tol=1e-13, abs_tol=1e-14)
            for x, y in zip(summary[key], expected, strict=True)
        ):
            raise SystemExit(f"Expected {key}={expected}, got {summary[key]}")


def check_solution(command, deck, expected, absolute):
    _, _, _, _, tolerance, limit = deck.splitlines()[0].split()
    result = subprocess.run(
        command, input=deck, text=True, stdout=subprocess.PIPE, check=True, timeout=30
    )
    header, *rows = [line.split() for line in result.stdout.splitlines()]
    if (
        len(header) != 3 or header[0] != "solution"
        or not 0 < int(header[1]) <= int(limit) or not 0 <= float(header[2]) <= float(tolerance)
    ):
        raise SystemExit(f"Unexpected convergence record: {header}")
    for row, reference in zip(rows, expected, strict=True):
        if tuple(row[:2]) != reference[:2] or not all(
            math.isclose(float(value), want, rel_tol=1e-10, abs_tol=absolute)
            for value, want in zip(row[2:], reference[2:], strict=True)
        ):
            raise SystemExit(f"Expected {reference}, got {row}")
    check_summary(command, deck, header, rows)
    print(" ".join(header), flush=True)


def check_column(command, cells, limit):
    # One row of unit cubes. Symmetry planes permit Poisson contraction.
    # A 1 MPa end traction is shared by the two triangles. An extra 7 N
    # at the origin acts only on the support reaction.
    nodes = []
    expected = []
    for x in range(cells + 1):
        for z in range(2):
            for y in range(2):
                weight = (2 if y == z else 1) / 6
                fx = weight if x == cells else (7 if x == y == z == 0 else 0)
                # Locked Y loads cancel except for 1 N. A naive sum loses it.
                fy = (1e20, 1, -1e20)[x] if y == z == 0 and x < 3 else 0
                rx = -weight - fx if x == 0 else 0
                expected.append(
                    ("node", str(len(nodes)), x / 1000, -y / 4000, -z / 4000, rx, -fy, 0)
                )
                nodes.append(f"{x} {y} {z} {int(x == 0)} {int(y == 0)} {int(z == 0)} {fx} {fy} 0")
    tets = []
    for x in range(cells):
        for first, second in [(4, 5), (5, 1), (1, 3), (3, 2), (2, 6), (6, 4)]:
            expected.append(("tet", str(len(tets)), 1, 0, 0, 0, 0, 0, 1))
            tets.append(" ".join(str(4 * x + i) for i in [0, first, second, 7]))

    def deck(steps):
        header = f"{len(nodes)} {len(tets)} 1000 0.25 1e-10 {steps}"
        return "\n".join([header, *nodes, *tets, ""])

    check_solution(command, deck(limit), expected, 1e-9)
    for args in (command, [*command, "--summary"]):
        check_rejected(args, deck(16), "status=1 iterations=16")
    # Free the X translation. Large problems must pass the same preflight.
    for i in range(4):
        fields = nodes[i].split()
        fields[3] = "0"
        nodes[i] = " ".join(fields)
    check_rejected(command, deck(limit), "supports leave a free rigid translation or rotation")


def check_deck(executable):
    # Same mixed traction case as the Apple Silicon test in crates/core/tests/numerics.rs.
    deck = Path(__file__).with_name("mixed-tet.txt").read_text(encoding="ascii")
    command = [executable, "--stdin"]
    expected = [
        ("node", "0", 0, 0, 0, -20, -20, -23),
        ("node", "1", 0.0075, 0, 0, 0, 7, 9),
        ("node", "2", 0.105, 0.015, 0, 0, 0, 8),
        ("node", "3", 0.135, 0.12, 0.0225, 0, 0, 0),
        ("tet", "0", 24, 30, 36, 42, 48, 54, math.sqrt(21060)),
    ]
    check_solution(command, deck, expected, 1e-12)
    check_column(command, 24, 40)
    check_column(command, 256, 200)
    for args in (command, [*command, "--summary"]):
        check_rejected(args, deck.replace("0 1 2 3", "0 1 2 4"), "invalid zero-based node index")
    # Individual loads on locked Z components are finite, but their sum overflows.
    overflow = deck.replace("1 1 1 0 0 0", "1 1 1 0 0 1e308").replace("1 1 4 0 0", "1 1 4 0 1e308")
    check_rejected([*command, "--summary"], overflow, "nonfinite force resultant")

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
    print("Bar, mixed traction, columns, JSON summary, iteration limit, support and topology checks passed")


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
