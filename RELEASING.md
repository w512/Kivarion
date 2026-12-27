# Releasing Kivarion

The app is built, signed and notarized on a Mac. GitHub Actions only creates a draft with the release notes when a tag is pushed. Publication is a separate step.

## Prepare a build

1. Set `CFBundleShortVersionString` in [Info.plist](macos/Resources/Info.plist) and the same `version` in [Cargo.toml](crates/kivarion-desktop/Cargo.toml) of the client.
2. Update [CHANGELOG.md](CHANGELOG.md) and [RELEASE_NOTES.md](RELEASE_NOTES.md). The first line of the notes is `# Kivarion <version>`.
3. Run the checks in [README.md](README.md).
4. Run `python3 scripts/build-number.py next`. It raises `CFBundleVersion` when the code differs from the previous build. Sparkle compares this integer. Commit the new number before tagging.

## Signing setup

Keep private keys and account credentials outside the checkout. Four things are needed.

- A Developer ID Application certificate.
- A provisioning profile that includes this certificate. Touch ID needs it.
- A notarytool Keychain profile, created once with `xcrun notarytool store-credentials <name>`.
- The Sparkle signing key for `SUPublicEDKey` in Info.plist. Its Keychain account is `us.blokhin.kivarion`.

Back up the Sparkle key. Without it, installed copies refuse every later update. `generate_keys` is in the folder printed by `./scripts/sparkle-macos.sh`:

```sh
target/sparkle-2.11.0/bin/generate_keys --account us.blokhin.kivarion -x <file outside the checkout>
```

## Create the files

```sh
export SIGN_IDENTITY="<Developer ID Application certificate fingerprint>"
export PROVISION_PROFILE="<path to the profile>"
export NOTARY_PROFILE="<name>"
python3 scripts/release-macos.py --local   # rehearsal, nothing is sent to Apple
python3 scripts/release-macos.py
```

The script sends the app to Apple, attaches its ticket, then does the same with the disk image. It signs the Sparkle feed for the final image, installs the app from the image into a temporary folder and runs a test update from a server on this Mac. After an interruption, use `--resume` for the same build.

The three files are in `target/release-<version>-<build>/assets`:

- `Kivarion-2.0.0-universal.dmg`
- `Kivarion-2.0.0-universal.dmg.sha256`
- `appcast.xml`

Test this image on a clean Mac before publishing. Any change to the code needs a new build number, a new image and a new feed.

## Publish after approval

Push the reviewed commit to master, then tag it:

```sh
git tag -a v2.0.0 -m "Kivarion 2.0.0"
git push origin refs/tags/v2.0.0
```

The workflow checks that the tag matches the version and creates a draft. It never changes an existing release. Attach the three files to the draft, nothing else from `target/`.

Publish the release as the latest one, not as a pre-release: installed copies read the feed from [releases/latest](https://github.com/w512/Kivarion/releases/latest/download/appcast.xml). Every later release needs its own `appcast.xml`, or the update check fails.

After publishing, compare the downloaded files with the local ones and update an earlier build with **Check for Updates…**.
