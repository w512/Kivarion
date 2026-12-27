# Kivarion 2.0.0

Kivarion has been rewritten in Rust for macOS, Windows and Linux. It works with the same KeePass databases and keeps automatic saving, backups, entry history and Touch ID on the Mac.

## Highlights

- **One native app for three systems.** Neither the interface nor the database engine uses a web view any more.
- **Safer saving.** Files with elements Kivarion does not know open read-only. If an automatic lock cannot save your changes, they go to an encrypted recovery copy.
- **More automatic locking.** The database also locks when the screen locks or the computer goes to sleep.
- **Updates from the app on macOS.** Use **Kivarion → Check for Updates…**. Automatic checks are off until you turn them on in **Settings…**.

## Before you upgrade from 1.8

- **Keep a copy of your database.** Kivarion 2.0 writes KDBX 4.1. It asks before it converts a KDBX 4.0 file and keeps the old version beside it as `.bak`. Later changes are only in the converted file.
- **On a Mac, turn on Touch ID again** when you first unlock your database. Other settings can be imported with **Settings… → Import from Kivarion 1.8**.
- **Site icons** are no longer downloaded unless you turn this on in **Settings…**.
- **On Windows**, a copy installed from the `.msi` file has to be removed first in **Settings → Apps**. The `.exe` installer replaces its own earlier version.
- **On Linux**, there is no `.rpm` package any more. Use the AppImage.

See the [changelog](https://github.com/w512/Kivarion/blob/v2.0.0/CHANGELOG.md) for all changes.

## Install

Quit the previous version first.

- **macOS 13 or later**, Apple Silicon or Intel: open `Kivarion-2.0.0-universal.dmg` and drag Kivarion to Applications. The app and the image are signed and notarized.
- **Windows 10 or 11**, x64: run `Kivarion-2.0.0-x64-setup.exe`. It installs for the current user, without administrator rights. The installer is not signed, so Windows may show a warning.
- **Linux**, x86_64 with Vulkan and glibc 2.39 (Ubuntu 24.04, Debian 13 or later): install `Kivarion-2.0.0_amd64.deb`, or make `Kivarion-2.0.0-x86_64.AppImage` executable and run it.

`SHA256SUMS.txt` has the checksums of the Windows and Linux files.
