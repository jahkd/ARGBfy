#!/usr/bin/env bash
set -euo pipefail

# Build and package a release tarball + SHA256SUMS matching argbfy-core::updater naming.
VERSION="${1:-$(grep -m1 '^version = ' Cargo.toml | sed -E 's/version = "(.*)"/\1/')}"
ARCH="$(uname -m)"
OS="$(uname -s | tr '[:upper:]' '[:lower:]')"
OUT_DIR="dist/release"
STAGE_DIR="${OUT_DIR}/argbfy-${VERSION}-${OS}-${ARCH}"
ARCHIVE="argbfy-${OS}-${ARCH}.tar.gz"

cargo build --release --workspace

rm -rf "${STAGE_DIR}"
mkdir -p "${STAGE_DIR}"
cp target/release/argbfy "${STAGE_DIR}/argbfy"
cp target/release/argbfy-gui "${STAGE_DIR}/argbfy-gui"
cp README.md "${STAGE_DIR}/"
if [ -f LICENSE ]; then cp LICENSE "${STAGE_DIR}/"; fi

(
  cd "${STAGE_DIR}"
  tar -czf "../${ARCHIVE}" *
)

(
  cd "${OUT_DIR}"
  sha256sum "${ARCHIVE}" > SHA256SUMS
  sha256sum "${ARCHIVE}" > "${ARCHIVE}.sha256"
)

echo "Packaged ${OUT_DIR}/${ARCHIVE}"
cat "${OUT_DIR}/SHA256SUMS"
