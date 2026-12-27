# Kivarion

A password manager that works with KeePass databases (`.kdbx` files). There is no account and no cloud: a database is a file on your disk, and you decide where it is kept.

**Kivarion 2 is in development.** It will run on macOS, Windows and Linux. The last released version for all three systems is [1.8.1](https://github.com/w512/Kivarion/releases/tag/v1.8.1). Everything is written in Rust: the shared core and a client on [GPUI](https://www.gpui.rs) for all three systems.

## Features

- **KDBX 4.1 databases**, unlocked with a master password, a key file or both. KDBX 4.0 files are converted to 4.1 with the first change, after a question. Files with elements Kivarion does not know open read-only.
- **Automatic saving** with rotating backups beside the database. If another app changed the file, Kivarion asks instead of overwriting it.
- **Entries** with protected fields, credit cards, icons, attachments, and history with restore.
- **Automatic locking** after inactivity, when switching to another app, and when the computer locks or sleeps. Copied passwords are cleared from the clipboard.
- **Touch ID** on the Mac, and a password generator.

Kivarion goes online only to check for updates and to download site icons. Both happen only when you ask, or after you turn them on in **Settings…**.

## Build on macOS

Install Xcode and rustup with the stable toolchain, Rust 1.100 or later. From the repository root run

```sh
rustup update stable
rustup target add --toolchain stable aarch64-apple-darwin x86_64-apple-darwin
./scripts/build-app.sh
open "target/Kivarion.app"
```

The build compiles both architectures into one app and signs it locally. The app includes a pinned [Sparkle](https://sparkle-project.org) release, downloaded on the first build. Signed and notarized releases are described in [RELEASING.md](RELEASING.md).

## Build on Windows and Linux

Install rustup with the stable toolchain. Windows also needs the Visual Studio build tools with the Windows SDK. On Ubuntu, `scripts/linux-deps.sh` installs the libraries.

```sh
cargo +stable build --locked --release -p kivarion-desktop
```

`scripts/package-windows.ps1` and `scripts/package-linux.sh` build the installer, the Debian package and the AppImage.

## Try it

To try your build, copy `fixtures/TestDatabase.kdbx` to a temporary directory. Open the copy with password `123`. It is a KDBX 4.0 file: the first change asks to convert it to 4.1 and keeps the old version as `.bak`. Changes in a writable database are saved automatically. Use ⌘L (Ctrl+L on Windows and Linux) to lock the vault. Closing the window quits the app after everything is written.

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
