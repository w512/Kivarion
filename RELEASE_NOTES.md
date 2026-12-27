# Kivarion 2.0.0

Kivarion has been rewritten as a native macOS app. It works with the same KeePass databases and keeps automatic saving, backups, entry history and Touch ID.

## Highlights

- **Native macOS app.** The interface is built with SwiftUI and AppKit, and the database engine is written in Rust.
- **Safer saving.** Files with elements Kivarion does not know open read-only. If an automatic lock cannot save your changes, they go to an encrypted recovery copy.
- **More automatic locking.** The database also locks when the Mac locks or goes to sleep.
- **Updates from the app.** Use **Kivarion → Check for Updates…**. Automatic checks are off until you turn them on in **Settings…**.

## Before you upgrade from 1.8

- **Keep a copy of your database.** Kivarion 2.0 writes KDBX 4.1. It asks before it converts a KDBX 4.0 file and keeps the old version beside it as `.bak`. Later changes are only in the converted file.
- **Turn on Touch ID again** when you first unlock your database. Other settings can be imported with **Settings… → Import from Kivarion 1.8**.
- **Site icons** are no longer downloaded unless you turn this on in **Settings…**.
- **Windows and Linux** builds end with [1.8.1](https://github.com/w512/Kivarion/releases/tag/v1.8.1).

See the [changelog](https://github.com/w512/Kivarion/blob/v2.0.0/CHANGELOG.md) for all changes.

## Install

Quit the previous version, open `Kivarion-2.0.0-universal.dmg` and drag Kivarion to Applications. The app and the image are signed and notarized. Requires macOS 13 or later on Apple Silicon or Intel.
