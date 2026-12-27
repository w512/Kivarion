#!/usr/bin/env python3
"""Collect the notices of everything linked into the app into one JSON file.

    python3 scripts/licenses.py target/Licenses.json [macos|windows|linux]

The list comes from Cargo.lock for every architecture, without build tools and
proc macros. A component without a license text stops the build.
"""
import html
import json
import os
from pathlib import Path
import plistlib
import re
import subprocess
import sys

os.chdir(Path(__file__).resolve().parents[1])
SYSTEMS = {
    "macos": ("aarch64-apple-darwin", "x86_64-apple-darwin"),
    "windows": ("x86_64-pc-windows-msvc",),
    "linux": ("x86_64-unknown-linux-gnu",),
}
STORED = Path("macos/Resources/Licenses")
# Published without a license file: the expression expected and the stored text.
MISSING = {
    "blake2b_simd": ("MIT", "blake2b_simd.txt"),
    "block2": ("MIT", "objc2.txt"),
    "harfrust": ("MIT", "harfrust.txt"),
    "objc-sys": ("MIT", "objc2-0.5.txt"),
    "objc2": ("MIT", "objc2.txt"),
    "objc2-app-kit": ("MIT", "objc2-0.5.txt"),
    "objc2-encode": ("MIT", "objc2.txt"),
    "objc2-foundation": ("MIT", "objc2.txt"),
    "rust-i18n-support": ("MIT", "rust-i18n.txt"),
    "seahash": ("MIT", "seahash.txt"),
    "taffy": ("MIT", "taffy.txt"),
    "zed-xim-ctext": ("MIT", "xim.txt"),
    "zed-xim-parser": ("MIT", "xim.txt"),
}
# Parts of the Rust standard library for other systems.
FOREIGN = r"wasi|wit-|hermit|moto|vex|r-efi|fortanix|dlmalloc|unwinding"
NOTICE = re.compile(r"(licen[sc]e|copying|notice|unlicense|copyright)", re.I)


def output(*command):
    return subprocess.check_output(command, encoding="utf-8")


def toolchain(program):
    name = os.environ.get("KIVARION_TOOLCHAIN", "stable")
    return output("rustup", "which", "--toolchain", name, program).strip()


def linked(cargo, targets):
    found = set()
    for target in targets:
        tree = output(cargo, "tree", "--locked", "-p", "kivarion-desktop", "--target", target,
                      "-e", "normal,no-proc-macro", "--prefix", "none", "-f", "{p}")
        found |= {tuple(line.split()[:2]) for line in tree.splitlines() if line.strip()}
    return {(name, version.removeprefix("v")) for name, version in found}


def texts(package):
    """One license is enough where the author offers a choice; notices always stay."""
    folder = Path(package["manifest_path"]).parent
    files = sorted(f for f in folder.iterdir() if f.is_file() and NOTICE.match(f.name))
    if not files and "Apache-2.0" in re.split(r" OR |\s*/\s*", package["license"]):
        files = [STORED / "Apache-2.0.txt"]
    if not files:
        expected, name = MISSING.get(package["name"], (None, None))
        if expected is None or package["license"] != expected:
            sys.exit(f"No license text for {package['name']} {package['version']} "
                     f"({package['license']}). Add it to {STORED} and scripts/licenses.py.")
        files = [STORED / name]
    # The icons in this crate have a license of their own beside its Apache one.
    if package["name"] == "gpui-kit-assets":
        files.append(STORED / "Apache-2.0.txt")
    mit = [f for f in files if re.search(r"MIT", f.name)]
    if mit and "MIT" in package["license"]:
        files = mit + [f for f in files if re.match(r"(?i)notice|copyright|license-unicode", f.name)]
    return "\n\n".join(f.read_text(encoding="utf-8").strip("\r\n") for f in files)


def standard_library(system):
    root = Path(output(toolchain("rustc"), "--print", "sysroot").strip()) / "share/doc/rust"
    page = root / "COPYRIGHT-library.html"
    if not page.exists():
        sys.exit(f"{page} is missing. Reinstall the toolchain with rustup.")
    version = output(toolchain("rustc"), "--version").split()[1]
    head, *parts = re.split(r"(?=<h3>📦)", page.read_text(encoding="utf-8"))
    foreign = re.compile(FOREIGN if system == "windows" else FOREIGN + "|windows")
    parts = [p for p in parts if not foreign.match(re.match(r"<h3>📦\s*(\S+)", p)[1])]
    body = head[head.index('<h2 id="longer-version">'):] + "".join(parts)
    plain = html.unescape(re.sub(r"<[^>]+>", "", body))
    plain = re.sub(r"\n[ \t]*(\n[ \t]*)+", "\n\n", plain).strip()
    licenses = [(root / "licenses" / f"{name}.txt").read_text(encoding="utf-8").strip("\n")
                for name in ("MIT", "Apache-2.0")]
    return dict(name="Rust standard library", version=version, license="MIT OR Apache-2.0",
                url="https://github.com/rust-lang/rust", text="\n\n".join([plain, *licenses]))


def main(destination, system):
    targets = SYSTEMS[system]
    cargo = toolchain("cargo")
    known = {}
    for target in targets:
        data = output(cargo, "metadata", "--locked", "--format-version", "1", "--filter-platform", target)
        known |= {(p["name"], p["version"]): p for p in json.loads(data)["packages"]}
    entries = [standard_library(system)]
    for key in linked(cargo, targets):
        package = known[key]
        if package["name"].startswith("kivarion-"):
            continue
        name = package["name"]
        note = ""
        if package["source"] is None:
            note = "This copy is modified. Its source is in vendor/keepass in the Kivarion repository.\n\n"
        elif package["license"] == "MPL-2.0":
            note = f"The unmodified source is available at https://crates.io/crates/{name}/{package['version']}\n\n"
        entries.append(dict(name=name, version=package["version"],
                            license=package["license"].replace("/", " OR "),
                            url=package["repository"] or f"https://crates.io/crates/{name}",
                            text=note + texts(package)))
    # sparkle-macos.sh compares this notice with the one of the pinned release.
    if system == "macos":
        sparkle = re.search(r"^version=(.+)$", Path("scripts/sparkle-macos.sh").read_text(), re.M)[1]
        entries.append(dict(name="Sparkle", version=sparkle, license="MIT", url="https://sparkle-project.org",
                            text=(STORED / "Sparkle.txt").read_text(encoding="utf-8").strip("\n")))
    entries.sort(key=lambda e: (e["name"].lower(), e["version"]))
    version = plistlib.loads(Path("macos/Resources/Info.plist").read_bytes())["CFBundleShortVersionString"]
    entries.insert(0, dict(name="Kivarion", version=version, license="GPL-3.0-only",
                           url="https://github.com/w512/Kivarion", text=Path("LICENSE").read_text(encoding="utf-8").strip("\n")))
    destination.parent.mkdir(parents=True, exist_ok=True)
    destination.write_text(json.dumps(entries, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")
    print(f"{destination}: {len(entries)} components")


if __name__ == "__main__":
    if len(sys.argv) not in (2, 3) or sys.argv[2:] not in ([], *([name] for name in SYSTEMS)):
        sys.exit(__doc__)
    main(Path(sys.argv[1]).absolute(), sys.argv[2] if sys.argv[2:] else "macos")
