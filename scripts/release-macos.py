#!/usr/bin/env python3
"""Build, sign and notarize the app and its disk image. Nothing is published.

    SIGN_IDENTITY=… PROVISION_PROFILE=… NOTARY_PROFILE=… python3 scripts/release-macos.py

--resume continues an interrupted run of the same build number.
--local stops before Apple: a signed disk image for checks on this Mac.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import plistlib
import re
import shutil
import subprocess
import time

os.chdir(Path(__file__).resolve().parents[1])
APP = Path("target/Kivarion.app")
INFO = plistlib.loads(Path("macos/Resources/Info.plist").read_bytes())
VERSION, BUILD = INFO["CFBundleShortVersionString"], INFO["CFBundleVersion"]
IMAGE = f"Kivarion-{VERSION}.dmg"


def run(*command):
    subprocess.run(command, check=True)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def signature(path):
    return subprocess.check_output(["codesign", "-dv", "--verbose=4", path],
                                   stderr=subprocess.STDOUT, text=True)


def check_signature(path):
    run("codesign", "--verify", "--deep", "--strict", path)
    info = signature(path)
    if "Authority=Developer ID Application:" not in info or "Timestamp=" not in info:
        raise SystemExit(f"{path} has no timestamped Developer ID signature")
    if path == APP and "(runtime)" not in info:
        raise SystemExit("The hardened runtime is off")


def code_hashes(path):
    """Code directory hashes of every architecture, as Apple lists them."""
    found = set()
    archs = ["arm64", "x86_64"] if path.suffix == ".app" else [None]
    for arch in archs:
        command = ["codesign", "-dv", "--verbose=4", *(["-a", arch] if arch else []), path]
        info = subprocess.check_output(command, stderr=subprocess.STDOUT, text=True)
        found.add(re.search(r"^CDHash=(.+)$", info, re.M)[1])
    return found


def notarize(state, kind, upload, target):
    receipt, log = state / f"{kind}.json", state / f"{kind}-log.json"
    auth = ["-p", os.environ["NOTARY_PROFILE"]]
    if not receipt.exists():
        reply = subprocess.check_output(
            ["xcrun", "notarytool", "submit", upload, *auth, "--no-wait", "-f", "json"])
        json.loads(reply)["id"]
        receipt.write_bytes(reply)
    job = json.loads(receipt.read_bytes())["id"]
    print(f"Apple is checking the {kind}, submission {job}", flush=True)
    if not log.exists():
        # A rejection is reported by the log below, with its reasons.
        subprocess.run(["xcrun", "notarytool", "wait", job, *auth, "--timeout", "30m"], check=False)
        partial = log.with_suffix(".part")
        partial.unlink(missing_ok=True)
        run("xcrun", "notarytool", "log", job, *auth, partial)
        partial.rename(log)
    data = json.loads(log.read_bytes())
    if data["jobId"] != job or data["status"] != "Accepted":
        raise SystemExit(f"Apple did not accept the {kind}. The reasons are in {log}")
    # A resumed run must staple the ticket to the very code that was checked.
    if not code_hashes(target) <= {entry["cdhash"] for entry in data["ticketContents"]}:
        raise SystemExit(f"{target} changed after it was sent to Apple")
    for attempt in range(5):
        if subprocess.run(["xcrun", "stapler", "staple", "-q", target]).returncode == 0:
            break
        time.sleep(5 * (attempt + 1))
    run("xcrun", "stapler", "validate", "-q", target)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--resume", action="store_true")
    mode.add_argument("--local", action="store_true")
    args = parser.parse_args()
    for name in ["SIGN_IDENTITY", "PROVISION_PROFILE"] + ([] if args.local else ["NOTARY_PROFILE"]):
        if not os.environ.get(name):
            parser.error(f"Set {name}")
    if args.local:
        state = Path("target/release-local")
        shutil.rmtree(state, ignore_errors=True)
    else:
        state = Path(f"target/release-{VERSION}-{BUILD}")
        if state.exists() != args.resume:
            parser.error(f"{state} already exists. Use --resume or raise CFBundleVersion in macos/Resources/Info.plist"
                         if state.exists() else "There is no interrupted build to resume")
    state.mkdir(parents=True, exist_ok=True)
    image = state / IMAGE
    if not (state / "app.json").exists():
        run("./scripts/build-app.sh")
        run("./scripts/sign-app.sh")
    built = plistlib.loads((APP / "Contents/Info.plist").read_bytes())
    if (built["CFBundleShortVersionString"], built["CFBundleVersion"]) != (VERSION, BUILD):
        raise SystemExit(f"{APP} is another version")
    check_signature(APP)
    if not args.local:
        archive = state / "app.zip"
        if not (state / "app.json").exists():
            archive.unlink(missing_ok=True)
            run("ditto", "-c", "-k", "--keepParent", APP, archive)
        notarize(state, "app", archive, APP)
    if not (state / "dmg.json").exists():
        run("./scripts/dmg-macos.sh", image)
    check_signature(image)
    if not args.local:
        notarize(state, "dmg", image, image)
    run("python3", "scripts/check-dmg-macos.py", image, *([] if args.local else ["--notarized"]))
    (state / f"{IMAGE}.sha256").write_text(f"{digest(image)}  {IMAGE}\n")
    print(f"\nKivarion {VERSION} ({BUILD}): {image}")
    if args.local:
        print("Not notarized. For checks on this Mac only.")


if __name__ == "__main__":
    main()
