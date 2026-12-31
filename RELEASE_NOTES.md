# Kivarion 2.0.3

This version lets you delete earlier versions of an entry and fixes the **Notes** field.

## New

- **History.** **Delete…** removes one earlier version of an entry, and **Delete All…** removes all of them, with the attachments only kept there. Backups made before still have them.

## Fixed

- The text of **Notes** begins at the top. It was in the middle when a new entry opened with a higher field.
- The history now says that the date of a version is when it was changed.

If you still use 2.0.0 or an earlier version, please update: 2.0.1 fixed security problems.

## Before you upgrade from 1.8

- **Keep a copy of your database.** Kivarion 2.0 writes KDBX 4.1. It asks before it converts a KDBX 4.0 file and keeps the old version beside it as `.bak`. Later changes are only in the converted file.
- **On a Mac, turn on Touch ID again** when you first unlock your database. Other settings can be imported with **Settings… → Import from Kivarion 1.8**.
- **Site icons** are no longer downloaded unless you turn this on in **Settings…**.
- **On Windows**, a copy installed from the `.msi` file has to be removed first in **Settings → Apps**. The `.exe` installer replaces its own earlier version.
- **On Linux**, there is no `.rpm` package any more. Use the AppImage.

See the [changelog](https://github.com/w512/Kivarion/blob/v2.0.3/CHANGELOG.md) for all changes.

## Install

Quit the previous version first.

- **macOS 13 or later**, Apple Silicon or Intel: open `Kivarion-2.0.3-universal.dmg` and drag Kivarion to Applications. The app and the image are signed and notarized.
- **Windows 10 or 11**, x64: run `Kivarion-2.0.3-x64-setup.exe`. It installs for the current user, without administrator rights. The installer is not signed, so Windows may show a warning.
- **Linux**, x86_64 with Vulkan and glibc 2.39 (Ubuntu 24.04, Debian 13 or later): install `Kivarion-2.0.3_amd64.deb`, or make `Kivarion-2.0.3-x86_64.AppImage` executable and run it.

`SHA256SUMS.txt` has the checksums of the Windows and Linux files.
