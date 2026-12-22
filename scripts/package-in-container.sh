#!/usr/bin/env bash
set -euo pipefail

# Build the Linux packages of the current commit in the container image that the release uses.
# The packages go to dist/release. Uncommitted changes are not in the packages.
#
# Usage: scripts/package-in-container.sh [TARGET]
#
#   TARGET    Empty for the host architecture, or armv7-unknown-linux-gnueabihf to cross-compile.

cd "$(dirname "$0")/.."
TARGET="${1:-}"
IMAGE="$(grep -m1 -oE 'ubuntu:22\.04@sha256:[0-9a-f]{64}' .github/workflows/release.yml)"
# The build needs about 1 GB. Do not use /tmp, because it can be a small memory disk.
mkdir -p target
WORK="$(mktemp -d "${PWD}/target/package.XXXXXX")"
trap 'rm -rf "${WORK}"' EXIT
git clone -q --no-local . "${WORK}/src"

docker run --rm -v "${WORK}/src:/src" -w /src \
  -e "ARGBFY_TARGET=${TARGET}" -e "OWNER=$(id -u):$(id -g)" "${IMAGE}" bash -euc '
    trap "chown -R ${OWNER} /src" EXIT
    scripts/setup-package-container.sh "${ARGBFY_TARGET}"
    while IFS= read -r line; do export "${line?}"; done < /opt/argbfy-build.env
    git config --global --add safe.directory /src
    curl -fsSL https://sh.rustup.rs \
      | sh -s -- -y --profile minimal --default-toolchain stable ${ARGBFY_TARGET:+--target "${ARGBFY_TARGET}"}
    . "${HOME}/.cargo/env"
    scripts/package-release.sh
  '
mkdir -p dist/release
cp "${WORK}"/src/dist/release/* dist/release/
