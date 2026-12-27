#!/usr/bin/env python3
"""Write the signed Sparkle feed for a finished disk image, or check it.

    python3 scripts/appcast-macos.py image.dmg [--check]

appcast.xml is put beside the image. Nothing is published.
"""
from pathlib import Path
import os
import plistlib
import shutil
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET

ACCOUNT = "us.blokhin.kivarion"
image = Path(sys.argv[1]).resolve()
os.chdir(Path(__file__).resolve().parents[1])
INFO = plistlib.loads(Path("macos/Resources/Info.plist").read_bytes())
VERSION, BUILD = INFO["CFBundleShortVersionString"], INFO["CFBundleVersion"]
PREFIX = f"https://github.com/w512/Kivarion/releases/download/v{VERSION}/"
SPARKLE = "{http://www.andymatuschak.org/xml-namespaces/sparkle}"
tools = Path(subprocess.check_output(["./scripts/sparkle-macos.sh"], text=True).strip()) / "bin"


def verify(file, *signature):
    subprocess.run([tools / "sign_update", "--account", ACCOUNT, "--verify", file, *signature], check=True)


def check(feed):
    verify(feed)
    item, = ET.parse(feed).findall("channel/item")
    enclosure = item.find("enclosure")
    found = (item.findtext(SPARKLE + "version"), item.findtext(SPARKLE + "shortVersionString"),
             enclosure.get("url"), enclosure.get("length"))
    expected = (BUILD, VERSION, PREFIX + image.name, str(image.stat().st_size))
    if found != expected:
        sys.exit(f"The feed names {found}, expected {expected}")
    verify(image, enclosure.get(SPARKLE + "edSignature"))


def make(feed):
    key = subprocess.check_output([tools / "generate_keys", "--account", ACCOUNT, "-p"], text=True).strip()
    if key != INFO["SUPublicEDKey"]:
        sys.exit("The Sparkle key in the keychain is not the one of the app")
    with tempfile.TemporaryDirectory(prefix="appcast-", dir="target") as work:
        shutil.copy2(image, work)
        subprocess.run([tools / "generate_appcast", "--account", ACCOUNT, "--maximum-deltas", "0",
                        "--download-url-prefix", PREFIX, work], check=True)
        check(Path(work) / "appcast.xml")
        shutil.move(Path(work) / "appcast.xml", feed)


feed = image.with_name("appcast.xml")
if "--check" in sys.argv[2:]:
    check(feed)
else:
    make(feed)
print(f"Signed feed for {VERSION} ({BUILD}): {feed}")
