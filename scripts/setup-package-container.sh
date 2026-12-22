#!/usr/bin/env bash
set -euxo pipefail

# Install the tools that build the Linux packages in an Ubuntu 22.04 container.
# CI, the release workflow, and scripts/package-in-container.sh run this script as root.
#
# Usage: scripts/setup-package-container.sh [TARGET]
#
#   TARGET    Empty for the host architecture, or armv7-unknown-linux-gnueabihf to cross-compile.
#
# The script writes NAME=value lines for the build to GITHUB_ENV, or to
# /opt/argbfy-build.env when GITHUB_ENV is empty.

TARGET="${1:-}"
ENV_FILE="${GITHUB_ENV:-/opt/argbfy-build.env}"
APPIMAGETOOL_VERSION="1.9.1"
RUNTIME_VERSION="20251108"

export DEBIAN_FRONTEND=noninteractive
apt-get update
apt-get install -y --no-install-recommends \
  binutils ca-certificates curl file gcc git libc6-dev libudev-dev pkg-config rpm xz-utils

case "${TARGET:-$(uname -m)}" in
  x86_64)
    RUNTIME_ARCH="x86_64"
    RUNTIME_SHA256="2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d" ;;
  aarch64)
    RUNTIME_ARCH="aarch64"
    RUNTIME_SHA256="00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444" ;;
  armv7-unknown-linux-gnueabihf)
    RUNTIME_ARCH="armhf"
    RUNTIME_SHA256="e9060d37577b8a29914ec12d8740add24e19ff29012fb1fa0f60daf62db0688d"
    # GitHub arm64 runners cannot run AArch32 code. Cross-compile on x86_64 with armhf multiarch
    # libraries, and run the target programs with qemu-arm. The amd64 mirrors have no armhf files.
    sed -i -E 's/^deb /deb [arch=amd64] /' /etc/apt/sources.list
    # shellcheck source=/dev/null
    . /etc/os-release
    for suite in "${VERSION_CODENAME}" "${VERSION_CODENAME}-updates" "${VERSION_CODENAME}-security"; do
      echo "deb [arch=armhf] http://ports.ubuntu.com/ubuntu-ports ${suite} main universe"
    done > /etc/apt/sources.list.d/armhf.list
    dpkg --add-architecture armhf
    apt-get update
    apt-get install -y --no-install-recommends \
      gcc-arm-linux-gnueabihf libc6-dev-armhf-cross qemu-user libudev-dev:armhf
    cat >> "${ENV_FILE}" <<'EOF'
CARGO_TARGET_ARMV7_UNKNOWN_LINUX_GNUEABIHF_LINKER=arm-linux-gnueabihf-gcc
CARGO_TARGET_ARMV7_UNKNOWN_LINUX_GNUEABIHF_RUNNER=qemu-arm -L /usr/arm-linux-gnueabihf
CC_armv7_unknown_linux_gnueabihf=arm-linux-gnueabihf-gcc
AR_armv7_unknown_linux_gnueabihf=arm-linux-gnueabihf-ar
PKG_CONFIG_ALLOW_CROSS=1
PKG_CONFIG_LIBDIR=/usr/lib/arm-linux-gnueabihf/pkgconfig:/usr/share/pkgconfig
PKG_CONFIG_SYSROOT_DIR=/
BIN_RUNNER=qemu-arm -L /usr/arm-linux-gnueabihf
EOF
    ;;
  *) echo "error: no package build exists for ${TARGET:-$(uname -m)}." >&2; exit 1 ;;
esac

case "$(uname -m)" in
  x86_64) TOOL_SHA256="ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0" ;;
  aarch64) TOOL_SHA256="f0837e7448a0c1e4e650a93bb3e85802546e60654ef287576f46c71c126a9158" ;;
  *) echo "error: no appimagetool checksum exists for $(uname -m)." >&2; exit 1 ;;
esac
releases="https://github.com/AppImage"
curl -fsSL --retry 3 -o /opt/appimagetool \
  "${releases}/appimagetool/releases/download/${APPIMAGETOOL_VERSION}/appimagetool-$(uname -m).AppImage"
curl -fsSL --retry 3 -o /opt/appimage-runtime \
  "${releases}/type2-runtime/releases/download/${RUNTIME_VERSION}/runtime-${RUNTIME_ARCH}"
sha256sum --check --strict <<EOF
${TOOL_SHA256}  /opt/appimagetool
${RUNTIME_SHA256}  /opt/appimage-runtime
EOF
chmod +x /opt/appimagetool
{
  echo "APPIMAGETOOL=/opt/appimagetool"
  echo "APPIMAGE_RUNTIME=/opt/appimage-runtime"
} >> "${ENV_FILE}"
