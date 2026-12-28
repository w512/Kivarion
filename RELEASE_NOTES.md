# Kivarion 2.0.1

This version fixes security problems found in a review of the whole app. Updating is recommended for everyone.

## Security

- **Pictures.** An SVG icon or attachment can no longer make Kivarion open files or network folders named in it. A damaged GIF no longer keeps the processor busy, and a small file cannot unpack to a huge picture.
- **Damaged databases.** A `.kdbx` file with a damaged header no longer ends the app. A file that asks for more than 4 GB of memory or for minutes of work to unlock is refused.
- **Linux.** The automatic lock on sleep and screen lock survives a lost connection to D-Bus.
- **Windows.** A password is never copied without the marks that keep it out of the clipboard history.

## Also new

- When icon.horse has no icon of a site, Kivarion can look for it on the site itself. If site icons were already on, it asks once.
- Icons in the `.ico` format are shown.
- An error message above the list can be closed.

## Before you upgrade from 1.8

- **Keep a copy of your database.** Kivarion 2.0 writes KDBX 4.1. It asks before it converts a KDBX 4.0 file and keeps the old version beside it as `.bak`. Later changes are only in the converted file.
- **On a Mac, turn on Touch ID again** when you first unlock your database. Other settings can be imported with **Settings… → Import from Kivarion 1.8**.
- **Site icons** are no longer downloaded unless you turn this on in **Settings…**.
- **On Windows**, a copy installed from the `.msi` file has to be removed first in **Settings → Apps**. The `.exe` installer replaces its own earlier version.
- **On Linux**, there is no `.rpm` package any more. Use the AppImage.

See the [changelog](https://github.com/w512/Kivarion/blob/v2.0.1/CHANGELOG.md) for all changes.

## Install

Quit the previous version first.

- **macOS 13 or later**, Apple Silicon or Intel: open `Kivarion-2.0.1-universal.dmg` and drag Kivarion to Applications. The app and the image are signed and notarized.
- **Windows 10 or 11**, x64: run `Kivarion-2.0.1-x64-setup.exe`. It installs for the current user, without administrator rights. The installer is not signed, so Windows may show a warning.
- **Linux**, x86_64 with Vulkan and glibc 2.39 (Ubuntu 24.04, Debian 13 or later): install `Kivarion-2.0.1_amd64.deb`, or make `Kivarion-2.0.1-x86_64.AppImage` executable and run it.

`SHA256SUMS.txt` has the checksums of the Windows and Linux files.
