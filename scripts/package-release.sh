#!/usr/bin/env bash
set -euo pipefail

# Build and package Linux release artifacts (.tar.gz, .deb, .rpm, .AppImage) + SHA256SUMS.
#
# Usage: scripts/package-release.sh [VERSION]
#
# Environment:
#   ARGBFY_TARGET       Rust target triple to package (for example armv7-unknown-linux-gnueabihf).
#                       Do not use CARGO_BUILD_TARGET: cargo reads it too, and an empty value stops cargo.
#                       Empty means the host target (target/release).
#   BIN_RUNNER          Command prefix that runs a target binary on this host
#                       (for example "qemu-arm -L /usr/arm-linux-gnueabihf").
#                       The script runs the built CLI once to make the udev rules.
#   APPIMAGETOOL        Path to appimagetool. Empty means: find it on PATH, else skip the AppImage.
#   SKIP_BUILD=1        Use the binaries that are already built.
VERSION="${1:-$(grep -m1 '^version = ' Cargo.toml | sed -E 's/version = "(.*)"/\1/')}"
OS="linux"
TARGET="${ARGBFY_TARGET:-}"
if [ -n "${TARGET}" ]; then
  TARGET_ARCH="${TARGET%%-*}"
  BIN_DIR="target/${TARGET}/release"
else
  TARGET_ARCH="$(uname -m)"
  BIN_DIR="target/release"
fi

# ARCH is the asset token. It must agree with argbfy-core::updater::release_arch_token.
case "${TARGET_ARCH}" in
  x86_64 | amd64)
    ARCH="x86_64"; DEB_ARCH="amd64"; RPM_ARCH="x86_64"; APPIMAGE_ARCH="x86_64" ;;
  aarch64 | arm64)
    ARCH="aarch64"; DEB_ARCH="arm64"; RPM_ARCH="aarch64"; APPIMAGE_ARCH="aarch64" ;;
  armv7 | armv7l | armv7hl | armhf)
    ARCH="armv7"; DEB_ARCH="armhf"; RPM_ARCH="armv7hl"; APPIMAGE_ARCH="armhf" ;;
  i686 | i586 | i386 | x86)
    ARCH="i686"; DEB_ARCH="i386"; RPM_ARCH="i686"; APPIMAGE_ARCH="i686" ;;
  *)
    ARCH="${TARGET_ARCH}"; DEB_ARCH="${TARGET_ARCH}"; RPM_ARCH="${TARGET_ARCH}"; APPIMAGE_ARCH="${TARGET_ARCH}" ;;
esac

OUT_DIR="dist/release"
STAGE_DIR="${OUT_DIR}/stage-${VERSION}-${OS}-${ARCH}"
ARCHIVE="argbfy-${OS}-${ARCH}.tar.gz"

if [ "${SKIP_BUILD:-0}" != "1" ]; then
  if [ -n "${TARGET}" ]; then
    cargo build --release --workspace --target "${TARGET}"
  else
    cargo build --release --workspace
  fi
fi

for bin in argbfy argbfy-gui; do
  if [ ! -x "${BIN_DIR}/${bin}" ]; then
    echo "error: ${BIN_DIR}/${bin} does not exist. Build it first." >&2
    exit 1
  fi
done

rm -rf "${STAGE_DIR}"
mkdir -p "${OUT_DIR}" "${STAGE_DIR}"
cp "${BIN_DIR}/argbfy" "${STAGE_DIR}/argbfy"
cp "${BIN_DIR}/argbfy-gui" "${STAGE_DIR}/argbfy-gui"
cp README.md "${STAGE_DIR}/"
if [ -f LICENSE ]; then cp LICENSE "${STAGE_DIR}/"; fi

# 1. Portable .tar.gz
(
  cd "${STAGE_DIR}"
  tar -czf "../${ARCHIVE}" ./*
)

# Generate udev rules & systemd user unit from built binary
UDEV_FILE="${STAGE_DIR}/60-argbfy.rules"
SYSTEMD_FILE="${STAGE_DIR}/argbfy.service"
DESKTOP_FILE="${STAGE_DIR}/argbfy.desktop"
# shellcheck disable=SC2086 # BIN_RUNNER is a command prefix with arguments.
${BIN_RUNNER:-} "${BIN_DIR}/argbfy" udev > "${UDEV_FILE}"
cat > "${SYSTEMD_FILE}" <<EOF
[Unit]
Description=ARGBfy RGB/ARGB Hardware Controller Daemon
Documentation=https://github.com/jahkd/ARGBfy
After=graphical-session.target
# USB and SMBus devices can appear late at boot. Do not stop the restarts after a burst.
StartLimitIntervalSec=0

[Service]
Type=simple
ExecStart=/usr/bin/argbfy daemon
Restart=on-failure
RestartSec=3

[Install]
WantedBy=default.target
EOF
cat > "${DESKTOP_FILE}" <<EOF
[Desktop Entry]
Type=Application
Name=ARGBfy
Comment=Standalone multi-vendor RGB/ARGB hardware controller
Exec=/usr/bin/argbfy-gui --window
Icon=argbfy
Terminal=false
Categories=Utility;HardwareSettings;
EOF

# 2. Debian .deb package
if command -v dpkg-deb >/dev/null 2>&1; then
  DEB_ROOT="${STAGE_DIR}/deb-root"
  mkdir -p "${DEB_ROOT}/DEBIAN" \
    "${DEB_ROOT}/usr/bin" \
    "${DEB_ROOT}/usr/lib/udev/rules.d" \
    "${DEB_ROOT}/usr/lib/systemd/user" \
    "${DEB_ROOT}/usr/share/applications" \
    "${DEB_ROOT}/usr/share/icons/hicolor/32x32/apps" \
    "${DEB_ROOT}/usr/share/icons/hicolor/48x48/apps" \
    "${DEB_ROOT}/usr/share/icons/hicolor/64x64/apps" \
    "${DEB_ROOT}/usr/share/icons/hicolor/128x128/apps" \
    "${DEB_ROOT}/usr/share/icons/hicolor/256x256/apps" \
    "${DEB_ROOT}/usr/share/icons/hicolor/scalable/apps"
  install -Dm755 "${BIN_DIR}/argbfy" "${DEB_ROOT}/usr/bin/argbfy"
  install -Dm755 "${BIN_DIR}/argbfy-gui" "${DEB_ROOT}/usr/bin/argbfy-gui"
  install -Dm644 "${UDEV_FILE}" "${DEB_ROOT}/usr/lib/udev/rules.d/60-argbfy.rules"
  install -Dm644 "${SYSTEMD_FILE}" "${DEB_ROOT}/usr/lib/systemd/user/argbfy.service"
  install -Dm644 "${DESKTOP_FILE}" "${DEB_ROOT}/usr/share/applications/argbfy.desktop"
  install -Dm644 assets/icons/argbfy-32.png "${DEB_ROOT}/usr/share/icons/hicolor/32x32/apps/argbfy.png"
  install -Dm644 assets/icons/argbfy-48.png "${DEB_ROOT}/usr/share/icons/hicolor/48x48/apps/argbfy.png"
  install -Dm644 assets/icons/argbfy-64.png "${DEB_ROOT}/usr/share/icons/hicolor/64x64/apps/argbfy.png"
  install -Dm644 assets/icons/argbfy-128.png "${DEB_ROOT}/usr/share/icons/hicolor/128x128/apps/argbfy.png"
  install -Dm644 assets/icons/argbfy-256.png "${DEB_ROOT}/usr/share/icons/hicolor/256x256/apps/argbfy.png"
  install -Dm644 assets/icons/argbfy.svg "${DEB_ROOT}/usr/share/icons/hicolor/scalable/apps/argbfy.svg"
  cat > "${DEB_ROOT}/DEBIAN/control" <<EOF
Package: argbfy
Version: ${VERSION}
Section: utils
Priority: optional
Architecture: ${DEB_ARCH}
Maintainer: Jahanzaib Durrani <me@jahanzaibdurrani.com>
Homepage: https://github.com/jahkd/ARGBfy
Description: Standalone multi-vendor RGB/ARGB hardware controller
 Control ASUS Aura, Corsair, NZXT, MSI, Gigabyte, Lian Li, Cooler Master,
 Razer, and WLED RGB/ARGB hardware with perceptual luminosity and profiles.
EOF
  cat > "${DEB_ROOT}/DEBIAN/postinst" <<EOF
#!/bin/sh
set -e
if command -v udevadm >/dev/null 2>&1; then
  udevadm control --reload-rules || true
  udevadm trigger || true
fi
EOF
  chmod 755 "${DEB_ROOT}/DEBIAN/postinst"
  dpkg-deb --build --root-owner-group "${DEB_ROOT}" "${OUT_DIR}/argbfy_${VERSION}_${DEB_ARCH}.deb"
fi

# 3. RPM package
if command -v rpmbuild >/dev/null 2>&1; then
  RPM_TOP="${PWD}/${STAGE_DIR}/rpmbuild"
  mkdir -p "${RPM_TOP}"/{BUILD,RPMS,SOURCES,SPECS,SRPMS}
  cat > "${RPM_TOP}/SPECS/argbfy.spec" <<EOF
Name:           argbfy
Version:        ${VERSION}
Release:        1
Summary:        Standalone multi-vendor RGB/ARGB hardware controller
License:        MIT
URL:            https://github.com/jahkd/ARGBfy
AutoReqProv:    no

%description
Standalone multi-vendor RGB/ARGB hardware controller with perceptual luminosity control and profiles.

%install
install -Dm755 ${PWD}/${BIN_DIR}/argbfy %{buildroot}/usr/bin/argbfy
install -Dm755 ${PWD}/${BIN_DIR}/argbfy-gui %{buildroot}/usr/bin/argbfy-gui
install -Dm644 ${PWD}/${UDEV_FILE} %{buildroot}/usr/lib/udev/rules.d/60-argbfy.rules
install -Dm644 ${PWD}/${SYSTEMD_FILE} %{buildroot}/usr/lib/systemd/user/argbfy.service
install -Dm644 ${PWD}/${DESKTOP_FILE} %{buildroot}/usr/share/applications/argbfy.desktop
install -Dm644 ${PWD}/assets/icons/argbfy-32.png %{buildroot}/usr/share/icons/hicolor/32x32/apps/argbfy.png
install -Dm644 ${PWD}/assets/icons/argbfy-48.png %{buildroot}/usr/share/icons/hicolor/48x48/apps/argbfy.png
install -Dm644 ${PWD}/assets/icons/argbfy-64.png %{buildroot}/usr/share/icons/hicolor/64x64/apps/argbfy.png
install -Dm644 ${PWD}/assets/icons/argbfy-128.png %{buildroot}/usr/share/icons/hicolor/128x128/apps/argbfy.png
install -Dm644 ${PWD}/assets/icons/argbfy-256.png %{buildroot}/usr/share/icons/hicolor/256x256/apps/argbfy.png
install -Dm644 ${PWD}/assets/icons/argbfy.svg %{buildroot}/usr/share/icons/hicolor/scalable/apps/argbfy.svg

%files
/usr/bin/argbfy
/usr/bin/argbfy-gui
/usr/lib/udev/rules.d/60-argbfy.rules
/usr/lib/systemd/user/argbfy.service
/usr/share/applications/argbfy.desktop
/usr/share/icons/hicolor/32x32/apps/argbfy.png
/usr/share/icons/hicolor/48x48/apps/argbfy.png
/usr/share/icons/hicolor/64x64/apps/argbfy.png
/usr/share/icons/hicolor/128x128/apps/argbfy.png
/usr/share/icons/hicolor/256x256/apps/argbfy.png
/usr/share/icons/hicolor/scalable/apps/argbfy.svg

%post
if command -v udevadm >/dev/null 2>&1; then
  udevadm control --reload-rules || true
  udevadm trigger --subsystem-match=hidraw --subsystem-match=i2c-dev || true
fi
EOF
  # The host strip and debuginfo tools cannot read binaries of a different architecture.
  # Turn off the post-install processing. The spec only copies the files that cargo built.
  rpmbuild --define "_topdir ${RPM_TOP}" --define "_build_id_links none" \
    --define "debug_package %{nil}" --define "__os_install_post %{nil}" \
    --target "${RPM_ARCH}" -bb "${RPM_TOP}/SPECS/argbfy.spec"
  cp "${RPM_TOP}/RPMS/${RPM_ARCH}/argbfy-${VERSION}-1.${RPM_ARCH}.rpm" "${OUT_DIR}/argbfy-${VERSION}-1.${RPM_ARCH}.rpm"
fi

# 4. Linux AppImage
APPIMAGETOOL="${APPIMAGETOOL:-$(command -v appimagetool || true)}"
if [ -n "${APPIMAGETOOL}" ]; then
  APPDIR="${STAGE_DIR}/ARGBfy.AppDir"
  mkdir -p "${APPDIR}/usr/bin"
  install -Dm755 "${BIN_DIR}/argbfy" "${APPDIR}/usr/bin/argbfy"
  install -Dm755 "${BIN_DIR}/argbfy-gui" "${APPDIR}/usr/bin/argbfy-gui"
  install -Dm644 assets/icons/argbfy-256.png "${APPDIR}/argbfy.png"
  ln -sf argbfy.png "${APPDIR}/.DirIcon"
  cat > "${APPDIR}/argbfy.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=ARGBfy
Comment=Standalone multi-vendor RGB/ARGB hardware controller
Exec=argbfy-gui
Icon=argbfy
Terminal=false
Categories=Utility;
EOF
  cat > "${APPDIR}/AppRun" <<'EOF'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
ARGV0_BASE="$(basename "${ARGV0:-$0}")"
if [ "${ARGV0_BASE}" = "argbfy" ]; then
  exec "${HERE}/usr/bin/argbfy" "$@"
elif [ "${1:-}" = "cli" ] || [ "${1:-}" = "--cli" ]; then
  shift
  exec "${HERE}/usr/bin/argbfy" "$@"
else
  exec "${HERE}/usr/bin/argbfy-gui" "$@"
fi
EOF
  chmod 755 "${APPDIR}/AppRun"
  APPIMAGE_OUT="${OUT_DIR}/argbfy-${VERSION}-linux-${ARCH}.AppImage"
  if ! ARCH="${APPIMAGE_ARCH}" "${APPIMAGETOOL}" --appimage-extract-and-run "${APPDIR}" "${APPIMAGE_OUT}"; then
    if [ "${APPIMAGE_OPTIONAL:-0}" = "1" ]; then
      echo "warning: appimagetool failed for ${APPIMAGE_ARCH}. The release has no AppImage for ${ARCH}." >&2
      rm -f "${APPIMAGE_OUT}"
    else
      exit 1
    fi
  fi
fi

rm -rf "${STAGE_DIR}"

# 5. Checksums
(
  cd "${OUT_DIR}"
  rm -f SHA256SUMS SHA256SUMS.txt ./*.sha256
  for f in argbfy-* argbfy_*; do
    [ -f "$f" ] || continue
    sha256sum "$f" > "${f}.sha256"
  done
  sha256sum argbfy-*.tar.gz argbfy_*.deb argbfy-*.rpm argbfy-*.AppImage 2>/dev/null | sort -k2 > SHA256SUMS.txt || true
  cp SHA256SUMS.txt SHA256SUMS
)

echo "Packaged Linux release artifacts in ${OUT_DIR}:"
ls -lh "${OUT_DIR}"
cat "${OUT_DIR}/SHA256SUMS.txt"
