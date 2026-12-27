#!/usr/bin/env python3
"""Run the updater of target/Kivarion.app against a feed served on this Mac only.

    python3 scripts/check-sparkle-macos.py appcast.xml

Works on a temporary copy with its own bundle identifier and signing key, so
neither the installed app nor the real key and feed address are used.
"""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
import plistlib
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import uuid

BASE = Path(__file__).resolve().parents[1]
APP = BASE / "target/Kivarion.app"
FEED = "https://github.com/w512/Kivarion/releases/latest/download/appcast.xml"
feed = Path(sys.argv[1]).read_bytes()
sparkle = BASE / subprocess.check_output([BASE / "scripts/sparkle-macos.sh"], text=True).strip()


def run(*command, **options):
    return subprocess.run(command, check=True, **options)


def expect(condition, message):
    if not condition:
        sys.exit(f"Update check failed: {message}")


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        body = {"/appcast.xml": self.server.feed, "/test.dmg": self.server.image}.get(self.path.split("?")[0])
        if body is None:
            return self.send_error(404)
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(body)
        self.server.asked.set()

    def log_message(self, *_):
        pass


with tempfile.TemporaryDirectory(prefix="kivarion-update-") as directory, \
        ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
    server.image, server.asked = None, threading.Event()
    threading.Thread(target=server.serve_forever, daemon=True).start()
    root = Path(directory).resolve()
    app = root / "Kivarion.app"
    run("ditto", APP, app)
    (app / "Contents/embedded.provisionprofile").unlink(missing_ok=True)
    plist = app / "Contents/Info.plist"
    info = plistlib.loads(plist.read_bytes())
    build = int(info["CFBundleVersion"])
    expect(info["SUFeedURL"] == FEED, "wrong feed address")
    expect(all(info[k] is True for k in ("SURequireSignedFeed", "SUVerifyUpdateBeforeExtraction",
                                         "SURequireFeedBundleIdentifier")), "signatures are not required")
    expect(info["SUEnableAutomaticChecks"] is False, "automatic checks are on by default")

    probe = "us.blokhin.kivarion.probe." + uuid.uuid4().hex
    key, public = subprocess.check_output(["xcrun", "swift", "-e", """
        import CryptoKit
        import Foundation
        let key = Curve25519.Signing.PrivateKey()
        print(key.rawRepresentation.base64EncodedString())
        print(key.publicKey.rawRepresentation.base64EncodedString())
    """]).splitlines()

    def sign(content):
        file = root / "feed.xml"
        file.write_bytes(content)
        run(sparkle / "bin/sign_update", "--ed-key-file", "-", file, input=key, stdout=subprocess.DEVNULL)
        return file.read_bytes()

    def install(**changes):
        """Writes Info.plist of the copy and signs it again."""
        info.update(changes)
        plist.write_bytes(plistlib.dumps(info))
        run("codesign", "--force", "--sign", "-", app, stderr=subprocess.DEVNULL)

    feed = sign(feed.replace(b"us.blokhin.kivarion<", probe.encode() + b"<"))
    server.feed = feed
    # A temporary home keeps the settings and files of the real app out of this.
    env = dict(os.environ, HOME=str(root), CFFIXED_USER_HOME=str(root))
    program = app / "Contents/MacOS" / info["CFBundleExecutable"]
    try:
        # Every helper is replaced by the ad hoc original: the copy has no team.
        run("rm", "-rf", app / "Contents/Frameworks/Sparkle.framework")
        run("ditto", sparkle / "Sparkle.framework", app / "Contents/Frameworks/Sparkle.framework")
        install(CFBundleIdentifier=probe, SUPublicEDKey=public.decode(), SUEnableAutomaticChecks=True,
                SUFeedURL=f"http://127.0.0.1:{server.server_port}/appcast.xml",
                NSAppTransportSecurity={"NSAllowsLocalNetworking": True})
        with subprocess.Popen([program], cwd=root, env=env) as client:
            try:
                expect(server.asked.wait(20), "Kivarion did not ask for the feed")
                time.sleep(0.5)
                expect(client.poll() is None, "Kivarion quit during the check")
            finally:
                client.terminate()
        print("Kivarion starts Sparkle and checks the feed", flush=True)

        program.unlink()
        run("xcrun", "clang", "-fobjc-arc", "-framework", "AppKit", "-F", app / "Contents/Frameworks",
            "-framework", "Sparkle", "-Wl,-rpath,@executable_path/../Frameworks",
            BASE / "scripts/sparkle-probe.m", "-o", program)
        for installed, content, expected in [
                (build - 1, feed, f"available:{build}"), (build, feed, "current"), (build + 1, feed, "current"),
                (build - 1, feed.replace(b"<title>Kivarion", b"<title>Changed"), "error:")]:
            server.feed = content
            install(CFBundleVersion=str(installed), SUEnableAutomaticChecks=False)
            answer = subprocess.check_output([program], text=True, env=env, timeout=30).strip()
            print(f"Installed {installed}, feed {build}{'' if content == feed else ' changed'}: {answer}", flush=True)
            expect(answer.startswith(expected), f"expected {expected}")

        # A real update from the previous build, first refused, then accepted.
        stage = root / "image"
        stage.mkdir()
        run("ditto", app, stage / "Kivarion.app")
        (stage / "Kivarion.app/Contents/Info.plist").write_bytes(
            plistlib.dumps(dict(info, CFBundleVersion=str(build), ProbeInstalled=True)))
        run("codesign", "--force", "--sign", "-", stage / "Kivarion.app", stderr=subprocess.DEVNULL)
        disk = root / "test.dmg"
        run("hdiutil", "create", "-quiet", "-format", "UDZO", "-fs", "HFS+", "-volname", "KivarionTest",
            "-srcfolder", stage, disk)
        signature = subprocess.check_output(
            [sparkle / "bin/sign_update", "--ed-key-file", "-", "-p", disk], input=key).strip()
        server.image = disk.read_bytes()
        for name, value in [(b"url", b"http://127.0.0.1:%d/test.dmg" % server.server_port),
                            (b"length", b"%d" % len(server.image)), (b"sparkle:edSignature", signature)]:
            feed, count = re.subn(name + rb'="[^"]*"', name + b'="' + value + b'"', feed)
            expect(count == 1, f"{name} in the feed")
        server.feed = sign(feed)
        marker = root / "restarted"
        run(program, env=dict(env, KIVARION_TEST_INSTALL="no"), cwd=root, timeout=60)
        expect(not marker.exists() and "ProbeInstalled" not in plistlib.loads(plist.read_bytes()),
               "a refused update was installed")
        run(program, env=dict(env, KIVARION_TEST_INSTALL="yes"), cwd=root, timeout=60)
        for _ in range(150):
            if marker.exists():
                break
            time.sleep(0.1)
        expect(marker.exists() and plistlib.loads(plist.read_bytes()).get("ProbeInstalled"),
               "the update was not installed")
        print("A signed update is refused, installed and started as asked")
    finally:
        server.shutdown()
        # The system keeps an empty file for a deleted domain.
        subprocess.run(["defaults", "delete", probe], check=False, capture_output=True)
        for folder in ("Preferences", "Caches", "HTTPStorages"):
            for left in (Path.home() / "Library" / folder).glob(probe + "*"):
                shutil.rmtree(left) if left.is_dir() else left.unlink()
