"""Package the desktop, CLI, MCP server and optional standalone Rattle solver."""

import argparse
import contextlib
import filecmp
import gzip
import json
import math
import os
from pathlib import Path
import plistlib
import runpy
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile
import zipfile

import resvg_py

import dependency_notices


HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
FOUNDATION = ROOT / "tools/rattle/foundation/check.py"
PLATFORMS = {
    "aarch64-apple-darwin": "macos-arm64",
    "x86_64-pc-windows-msvc": "windows-x64",
    "x86_64-unknown-linux-gnu": "linux-x64",
}
# Keep an explicit list. Local models and generated results can coexist with
# the project examples and must never be shipped by a recursive directory copy.
EXAMPLES = (
    "axial-1m.json",
    "cantilever-1m.json",
    "bar.json",
    "beam.json",
    "bar-step.json",
    "bar-stl.json",
    "plate.json",
    "plate-local.json",
    "plate-fine.json",
    "bracket/bracket.json",
    "bracket/bracket-fine.json",
    "bracket/bracket.step",
    "sphere/sphere.json",
    "sphere/octant.step",
    "cad/bar.step",
    "cad/bar.stl",
    "cad/plate.step",
    "cad/plate.stl",
)


def run(*args, cwd=ROOT):
    subprocess.run(args, cwd=cwd, check=True)


def png(size):
    return resvg_py.svg_to_bytes(
        svg_path=str(HERE / "rattle-fea.svg"),
        width=size,
        height=size,
        skip_system_fonts=True,
    )


def windows_resource(work):
    # ICO directory entries point at PNG images. A zero width denotes 256 pixels.
    sizes = [16, 24, 32, 48, 64, 128, 256]
    directory = bytearray(struct.pack("<HHH", 0, 1, len(sizes)))
    images = bytearray()
    for size in sizes:
        image = png(size)
        offset = 6 + 16 * len(sizes) + len(images)
        side = size % 256
        directory.extend(struct.pack("<BBBBHHII", side, side, 0, 0, 1, 32, len(image), offset))
        images.extend(image)
    (work / "rattle.ico").write_bytes(directory + images)
    (work / "rattle.rc").write_text('1 ICON "rattle.ico"\n', encoding="ascii")

    rc = shutil.which("rc.exe")
    if not rc:
        sdk = Path(os.environ["ProgramFiles(x86)"]) / "Windows Kits/10/bin"
        rc = max(sdk.glob("10.*/x64/rc.exe"), default=None)
    if not rc:
        raise SystemExit("Install the Windows SDK with the MSVC C++ build tools (rc.exe).")
    run(rc, "/nologo", "/fo", "rattle.res", "rattle.rc", cwd=work)
    return work / "rattle.res"


def build(host, work):
    # Metadata also lists optional crates that Cargo never builds. Collect the
    # actual package IDs, including cached artifacts, across both Windows builds.
    built = set()

    def compile_packages(command, *args):
        output = subprocess.check_output([
            "cargo", command, "--locked", "--offline", "--release", "--target", host,
            "--message-format=json-render-diagnostics", *args,
        ], cwd=ROOT)
        for message in map(json.loads, output.splitlines()):
            if message["reason"] == "compiler-artifact":
                built.add(message["package_id"])

    if PLATFORMS[host] == "windows-x64":
        resource = windows_resource(work)
        compile_packages("build", "-p", "rattle-cli", "-p", "rattle-mcp")
        # Link the icon only into the desktop executable, leaving both CLIs alone.
        desktop = ["-p", "rattle-desktop", "--bin", "rattle-desktop"]
        compile_packages("rustc", *desktop, "--", "-C", f"link-arg={resource}")
    else:
        compile_packages("build", "--workspace")
    return built


def mac_app(desktop, folder, version):
    app = folder / "Rattle FEA.app"
    contents = app / "Contents"
    (contents / "MacOS").mkdir(parents=True)
    (contents / "Resources").mkdir()
    shutil.copy(desktop, contents / "MacOS")
    iconset = folder.parent / "Rattle.iconset"
    iconset.mkdir()
    for size in (16, 32, 128, 256, 512):
        (iconset / f"icon_{size}x{size}.png").write_bytes(png(size))
        (iconset / f"icon_{size}x{size}@2x.png").write_bytes(png(2 * size))
    run("iconutil", "-c", "icns", iconset, "-o", contents / "Resources/Rattle.icns")
    bundle_version = version.split("-")[0].split("+")[0]
    info = {
        "CFBundleName": "Rattle FEA",
        "CFBundleDisplayName": "Rattle FEA",
        "CFBundleIdentifier": "io.github.0heve.rattle-fea",
        "CFBundleInfoDictionaryVersion": "6.0",
        "CFBundlePackageType": "APPL",
        "CFBundleExecutable": desktop.name,
        "CFBundleIconFile": "Rattle.icns",
        "CFBundleShortVersionString": bundle_version,
        "CFBundleVersion": bundle_version,
        "NSHighResolutionCapable": True,
    }
    (contents / "Info.plist").write_bytes(plistlib.dumps(info))
    run("codesign", "--force", "--sign", "-", "--timestamp=none", app)


def stage(release, folder, platform, version):
    folder.mkdir()
    shutil.copy(HERE / "GETTING_STARTED.txt", folder)
    shutil.copy(ROOT / "tools/install-gmsh.py", folder)
    examples = ROOT / "examples"
    for name in EXAMPLES:
        source = examples / name
        if source.resolve() != source:
            raise SystemExit(f"Refusing a linked example: {name}")
        destination = folder / "examples" / name
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, destination)

    suffix = ".exe" if platform == "windows-x64" else ""
    for name in ("rattle", "rattle-mcp"):
        shutil.copy(release / (name + suffix), folder)
    desktop = release / ("rattle-desktop" + suffix)
    if platform == "macos-arm64":
        mac_app(desktop, folder, version)
    else:
        shutil.copy(desktop, folder)
        if platform == "linux-x64":
            (folder / "rattle-fea.png").write_bytes(png(512))


def stage_rattle(folder, platform):
    solver = folder / ("rattle-native.exe" if platform == "windows-x64" else "rattle-native")
    if platform == "macos-arm64":
        run("tools/rattle/rattle-mac", "--release", "crates/core/src/main.rt", "-o", solver)
    else:
        run(sys.executable, "-I", FOUNDATION, "-o", solver)
    shutil.copy(HERE / "RATTLE-NOTICES.txt", folder)
    return solver.name


def mode(file):
    return 0o755 if file.stat().st_mode & 0o111 else 0o644


def archive(folder, platform):
    # Normalize order, timestamps, permissions and ownership across builders.
    files = sorted(path for path in folder.rglob("*") if path.is_file())
    if platform == "linux-x64":
        path = folder.parent / f"{folder.name}.tar.gz"
        with (
            gzip.GzipFile(path, "wb", mtime=0) as stream,
            tarfile.open(fileobj=stream, mode="w") as tar,
        ):
            for file in files:
                info = tarfile.TarInfo(file.relative_to(folder.parent).as_posix())
                info.mode = mode(file)
                info.size = file.stat().st_size
                with file.open("rb") as data:
                    tar.addfile(info, data)
    else:
        path = folder.parent / f"{folder.name}.zip"
        with zipfile.ZipFile(path, "w") as bundle:
            for file in files:
                entry = zipfile.ZipInfo(file.relative_to(folder.parent).as_posix())
                entry.create_system = 3
                entry.external_attr = (0o100000 | mode(file)) << 16
                bundle.writestr(entry, file.read_bytes(), compress_type=zipfile.ZIP_DEFLATED)
    return path


def verify(package, folder, platform):
    check = folder.parent / "check"
    if platform == "macos-arm64":
        run("ditto", "-x", "-k", package, check)
        app = check / folder.name / "Rattle FEA.app"
        run("plutil", "-lint", app / "Contents/Info.plist")
        run("codesign", "--verify", "--strict", "--verbose", app)
    else:
        shutil.unpack_archive(package, check)
    for file in folder.rglob("*"):
        if file.is_file():
            extracted = check / file.relative_to(folder.parent)
            mode_changed = platform != "windows-x64" and mode(file) != mode(extracted)
            if mode_changed or not filecmp.cmp(file, extracted, shallow=False):
                raise SystemExit(f"Archive changed the contents or executable bit of {file.name}")
    return check / folder.name


def check_bar(source, result, tolerance):
    if not (
        result["relative_residual"] <= tolerance
        and abs(result["max_displacement_mm"] - 0.005) < 5e-9
        and abs(result["max_von_mises_mpa"] - 10.0) < 1e-5
        and abs(result["reaction_n"][0] + 1000.0) < 0.001
    ):
        raise SystemExit(f"{source} failed the axial check: {result}")
    print(f"{source} passed the axial check.")


def check_cantilever(report):
    """Exercise all three million displacement components in the extracted build."""
    mesh, result = report["mesh"], report["summary"]
    # Uniform traction on the end face gives 2U = Fz * area-mean tip motion.
    # Allow for shear, the three-dimensional clamp and Tet4 discretization.
    force = -1000.0
    tip = 2 * result["strain_energy_n_mm"] / force
    estimate = force * 624**3 / (3 * 200000 * (39**4 / 12))
    if not (
        (mesh["nodes"], mesh["elements"]) == (1_000_000, 5_694_624)
        and 0 <= result["relative_residual"] <= report["solver"]["relative_tolerance"] <= 1e-8
        and math.dist(result["applied_n"], [0, 0, force]) < 1e-6
        and math.dist(result["reaction_n"], [0, 0, -force]) < 1e-3
        and math.hypot(*result["imbalance_moment_n_mm"]) < 0.1
        and abs(tip / estimate - 1) <= 0.02
        and result["max_displacement_vector_mm"][2] <= tip
    ):
        raise SystemExit(f"Packaged cantilever failed the million-node check: {result}")
    print(f"Packaged CLI passed 1,000,000-node bending with mean tip Z {tip:.6f} mm.")


def check_sphere(report):
    """Test pressure direction and three different symmetry restraints on a curved STEP part."""
    result = report["summary"]
    # Each axis sees the projection of the 1 MPa bore onto a quarter disk of
    # radius 10 mm. The analytical radial motion at the bore is 0.00004 mm.
    # Allow for the faceted pressure surface in this small demo mesh.
    force = math.pi * 10**2 / 4
    if not (
        result["relative_residual"] <= report["solver"]["relative_tolerance"]
        and len(result["applied_n"]) == 3
        and all(math.isclose(f, force, rel_tol=0.02) for f in result["applied_n"])
        and math.dist(result["reaction_n"], [-f for f in result["applied_n"]]) < 1e-3
        and math.hypot(*result["imbalance_moment_n_mm"]) < 0.02
        and math.isclose(result["max_displacement_mm"], 4e-5, rel_tol=0.05)
        and math.sumprod(result["max_displacement_position_mm"], result["max_displacement_vector_mm"]) > 0
    ):
        raise SystemExit(f"Packaged sphere failed the pressure and symmetry check: {result}")
    print("Packaged CLI sphere/sphere.json passed the pressure and symmetry check.")


def smoke_mcp(server, examples):
    # Follow the same setup as GETTING_STARTED, then launch from another directory.
    config = json.loads(subprocess.check_output(
        [server, "--print-config", "--root", "examples"], cwd=server.parent, timeout=30
    ))["mcpServers"]["rattle-fea"]
    command = Path(config["command"])
    args = config["args"]
    if not (
        command.is_absolute() and command.samefile(server)
        and len(args) == 2 and args[0] == "--root"
        and Path(args[1]).is_absolute() and Path(args[1]).samefile(examples)
    ):
        raise SystemExit("Packaged MCP configuration points outside the extracted study folder")

    def request(request_id, method, **params):
        params["_meta"] = {
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientCapabilities": {},
        }
        return json.dumps({
            "jsonrpc": "2.0", "id": request_id, "method": method, "params": params
        }) + "\n"

    key = {"request_key": "packaged-bar", "wait_ms": 1000}
    requests = (
        request(1, "tools/list")
        + request(2, "tools/call", name="study_open", arguments={**key, "study_path": "bar.json", "solve": True})
        + request(3, "tools/call", name="job", arguments={**key, "trace": True})
    )
    output = subprocess.check_output(
        [command, *args], cwd=server.parent.parent, input=requests.encode(), timeout=30
    )
    replies = output.splitlines()
    if len(replies) != 3:
        raise SystemExit(f"Expected three MCP replies, received {len(replies)}")
    results = []
    for request_id, line in enumerate(replies, 1):
        reply = json.loads(line)
        if (
            reply.get("jsonrpc") != "2.0" or reply.get("id") != request_id
            or "error" in reply
        ):
            raise SystemExit(f"Unexpected MCP reply to request {request_id}")
        if request_id == 1:
            tools = {t["name"]: t["inputSchema"]["properties"] for t in reply["result"]["tools"]}
            required = {
                "materials", "study_open", "study_inspect", "faces", "study_edit",
                "solve", "job", "probe", "section", "results", "view", "write", "study_close",
            }
            if required - tools.keys():
                raise SystemExit(f"Missing packaged MCP tools: {sorted(required - tools.keys())}")
            for name, field in (
                ("faces", "point_mm"), ("results", "point_mm"),
                ("probe", "include_means"), ("view", "section"),
            ):
                if field not in tools[name]:
                    raise SystemExit(f"Packaged MCP server lacks {name}.{field}")
            continue
        if reply["result"].get("isError") is not False:
            raise SystemExit(f"Unexpected MCP tool error: {reply}")
        results.append(reply["result"]["structuredContent"])
    opened, job = results
    if opened["job_id"] != job["job_id"] or job["state"] != "succeeded":
        raise SystemExit(f"MCP did not complete the requested job: {job}")
    if job["trace"][-1]["relative_residual"] != job["summary"]["relative_residual"]:
        raise SystemExit("The convergence trace does not end at the reported residual")
    check_bar("Packaged MCP bar.json", job["summary"], opened["solver"]["relative_tolerance"])


def check_standalone(cli, solver, study, reference):
    """Run the extracted Rattle compiler output on a deck from the extracted CLI."""
    # A million-node deck is too large to buffer in a Python bytes object.
    with tempfile.TemporaryFile() as deck:
        subprocess.run([cli, "deck", study], cwd=cli.parent, stdout=deck, check=True, timeout=120)
        deck.seek(0)
        output = subprocess.check_output(
            [solver, "--stdin", "--summary"], cwd=cli.parent, stdin=deck, timeout=600
        )
    report = json.loads(output)
    result, expected = report["summary"], reference["summary"]
    if not (
        all(report["mesh"][k] == reference["mesh"][k] for k in ("nodes", "elements"))
        and 0 <= result["relative_residual"] <= reference["solver"]["relative_tolerance"]
        and math.dist(result["applied_n"], expected["applied_n"]) < 1e-6
        and math.dist(result["reaction_n"], expected["reaction_n"]) < 1e-3
        and math.hypot(*result["imbalance_n"]) < 1e-3
        and all(
            math.isclose(result[k], expected[k], rel_tol=1e-6)
            for k in ("max_displacement_mm", "max_von_mises_mpa", "strain_energy_n_mm")
        )
    ):
        raise SystemExit(f"Standalone Rattle disagrees with the CLI on {study}: {report}")
    print(f"Packaged Rattle matched the CLI on {study} ({report['mesh']['nodes']:,} nodes).")


def smoke_test(folder, platform, check_cad, check_scale, solver=None):
    suffix = ".exe" if platform == "windows-x64" else ""
    desktop = folder / ("rattle-desktop" + suffix)
    if platform == "macos-arm64":
        desktop = folder / "Rattle FEA.app/Contents/MacOS/rattle-desktop"
    # Windows GUI apps may have no console. Check both Clap exit codes directly.
    for option, expected in (("--help", 0), ("--invalid-option", 2)):
        process = subprocess.run(
            [desktop, option], cwd=folder, stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=30,
        )
        if process.returncode != expected:
            raise SystemExit(f"Desktop {option} exited {process.returncode}: {process.stdout!r}")

    cli = folder / ("rattle" + suffix)

    def solve(study):
        path = "examples/" + study
        command = [cli, "solve", path]
        report = json.loads(subprocess.check_output(command, cwd=folder, timeout=120))
        if solver:
            check_standalone(cli, folder / solver, path, report)
        return report

    studies = ["bar.json"]
    if check_cad:
        studies.extend(["bar-step.json", "bar-stl.json"])
    for study in studies:
        report = solve(study)
        check_bar(f"Packaged CLI {study}", report["summary"], report["solver"]["relative_tolerance"])
    if check_cad:
        check_sphere(solve("sphere/sphere.json"))
    if check_scale:
        check_cantilever(solve("cantilever-1m.json"))
    smoke_mcp(folder / ("rattle-mcp" + suffix), folder / "examples")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out-dir", type=Path, default=ROOT / "dist")
    parser.add_argument(
        "--with-rattle", action="store_true",
        help="use the pinned preview compiler to include rattle-native (trusted source only)",
    )
    parser.add_argument(
        "--check-cad", action="store_true", help="also solve the CAD bars and pressurized sphere with Gmsh"
    )
    parser.add_argument(
        "--check-scale", action="store_true", help="also solve the million-node bending example"
    )
    args = parser.parse_args()
    out = args.out_dir.resolve()
    rustc = subprocess.check_output(["rustc", "-vV"], text=True, cwd=ROOT)
    host = next(line.split()[1] for line in rustc.splitlines() if line.startswith("host: "))
    if host not in PLATFORMS:
        raise SystemExit(f"Unsupported Rust host {host}. Choose one of {', '.join(PLATFORMS)}.")
    platform = PLATFORMS[host]
    command = ["cargo", "metadata", "--locked", "--format-version=1", "--filter-platform", host]
    metadata = json.loads(subprocess.check_output(command, cwd=ROOT))
    version = next(p["version"] for p in metadata["packages"] if p["name"] == "rattle-desktop")
    release = Path(metadata["target_directory"]) / host / "release"
    out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=out) as temp:
        work = Path(temp)
        built = build(host, work)
        folder = work / f"rattle-fea-{version}-{platform}"
        stage(release, folder, platform, version)
        notices = dependency_notices.render(metadata, built)
        (folder / "THIRD-PARTY-NOTICES.txt").write_bytes(notices.encode("utf-8"))
        solver = stage_rattle(folder, platform) if args.with_rattle else None
        package = archive(folder, platform)
        extracted = verify(package, folder, platform)
        smoke_test(extracted, platform, args.check_cad, args.check_scale, solver)
        if solver:
            # Reuse the numerical and invalid-mesh checks on the actual extracted binary.
            checks = runpy.run_path(str(FOUNDATION))
            with contextlib.chdir(extracted):
                checks["check_bar"](extracted / solver)
                checks["check_deck"](extracted / solver)
        print(package.replace(out / package.name))


if __name__ == "__main__":
    main()
