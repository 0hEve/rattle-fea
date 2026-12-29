"""Offline regression tests for the native package notices."""

import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import dependency_notices as notices
import package


class NoticeTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.metadata = {"packages": [], "workspace_members": ["workspace"]}
        self.built = {"workspace"}

    def crate(self, name, version="1.0.0"):
        root = self.root / f"{name}-{version}"
        root.mkdir()
        record = {
            "id": root.name, "name": name, "version": version,
            "source": notices.CRATES_IO, "manifest_path": str(root / "Cargo.toml"),
            "license": "MIT", "license_file": None,
        }
        self.metadata["packages"].append(record)
        self.built.add(record["id"])
        return root

    def render(self):
        return notices.render(self.metadata, self.built)

    def test_only_built_crates_in_stable_order_with_shared_texts(self):
        (self.crate("zeta") / "license-mit").write_bytes(b"shared\r\nterms\r\n")
        (self.crate("alpha", "2.0.0") / "LICENSE").write_bytes(b"shared\nterms\n")
        first = self.crate("alpha")
        (first / "NOTICES.md").write_bytes(b"upstream credit")
        (first / "terms.txt").write_bytes(b"other terms")
        self.metadata["packages"][-1].update(license_file="terms.txt", license=None)
        self.built.remove(self.crate("unused").name)
        self.metadata["packages"].append({"id": "workspace", "source": None})

        output = self.render()
        self.metadata["packages"].reverse()
        self.assertEqual(self.render(), output)
        self.assertLess(output.index("alpha 1.0.0"), output.index("alpha 2.0.0"))
        self.assertLess(output.index("alpha 2.0.0"), output.index("zeta 1.0.0"))
        self.assertEqual(output.count("shared\nterms"), 1)
        self.assertIn("upstream credit", output)
        self.assertIn("other terms", output)
        for excluded in ("unused", "workspace", str(self.root), "Cargo.toml", "\r"):
            self.assertNotIn(excluded, output)

    def test_unreviewed_or_unresolved_crate_stops_packaging(self):
        root = self.crate("new")
        (root / "NOTICE").write_text("only a credit")
        with self.assertRaisesRegex(SystemExit, "No license file for new-1.0.0"):
            self.render()
        self.metadata["packages"][0]["source"] = None
        with self.assertRaisesRegex(SystemExit, "crates.io"):
            self.render()
        self.metadata["packages"].clear()
        with self.assertRaisesRegex(SystemExit, "crates.io"):
            self.render()

    def test_license_paths_cannot_escape_or_leak_local_paths(self):
        root = self.crate("local")
        private = self.root / "private.txt"
        private.write_text("private")
        inside = root / "terms"
        inside.write_text("terms")
        for path in ("../private.txt", str(private), str(inside)):
            self.metadata["packages"][0]["license_file"] = path
            with self.subTest(path=path), self.assertRaisesRegex(SystemExit, "unsafe"):
                self.render()

    def test_linked_notice_is_rejected(self):
        root = self.crate("linked")
        private = self.root / "private.txt"
        private.write_text("private")
        try:
            (root / "LICENSE").symlink_to(private)
        except OSError:
            self.skipTest("Creating symlinks requires privileges on some Windows hosts")
        with self.assertRaisesRegex(SystemExit, "unsafe"):
            self.render()

    def test_wayland_protocol_credits_are_separate_from_the_crate_license(self):
        root = self.crate("wayland-client")
        (root / "LICENSE.txt").write_text("crate terms")
        (root / "wayland.xml").write_text(
            "<protocol><copyright>protocol terms</copyright><other>omitted</other></protocol>"
        )
        output = self.render()
        self.assertIn("crate terms", output)
        self.assertIn("protocol terms", output)
        self.assertNotIn("omitted", output)

    def test_all_font_files_and_credits_are_required(self):
        fonts = self.crate("epaint_default_fonts", "0.33.3") / "fonts"
        fonts.mkdir()
        for font, (license_file, credit) in notices.FONTS.items():
            (fonts / font).write_bytes(credit.encode("utf-16-be"))
            (fonts / license_file).write_bytes(f"terms for {font}".encode())
        output = self.render()
        for font in ("Hack-Regular", "NotoEmoji-Regular", "Ubuntu-Light", "emoji-icon-font"):
            self.assertIn(f"terms for {font}.ttf", output)
        self.assertIn("Copyright 2013 Google Inc.", output)
        self.assertIn("Copyright 2011 Canonical Ltd.", output)
        self.assertIn("Emil Ernerfeldt", output)
        (fonts / "extra.ttf").touch()
        with self.assertRaisesRegex(SystemExit, "Review the default egui fonts"):
            self.render()
        (fonts / "extra.ttf").unlink()
        (fonts / "NotoEmoji-Regular.ttf").write_bytes(b"different font")
        with self.assertRaisesRegex(SystemExit, "Review the copyright"):
            self.render()
        (fonts / "OFL.txt").unlink()
        with self.assertRaisesRegex(SystemExit, "Missing"):
            self.render()

    def test_desktop_fonts_include_their_license_once_and_require_review_on_change(self):
        (self.crate("example") / "LICENSE").write_text("terms")
        output = self.render()
        terms = (notices.DESKTOP_FONTS / "OFL.txt").read_text(encoding="utf-8").strip()
        self.assertIn("The Barlow Project Authors", terms)
        self.assertEqual(output.count(terms), 1)
        for font in ("Barlow-Medium.ttf", "Barlow-SemiBold.ttf"):
            self.assertIn(font, output)
            (self.root / font).touch()
        with patch.object(notices, "DESKTOP_FONTS", self.root):
            with self.assertRaisesRegex(SystemExit, "Missing"):
                self.render()
            (self.root / "other.ttf").touch()
            with self.assertRaisesRegex(SystemExit, "Review the bundled desktop fonts"):
                self.render()

    @patch.object(package, "windows_resource", return_value="icon.res")
    @patch.object(package.subprocess, "check_output")
    def test_windows_unions_both_builds_including_cached_artifacts(self, output, resource):
        def messages(*names):
            records = [
                {"reason": "compiler-artifact", "package_id": name, "fresh": True}
                for name in names
            ] + [{"reason": "build-finished", "success": True}]
            return "\n".join(map(json.dumps, records)).encode()

        output.side_effect = [messages("server", "shared"), messages("desktop", "shared")]
        built = package.build("x86_64-pc-windows-msvc", self.root)
        self.assertEqual(built, {"server", "desktop", "shared"})
        self.assertEqual([call.args[0][1] for call in output.call_args_list], ["build", "rustc"])


if __name__ == "__main__":
    unittest.main()
