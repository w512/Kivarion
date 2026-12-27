#!/bin/bash
# Creates a GitHub draft for the pushed tag with the packages for Windows and
# Linux. The files for macOS are attached and the release is published by hand.
# A published release is never changed.
set -euo pipefail
cd "$(dirname "$0")/.."
tag=${GITHUB_REF_NAME:?Missing tag}
version=$(python3 -c 'import plistlib; print(plistlib.load(open("macos/Resources/Info.plist", "rb"))["CFBundleShortVersionString"])')
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ && $tag == "v$version" ]] ||
    { echo "::error::The tag must be v$version"; exit 1; }
[[ $(head -1 RELEASE_NOTES.md) == "# Kivarion $version" ]] ||
    { echo "::error::RELEASE_NOTES.md is not for $version"; exit 1; }
files=("Kivarion-$version-x64-setup.exe" "Kivarion-${version}_amd64.deb" "Kivarion-$version-x86_64.AppImage")
(
    cd target/dist
    for file in "${files[@]}"; do test -s "$file"; done
    sha256sum "${files[@]}" > SHA256SUMS.txt
)
# Drafts are listed too. An API failure is not taken for a missing release.
found=$(gh api --paginate "repos/$GITHUB_REPOSITORY/releases?per_page=100" |
    jq -r --arg tag "$tag" '.[] | select(.tag_name == $tag) | if .draft then "draft" else "published" end')
case "$found" in
    '') gh release create "$tag" --verify-tag --draft --title "Kivarion $version" --notes-file RELEASE_NOTES.md ;;
    draft) echo "Using the draft for $tag" ;;
    *) echo "::error::$tag is already published"; exit 1 ;;
esac
cd target/dist
gh release upload "$tag" "${files[@]}" SHA256SUMS.txt --clobber
