# Kivarion 2.0.2

This version remembers its window, tells about new versions on Windows and Linux, and fixes several errors.

## New

- **Window.** Kivarion opens where you left it, with the same size, maximized or not.
- **New versions on Windows and Linux.** Turn on **Settings… → Updates → Look for new versions every day**, and Kivarion tells you when there is one. Nothing is downloaded by itself.
- **Large windows.** **Settings… → Use the full width for entry details** lets an entry fill the window.
- **Site addresses** open with a click. A part of an address can still be selected with a drag.

## Fixed

- The columns of groups and entries keep their widths when the window changes its size.
- A wrong password for a KDBX 3.1 file is no longer reported as a damaged database.
- **Reload…** is offered after any failed write, not only when another program changed the file.

If you still use 2.0.0 or an earlier version, please update: 2.0.1 fixed security problems.

## Before you upgrade from 1.8

- **Keep a copy of your database.** Kivarion 2.0 writes KDBX 4.1. It asks before it converts a KDBX 4.0 file and keeps the old version beside it as `.bak`. Later changes are only in the converted file.
- **On a Mac, turn on Touch ID again** when you first unlock your database. Other settings can be imported with **Settings… → Import from Kivarion 1.8**.
- **Site icons** are no longer downloaded unless you turn this on in **Settings…**.
- **On Windows**, a copy installed from the `.msi` file has to be removed first in **Settings → Apps**. The `.exe` installer replaces its own earlier version.
- **On Linux**, there is no `.rpm` package any more. Use the AppImage.

See the [changelog](https://github.com/w512/Kivarion/blob/v2.0.2/CHANGELOG.md) for all changes.

## Install

Quit the previous version first.

- **macOS 13 or later**, Apple Silicon or Intel: open `Kivarion-2.0.2-universal.dmg` and drag Kivarion to Applications. The app and the image are signed and notarized.
- **Windows 10 or 11**, x64: run `Kivarion-2.0.2-x64-setup.exe`. It installs for the current user, without administrator rights. The installer is not signed, so Windows may show a warning.
- **Linux**, x86_64 with Vulkan and glibc 2.39 (Ubuntu 24.04, Debian 13 or later): install `Kivarion-2.0.2_amd64.deb`, or make `Kivarion-2.0.2-x86_64.AppImage` executable and run it.

`SHA256SUMS.txt` has the checksums of the Windows and Linux files.
