"""Offline installer tests. Set RATTLE_GMSH_SDK to also mesh a real STEP file."""

import hashlib
import importlib.util
import io
import os
import stat
import subprocess
import tarfile
import tempfile
import unittest
import zipfile
from contextlib import ExitStack
from pathlib import Path
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("installer", Path(__file__).with_name("install-gmsh.py"))
installer = importlib.util.module_from_spec(spec)
spec.loader.exec_module(installer)


class InstallerTests(unittest.TestCase):
    def setUp(self):
        stack = ExitStack()
        self.addCleanup(stack.close)
        self.root = Path(stack.enter_context(tempfile.TemporaryDirectory()))
        self.prefix = self.root / "Gmsh runtime"
        self.archive = self.root / "sdk"
        self.system = stack.enter_context(patch("platform.system", return_value="Linux"))
        self.machine = stack.enter_context(patch("platform.machine", return_value="x86_64"))
        self.opener = stack.enter_context(patch("urllib.request.build_opener")).return_value
        self.run = stack.enter_context(patch("subprocess.run"))
        self.run.return_value = subprocess.CompletedProcess([], 0, "5.0.0\n")
        stack.enter_context(patch.dict(installer.SDKS))

    def make_sdk(self, system="Linux", arch="x86_64", link=False):
        """Pin a tiny fixture in memory. Include entries we must never unpack."""
        self.system.return_value = system
        self.machine.return_value = "AMD64" if system == "Windows" else arch
        sdk = installer.SDKS[system, arch]
        root = Path(sdk.archive).stem
        if system == "Windows":
            with zipfile.ZipFile(self.archive, "w") as package:
                package.writestr("../escaped", b"unexpected")
                package.writestr(root + "/bin/gmsh.exe", b"exe")
                lib = zipfile.ZipInfo(root + "/lib/gmsh-5.0.dll")
                lib.external_attr = (stat.S_IFLNK if link else stat.S_IFREG) << 16
                package.writestr(lib, b"lib")
        else:
            lib = "libgmsh.so.5.0.0" if system == "Linux" else "libgmsh.5.0.0.dylib"
            with tarfile.open(self.archive, "w:gz") as package:
                for name, data in [("../escaped", b"x"), ("bin/gmsh", b"exe"), ("lib/" + lib, b"lib")]:
                    info = tarfile.TarInfo(root + "/" + name)
                    if link and data == b"lib":
                        info.type = tarfile.SYMTYPE
                        info.linkname = "../../outside"
                    else:
                        info.size = len(data)
                    package.addfile(info, io.BytesIO(data))
        installer.SDKS[system, arch] = installer.SDK(
            sdk.archive, hashlib.sha256(self.archive.read_bytes()).hexdigest(),
            hashlib.sha256(b"exe").hexdigest(), hashlib.sha256(b"lib").hexdigest(),
        )

    def test_per_user_paths(self):
        with patch.object(Path, "home", return_value=self.root), patch.dict(
            os.environ, LOCALAPPDATA=str(self.root), XDG_DATA_HOME=""
        ):
            prefix = installer.default_prefix
            self.assertEqual(prefix("Darwin"), self.root / "Library/Application Support/Rattle FEA/gmsh")
            self.assertEqual(prefix("Windows"), self.root / "Rattle FEA/gmsh")
            self.assertEqual(prefix("Linux"), self.root / ".local/share/rattle-fea/gmsh")
            os.environ["XDG_DATA_HOME"] = str(self.root / "custom")
            self.assertEqual(prefix("Linux"), self.root / "custom/rattle-fea/gmsh")

    def test_invalid_home_never_targets_a_system_directory(self):
        with patch.object(Path, "home", return_value=Path(self.root.anchor)), patch.dict(
            os.environ, LOCALAPPDATA="", XDG_DATA_HOME=""
        ):
            for system in ("Darwin", "Linux", "Windows"):
                with self.assertRaisesRegex(ValueError, "--prefix"):
                    installer.default_prefix(system)

    def test_layout_and_offline_rerun(self):
        for system, arch, library in [
            ("Darwin", "arm64", "lib/libgmsh.5.0.dylib"),
            ("Darwin", "x86_64", "lib/libgmsh.5.0.dylib"),
            ("Windows", "x86_64", "bin/gmsh-5.0.dll"),
            ("Linux", "x86_64", "lib/libgmsh.so.5.0"),
        ]:
            with self.subTest(system=system, arch=arch):
                self.make_sdk(system, arch)
                prefix = self.prefix / system / arch
                exe = installer.install(prefix, self.archive)
                self.assertEqual(exe, prefix / ("bin/gmsh.exe" if system == "Windows" else "bin/gmsh"))
                self.assertEqual(exe.read_bytes(), b"exe")
                self.assertEqual((prefix / library).read_bytes(), b"lib")
                files = {f for f in prefix.rglob("*") if f.is_file()}
                self.assertEqual(files, {exe, prefix / library})
                command = self.run.call_args.args[0]
                self.assertEqual(command[1:], ["-version"])
                self.assertNotEqual(command[0], str(exe))  # Checked while staged.
                self.run.reset_mock()
                self.assertEqual(installer.install(prefix), exe)
                self.run.assert_not_called()
                self.opener.open.assert_not_called()

    def test_unsupported_machine(self):
        self.machine.return_value = "aarch64"
        with self.assertRaisesRegex(ValueError, "No pinned"):
            installer.install(self.prefix)
        self.opener.open.assert_not_called()
        self.assertFalse(self.prefix.exists())

    def test_bad_download_never_opens_archive_or_runs(self):
        self.opener.open.return_value = io.BytesIO(b"corrupt")
        with patch.object(installer, "extract") as extract, self.assertRaisesRegex(ValueError, "SHA-256"):
            installer.install(self.prefix)
        extract.assert_not_called()
        self.opener.open.assert_called_once_with(
            "https://gmsh.info/bin/Linux/gmsh-5.0.0-Linux64-sdk.tgz", timeout=60
        )
        self.run.assert_not_called()
        self.assertEqual(list(self.root.iterdir()), [])

    def test_bad_local_archive_is_preserved(self):
        self.archive.write_bytes(b"wrong SDK")
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            installer.install(self.prefix, self.archive)
        self.assertEqual(self.archive.read_bytes(), b"wrong SDK")
        self.assertEqual(list(self.root.iterdir()), [self.archive])
        self.opener.open.assert_not_called()
        self.run.assert_not_called()

    def test_unexpected_library_bytes_abort_before_launch(self):
        self.make_sdk()
        key = ("Linux", "x86_64")
        installer.SDKS[key] = installer.SDKS[key]._replace(library_sha256="0" * 64)
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            installer.install(self.prefix, self.archive)
        self.run.assert_not_called()
        self.assertEqual(list(self.root.iterdir()), [self.archive])

    def test_rejects_archive_links(self):
        for system in ("Windows", "Linux"):
            with self.subTest(system=system):
                self.make_sdk(system, link=True)
                with self.assertRaisesRegex(ValueError, "regular file"):
                    installer.install(self.prefix, self.archive)
                self.run.assert_not_called()
                self.assertEqual(list(self.root.iterdir()), [self.archive])

    def test_startup_failure_leaves_no_install(self):
        self.make_sdk()
        for status, output in [(127, "libGLU.so.1 missing"), (0, "4.15.2")]:
            self.run.return_value = subprocess.CompletedProcess([], status, output)
            with self.assertRaisesRegex(ValueError, output + ".*native libraries"):
                installer.install(self.prefix, self.archive)
            self.assertEqual(list(self.root.iterdir()), [self.archive])

    def test_modified_install_is_never_run_or_replaced(self):
        self.make_sdk()
        exe = installer.install(self.prefix, self.archive)
        self.run.reset_mock()
        exe.write_bytes(b"other")
        with self.assertRaises(FileExistsError):
            installer.install(self.prefix, self.archive)
        self.run.assert_not_called()
        self.assertEqual(exe.read_bytes(), b"other")

    def test_destination_created_during_install_survives(self):
        self.make_sdk()
        with patch.object(installer, "check_version", side_effect=lambda *_: self.prefix.mkdir()):
            with self.assertRaises(FileExistsError):
                installer.install(self.prefix, self.archive)
        self.assertEqual(list(self.prefix.iterdir()), [])

    @unittest.skipIf(os.name == "nt", "Creating a Windows symlink can require special permissions")
    def test_dangling_symlink_is_preserved(self):
        self.prefix.symlink_to(self.root / "missing")
        with self.assertRaises(FileExistsError):
            installer.install(self.prefix)
        self.assertTrue(self.prefix.is_symlink())
        self.opener.open.assert_not_called()


class NativeTest(unittest.TestCase):
    @unittest.skipUnless(os.environ.get("RATTLE_GMSH_SDK"), "set RATTLE_GMSH_SDK to a local SDK")
    def test_mesh_step(self):
        archive = Path(os.environ["RATTLE_GMSH_SDK"]).expanduser()
        with tempfile.TemporaryDirectory() as work, patch.dict(os.environ, HOME=work):
            root = Path(work)
            exe = installer.install(root / "Rattle FEA/gmsh", archive)
            self.assertEqual(installer.install(exe.parent.parent), exe)

            def gmsh(*args):
                return subprocess.check_output(
                    [str(exe), *args], cwd=root, text=True, stderr=subprocess.STDOUT, timeout=60
                )

            self.assertIn("5.0.0", gmsh("-version").splitlines())
            (root / "box.geo").write_text('SetFactory("OpenCASCADE");\nBox(1)={0,0,0,2,2,2};\n')
            gmsh("box.geo", "-0", "-o", "box.step")
            self.assertTrue((root / "box.step").read_bytes().startswith(b"ISO-10303-21"))
            gmsh("box.step", "-3", "-format", "msh2", "-o", "box.msh")
            lines = (root / "box.msh").read_text().splitlines()
            elements = lines[lines.index("$Elements") + 2 : lines.index("$EndElements")]
            self.assertTrue(any(row.split()[1] == "4" for row in elements), "no tetrahedra")


if __name__ == "__main__":
    unittest.main()
