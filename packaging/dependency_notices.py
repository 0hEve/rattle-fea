"""Render native third-party notices from locked Cargo metadata and build artifacts."""

from pathlib import Path
import re
import xml.etree.ElementTree as ET


SUPPLEMENTS = Path(__file__).resolve().with_name("notices")
DESKTOP_FONTS = Path(__file__).resolve().parents[1] / "crates/desktop/assets/fonts"
CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"
NOTICE = re.compile(r"^(?:(?:un)?licen[cs]e|notices?|copying|copyright)(?:[-_.]|$)", re.I)

# These published crates omit files from their repository roots. Keep each
# exception tied to the audited release, so a change prompts another look.
# github.com/emilk/egui/blob/44cdd653e2317d300fb8a6c9c36b03f23991e803/LICENSE-MIT
EGUI = {
    f"{name}-0.33.3" for name in (
        "ecolor", "eframe", "egui", "egui-winit", "egui_glow", "emath", "epaint",
        "epaint_default_fonts",
    )
}
# github.com/madsmtm/objc2/blob/4fc083f1c6d6784577e38b0ee8dbd344481e2fd2/LICENSE.txt
OBJC_MIT = {
    "block2-0.5.1", "objc-sys-0.3.5", "objc2-0.5.3",
    "objc2-app-kit-0.2.2", "objc2-foundation-0.2.2",
}
# github.com/madsmtm/objc2/blob/d7d2fa23ceaa5e6096c923b081040e5d81b3b9df/LICENSE.md
OBJC_CURRENT = {
    "block2-0.6.2", "dispatch2-0.3.1", "objc2-0.6.5", "objc2-app-kit-0.3.2",
    "objc2-core-foundation-0.3.2", "objc2-core-graphics-0.3.2",
    "objc2-encode-4.1.0", "objc2-foundation-0.3.2",
}
# The two generic font license files omit the credits in the TTF name tables.
FONTS = {
    "Hack-Regular.ttf": ("Hack-Regular.txt", ""),
    "NotoEmoji-Regular.ttf": ("OFL.txt", "Copyright 2013 Google Inc. All Rights Reserved."),
    "Ubuntu-Light.ttf": (
        "UFL.txt", "Copyright 2011 Canonical Ltd.  Licensed under the Ubuntu Font Licence 1.0"
    ),
    "emoji-icon-font.ttf": ("emoji-icon-font-mit-license.txt", ""),
}


def source_file(root, name):
    relative = Path(name)
    path = root / relative
    if relative.anchor or ".." in relative.parts or path.resolve() != path or not path.is_file():
        raise SystemExit(f"Missing or unsafe notice in {root.name}")
    return path


def read(root, name):
    text = source_file(root, name).read_text(encoding="utf-8-sig").strip()
    if not text:
        raise SystemExit(f"Empty notice in {root.name}")
    return text


def supplemental(crate, roots):
    if crate in EGUI:
        yield "egui-MIT.txt", read(SUPPLEMENTS, "egui-MIT.txt")
    elif crate == "profiling-1.0.18":
        # github.com/aclysma/profiling/blob/8271551172eb6fa4cba47369aedd93790c623df9/LICENSE-MIT
        yield "profiling-MIT.txt", read(SUPPLEMENTS, "profiling-MIT.txt")
    elif crate in OBJC_MIT:
        yield "objc2-MIT.txt", read(SUPPLEMENTS, "objc2-MIT.txt")
    elif crate in OBJC_CURRENT or crate == "dispatch-0.2.0":
        # The newer objc2 repository links to the MIT terms. dispatch gives
        # the author and license in Cargo.toml. Don't copy another attribution.
        terms = read(SUPPLEMENTS, "objc2-MIT.txt").split("\n\n", 2)[2]
        if crate in OBJC_CURRENT:
            yield "objc2-LICENSE.md", read(SUPPLEMENTS, "objc2-LICENSE.md")
            yield "MIT terms", terms
        else:
            yield "Steven Sheldon (Cargo.toml), MIT terms", terms
    elif crate == "clipboard-win-5.5.1":
        # Same Boost text as DoumanAsh/clipboard-win at f5c82a7986ab40b61fc11969cdc10a243e73c175.
        yield "Boost Software License", read(roots["error-code-3.4.1"], "LICENSE")
    elif crate in {"gl_generator-0.14.0", "khronos_api-3.1.0"}:
        # Same Apache text as rust-windowing/gl-rs at ea503e8d and f150967b.
        yield "Apache License", read(roots["nohash-hasher-0.2.0"], "LICENSE-APACHE")
        yield "gl-rs", read(SUPPLEMENTS, "gl-rs.txt")
    else:
        raise SystemExit(f"No license file for {crate}. Review the locked source before packaging.")


def notices(package, roots):
    crate = f'{package["name"]}-{package["version"]}'
    root = roots[crate]
    names = {path.name for path in root.iterdir() if NOTICE.match(path.name)}
    if package["license_file"]:
        names.add(Path(package["license_file"]).as_posix())
    elif not any(name.lower().startswith(("licen", "unlicen", "copying")) for name in names):
        yield from supplemental(crate, roots)
    if package["name"] == "tracing-core":
        names.add("src/spin/LICENSE")
    if package["name"] == "wayland-protocols":
        names.add("protocols/COPYING")
    if package["name"] == "wayland-protocols-plasma":
        for license_id in ("BSD-3-Clause", "LGPL-2.1-or-later", "MIT", "MIT-CMU"):
            names.add(f"plasma-wayland-protocols/LICENSES/{license_id}.txt")
    for name in sorted(names):
        yield name, read(root, name)

    # The Linux bindings are generated from protocols with their own credits.
    if package["name"] == "wayland-client" or package["name"].startswith("wayland-protocols"):
        for xml in sorted(root.rglob("*.xml")):
            name = xml.relative_to(root).as_posix()
            credit = ET.fromstring(read(root, name)).findtext("copyright", "").strip()
            if credit:
                yield name, credit

    if package["name"] == "epaint_default_fonts":
        fonts = root / "fonts"
        if {path.name for path in fonts.glob("*.ttf")} != FONTS.keys():
            raise SystemExit("Review the default egui fonts before packaging.")
        for font, (license_file, credit) in FONTS.items():
            text = read(root, f"fonts/{license_file}")
            if credit:
                if credit.encode("utf-16-be") not in source_file(fonts, font).read_bytes():
                    raise SystemExit(f"Review the copyright in {font} before packaging.")
                text = f"{credit}\n\n{text}"
            yield f"{font} (fonts/{license_file})", text


def render(metadata, built):
    """Use Cargo IDs only for joining. Never print a path, ID or workspace manifest."""
    external = built.difference(metadata["workspace_members"])
    packages = [p for p in metadata["packages"] if p["id"] in external]
    if not external or len(packages) != len(external):
        raise SystemExit("Missing crates.io metadata for the release build.")
    if any(p["source"] != CRATES_IO for p in packages):
        raise SystemExit("Expected locked crates.io metadata for every external build artifact.")
    roots = {}
    for package in packages:
        root = Path(package["manifest_path"]).parent
        if root.is_symlink():
            raise SystemExit(f'Refusing linked registry source for {package["name"]}')
        roots[f'{package["name"]}-{package["version"]}'] = root.resolve()
    lines = [
        "Third-party notices", "===================",
        "", "Rust crates used to build the desktop, CLI and MCP server, including build",
        "dependencies and procedural macros. License expressions are from Cargo.",
        "Numbers refer to the shared texts below.", "",
    ]
    texts = {}
    for package in sorted(packages, key=lambda p: (p["name"], p["version"])):
        license_name = package["license"] or "see license file"
        lines.append(f'{package["name"]} {package["version"]}  ({license_name})')
        for label, text in notices(package, roots):
            number = texts.setdefault(text, len(texts) + 1)
            lines.append(f"    [{number}] {label}")
    # Barlow is embedded by the desktop directly, outside Cargo's crate metadata.
    faces = ["Barlow-Medium.ttf", "Barlow-SemiBold.ttf"]
    if sorted(p.name for p in DESKTOP_FONTS.glob("*.ttf")) != faces:
        raise SystemExit("Review the bundled desktop fonts before packaging.")
    terms = read(DESKTOP_FONTS, "OFL.txt")
    number = texts.setdefault(terms, len(texts) + 1)
    lines.extend(["", "Barlow (SIL Open Font License 1.1)", f"    [{number}] {', '.join(faces)}"])
    lines.extend(["", "License and notice texts", "========================"])
    for text, number in texts.items():
        lines.extend(["", f"[{number}]", "", text])
    return "\n".join(lines) + "\n"
