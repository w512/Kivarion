#!/bin/bash
# Creates an empty GitHub draft for the pushed tag. Files are attached and the
# release is published by hand. An existing release is never changed.
set -euo pipefail
cd "$(dirname "$0")/.."
tag=${GITHUB_REF_NAME:?Missing tag}
version=$(python3 -c 'import plistlib; print(plistlib.load(open("macos/Resources/Info.plist", "rb"))["CFBundleShortVersionString"])')
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ && $tag == "v$version" ]] ||
    { echo "::error::The tag must be v$version"; exit 1; }
[[ $(head -1 RELEASE_NOTES.md) == "# Kivarion $version" ]] ||
    { echo "::error::RELEASE_NOTES.md is not for $version"; exit 1; }
# Drafts are listed too. An API failure is not taken for a missing release.
found=$(gh api --paginate "repos/$GITHUB_REPOSITORY/releases?per_page=100" |
    jq -r --arg tag "$tag" '.[] | select(.tag_name == $tag) | if .draft then "draft" else "published" end')
case "$found" in
    '') gh release create "$tag" --verify-tag --draft --title "Kivarion $version" --notes-file RELEASE_NOTES.md ;;
    draft) echo "The draft for $tag already exists" ;;
    *) echo "::error::$tag is already published"; exit 1 ;;
esac
