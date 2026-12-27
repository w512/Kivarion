# Kivarion

A native password manager for macOS that works with KeePass databases (`.kdbx` files). There is no account and no cloud: a database is a file on your disk, and you decide where it is kept.

## Install

Download the disk image from the [latest release](https://github.com/w512/Kivarion/releases/latest), open it and drag Kivarion to Applications. Kivarion 2 requires macOS 13 or later and runs on Apple Silicon and Intel. The last version for Windows and Linux is [1.8.1](https://github.com/w512/Kivarion/releases/tag/v1.8.1).

## Features

- **KDBX 4.1 databases**, unlocked with a master password, a key file or both. KDBX 4.0 files are converted to 4.1 with the first change, after a question. Files with elements Kivarion does not know open read-only.
- **Automatic saving** with rotating backups beside the database. If another app changed the file, Kivarion asks instead of overwriting it.
- **Entries** with protected fields, credit cards, icons, attachments with Quick Look, and history with restore.
- **Automatic locking** after inactivity, when switching to another app, and when the Mac locks or sleeps. Copied passwords are cleared from the clipboard.
- **Touch ID** and a password generator.

Kivarion goes online only to check for updates and to download site icons. Both happen only when you ask, or after you turn them on in **Settings…**.

## Build on macOS

Install Xcode and rustup with the stable toolchain. From the repository root run

```sh
rustup target add --toolchain stable aarch64-apple-darwin x86_64-apple-darwin
./scripts/build-app.sh
open "target/Kivarion.app"
```

The build generates Swift bindings and a universal XCFramework, compiles both architectures and signs the app locally. The app includes a pinned [Sparkle](https://sparkle-project.org) release, downloaded on the first build. Signed and notarized releases are described in [RELEASING.md](RELEASING.md).

To try your build, copy `fixtures/TestDatabase.kdbx` to a temporary directory. Open the copy with password `123`. It is a KDBX 4.0 file: the first change asks to convert it to 4.1 and keeps the old version as `.bak`. Changes in a writable database are saved automatically. Use ⌘L to lock the vault. Closing the window with ⌘W leaves the session open.

## Checks

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
./scripts/test-native.sh
```

Bun is used for compatibility tests. The full verification also requires KeePassXC CLI.

```sh
bun install --frozen-lockfile
bun test
./scripts/test-copies.sh
bun run verify
```

The previous client, written with Tauri, is kept in the Git tag `last-tauri`. The optional performance comparison, `./scripts/benchmark.sh`, needs the Git tag `last-tauri` and Python 3. It builds a disposable copy under `target/`.

## License

[GPL-3.0-only](LICENSE). The vendored keepass library retains its [own license](vendor/keepass/LICENSE).
