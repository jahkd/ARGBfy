#!/usr/bin/env bash
set -euo pipefail

# Print the CHANGELOG.md section of a release tag. The release workflow uses it as release notes.
# Stop when the tag and the version in Cargo.toml are different, or when the section is empty.
#
# Usage: scripts/release-notes.sh vX.Y.Z

cd "$(dirname "$0")/.."
TAG="${1:?Usage: scripts/release-notes.sh vX.Y.Z}"
VERSION="$(sed -nE '/^\[workspace\.package\]/,/^\[/s/^version = "(.*)"$/\1/p' Cargo.toml)"
if [ "${TAG}" != "v${VERSION}" ]; then
  echo "error: the tag is ${TAG}, but the version in Cargo.toml is ${VERSION}." >&2
  exit 1
fi
NOTES="$(awk -v heading="## [${VERSION}]" '
  index($0, "## [") == 1 { found = (index($0, heading) == 1); next }
  found
' CHANGELOG.md)"
if [ -z "${NOTES//[[:space:]]/}" ]; then
  echo "error: CHANGELOG.md has no text for ${VERSION}." >&2
  exit 1
fi
# The command substitution removed the last empty lines. Remove the first empty line too.
printf '%s\n' "${NOTES#$'\n'}"
