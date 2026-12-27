#!/usr/bin/env python3
"""Keep one build number per state of the sources. Sparkle compares this number.

`next` raises CFBundleVersion if the code changed since the recorded build, then
records it. `check` succeeds if the code still matches the recorded build. A
number raised by hand is kept.
"""
import hashlib
import os
from pathlib import Path
import re
import subprocess
import sys

os.chdir(Path(__file__).resolve().parents[1])
INFO = Path("macos/Resources/Info.plist")
RECORD = Path("target/build-sources")
NUMBER = re.compile(rb"(<key>CFBundleVersion</key>\s*<string>)(\d+)(</string>)")
SOURCES = ["Cargo.toml", "Cargo.lock", "LICENSE", "crates", "vendor", "tools/bindgen", "macos/Package.swift",
           "macos/Sources", "macos/Resources", "scripts/build-native.sh", "scripts/build-app.sh",
           "scripts/sign-app.sh", "scripts/sparkle-macos.sh", "scripts/licenses.py"]


def fingerprint():
    files = subprocess.check_output(["git", "ls-files", "-z", "--cached", "--others",
                                     "--exclude-standard", "--", *SOURCES])
    total = hashlib.sha256()
    for name in sorted(set(filter(None, files.split(b"\0")))):
        path = Path(os.fsdecode(name))
        if path.is_file():
            data = path.read_bytes()
            if path == INFO:
                data = NUMBER.sub(rb"\1\3", data)
            total.update(name + b"\0" + hashlib.sha256(data).digest())
    return total.hexdigest()


def taken(build):
    return any(Path("target").glob(f"release-*-{build}"))


def main():
    build = int(NUMBER.search(INFO.read_bytes())[2])
    current = fingerprint()
    recorded = RECORD.read_text().split() if RECORD.exists() else None
    if sys.argv[1:] == ["check"]:
        sys.exit(recorded != [str(build), current])
    if sys.argv[1:] != ["next"]:
        sys.exit("Usage: build-number.py next|check")
    if recorded:
        used = int(recorded[0]) == build and recorded[1] != current
    else:
        # Builds made before this record existed.
        used = taken(build)
    if used:
        build += 1
        while taken(build):
            build += 1
        INFO.write_bytes(NUMBER.sub(rb"\g<1>%d\3" % build, INFO.read_bytes()))
    RECORD.parent.mkdir(exist_ok=True)
    RECORD.write_text(f"{build} {current}\n")


if __name__ == "__main__":
    main()
