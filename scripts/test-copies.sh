#!/bin/bash
# Files written by the client are read by kdbxweb and KeePassXC.
set -euo pipefail
cd "$(dirname "$0")/.."
check() { for sums in fixtures/SHA256SUMS fixtures/*.sha256; do shasum -a 256 -c "$sums"; done; }
check
mkdir -p runs
KIVARION_TEST_COPIES="$(mktemp -d "$PWD/runs/copies.XXXXXXXX")"
export KIVARION_TEST_COPIES
cargo test --locked -p kivarion-desktop -- \
    a_converted_file_keeps_everything_else \
    a_new_database_goes_to_its_first_file \
    a_backup_with_the_old_password_gets_the_new_one \
    a_recovery_copy_is_a_private_database \
    a_card_keeps_its_secrets_files_icon_and_history
bun scripts/check-copies.js
check
