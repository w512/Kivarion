#!/bin/bash
# Keep the optional Tauri comparison independent of sibling checkouts.
set -euo pipefail
cd "$(dirname "$0")/.."
dest=target/legacy-tauri
mkdir -p "$dest/public"
git archive last-tauri src src-tauri index.html vite.config.js package.json bun.lock | tar -xf - -C "$dest"
(cd "$dest" && bun install --frozen-lockfile)
