# Kivarion

A native KeePass password manager for macOS 13 and later. The SwiftUI and AppKit client uses a Rust workspace through UniFFI. It supports KDBX 4.1 autosave, backup rotation, history, attachments, Quick Look and Touch ID.

**Development preview. Use disposable databases only.** The [pre-release audit](docs/Audit.md) describes the data loss bugs fixed so far and the remaining limits. The last cross-platform Tauri client is available from the Git tag `last-tauri` and branch `legacy/tauri`.

[Release checklist](docs/Release.md) · [Design notes](docs/Design.md) · [KDBX support](docs/KDBX.md)

## Build on macOS

Install Xcode and rustup with the stable toolchain. From the repository root run

```sh
rustup target add --toolchain stable aarch64-apple-darwin x86_64-apple-darwin
./scripts/build-app.sh
open "target/Kivarion.app"
```

The build generates Swift bindings and a universal XCFramework, compiles both architectures and signs the app locally. Signed and notarized disk images are built locally as described in [the release checklist](docs/Release.md) (in Russian).

To try the app, copy `fixtures/TestDatabase.kdbx` to a temporary directory. Open the copy with password `123`. For KDBX 4.0, choose **Create 4.1 Copy…** to enable editing. Changes in a writable database are saved automatically. Use ⌘L to lock the vault. Closing the window with ⌘W leaves the session open.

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

The optional [performance comparison](docs/Design.md) needs the Git tag `last-tauri` and Python 3. It builds a disposable copy under `target/`.

## License

[GPL-3.0-only](LICENSE). The vendored keepass library retains its [own license](vendor/keepass/LICENSE).
