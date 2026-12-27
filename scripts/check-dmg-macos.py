#!/usr/bin/env python3
"""Install the app from a disk image into a temporary folder and start it.

    python3 scripts/check-dmg-macos.py image.dmg [--notarized]
"""
import json
from pathlib import Path
import plistlib
import subprocess
import sys
import tempfile

NAME = "Kivarion.app"


def run(*command):
    subprocess.run(command, check=True)


def output(*command):
    return subprocess.run(command, check=True, capture_output=True, text=True, timeout=60).stdout.strip()


def expect(condition, message):
    if not condition:
        sys.exit(f"Disk image check failed: {message}")


image = Path(sys.argv[1]).resolve()
notarized = "--notarized" in sys.argv[2:]
with tempfile.TemporaryDirectory(prefix="kivarion-install-") as directory:
    root = Path(directory).resolve()
    mount, app = root / "volume", root / NAME
    run("hdiutil", "attach", "-readonly", "-nobrowse", "-quiet", "-mountpoint", mount, image)
    try:
        expect((mount / "Applications").readlink() == Path("/Applications"), "no link to Applications")
        run("ditto", mount / NAME, app)
    finally:
        run("hdiutil", "detach", "-quiet", mount)
    run("codesign", "--verify", "--deep", "--strict", app)
    if notarized:
        for item in (image, app):
            run("xcrun", "stapler", "validate", "-q", item)
        run("spctl", "-a", "-t", "execute", "-vv", app)
        run("spctl", "-a", "-t", "open", "--context", "context:primary-signature", "-vv", image)
        run("syspolicy_check", "distribution", app)
    info = plistlib.loads((app / "Contents/Info.plist").read_bytes())
    expect(image.name == f"Kivarion-{info['CFBundleShortVersionString']}-universal.dmg", "the version differs from the file name")
    expect(info["CFBundleIdentifier"] == "us.blokhin.kivarion", "wrong bundle identifier")
    expect((app / "Contents/Frameworks/Sparkle.framework/Versions/Current/Autoupdate").exists(), "no Sparkle")
    components = json.loads((app / "Contents/Resources/Licenses.json").read_text())
    expect(len(components) > 1 and all(c["text"] for c in components), "no license texts")
    program = app / "Contents/MacOS" / info["CFBundleExecutable"]
    expect(set(output("lipo", "-archs", program).split()) == {"arm64", "x86_64"}, "not a universal build")
    # macOS kills the app here if the profile does not match the signature.
    result = output(program, "--keychain-selftest")
    print(result)
    expect("FAIL" not in result and "add: ok" in result and "refused" in result, "keychain self-test")
    # The hardened runtime refuses a framework of another team.
    updater = output(program, "--updater-probe")
    print(updater)
    expect(updater == "updater: ok", "Sparkle does not load in the signed app")
    rosetta = subprocess.run(["arch", "-x86_64", "/usr/bin/true"], capture_output=True).returncode == 0
    if rosetta:
        expect(output("arch", "-x86_64", program, "--keychain-probe"), "the Intel build does not start")
    print("Installed copy starts on arm64" + (" and x86_64 (Rosetta)" if rosetta else ""))
