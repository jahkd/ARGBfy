#!/usr/bin/env bash
set -euo pipefail

# Build and package Linux release artifacts (.tar.gz, .deb, .rpm, .AppImage) + SHA256SUMS.
#
# The programs must run with glibc 2.34 (RHEL 9). A build on a newer system needs a newer glibc, and
# this script then stops. Use scripts/package-in-container.sh to build on Ubuntu 22.04.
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
#   APPIMAGE_RUNTIME    Path to the AppImage runtime for the target architecture.
#                       Empty means: appimagetool downloads its default runtime.
#   GLIBC_BASELINE      Highest glibc version that the programs can need. The default is 2.34.
#   SKIP_BUILD=1        Use the binaries that are already built.
if [ -n "${CARGO_BUILD_TARGET:-}" ]; then
  echo "error: CARGO_BUILD_TARGET is set. Use ARGBFY_TARGET." >&2
  exit 1
fi
VERSION="${1:-$(grep -m1 '^version = ' Cargo.toml | sed -E 's/version = "(.*)"/\1/')}"
OS="linux"
GLIBC_BASELINE="${GLIBC_BASELINE:-2.34}"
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
    ARCH="x86_64"; DEB_ARCH="amd64"; RPM_ARCH="x86_64"; APPIMAGE_ARCH="x86_64"; RPM_ISA="()(64bit)" ;;
  aarch64 | arm64)
    ARCH="aarch64"; DEB_ARCH="arm64"; RPM_ARCH="aarch64"; APPIMAGE_ARCH="aarch64"; RPM_ISA="()(64bit)" ;;
  armv7 | armv7l | armv7hl | armhf)
    ARCH="armv7"; DEB_ARCH="armhf"; RPM_ARCH="armv7hl"; APPIMAGE_ARCH="armhf"; RPM_ISA="" ;;
  *)
    echo "error: no Linux package exists for ${TARGET_ARCH}." >&2
    exit 1 ;;
esac

OUT_DIR="dist/release"
STAGE_DIR="${OUT_DIR}/stage-${VERSION}-${OS}-${ARCH}"
ARCHIVE="argbfy-${OS}-${ARCH}.tar.gz"

if [ "${SKIP_BUILD:-0}" != "1" ]; then
  if [ -n "${TARGET}" ]; then
    cargo build --locked --release --workspace --target "${TARGET}"
  else
    cargo build --locked --release --workspace
  fi
fi

for bin in argbfy argbfy-gui; do
  if [ ! -x "${BIN_DIR}/${bin}" ]; then
    echo "error: ${BIN_DIR}/${bin} does not exist. Build it first." >&2
    exit 1
  fi
done

# Stop when a program needs a newer glibc than the baseline. The loader ignores weak versions.
check_glibc() {
  local required
  required="$(LC_ALL=C readelf -VW "$1" | grep -v WEAK \
    | sed -nE 's/.*Name: GLIBC_ABI_DT_RELR .*/2.36/p; s/.*Name: GLIBC_([0-9.]+) .*/\1/p' | sort -Vu | tail -n 1)"
  if [ -z "${required}" ]; then
    echo "error: readelf found no glibc version in $1." >&2
    exit 1
  fi
  if [ "$(printf '%s\n' "${required}" "${GLIBC_BASELINE}" | sort -V | tail -n 1)" != "${GLIBC_BASELINE}" ]; then
    echo "error: $1 needs glibc ${required}. The highest permitted version is ${GLIBC_BASELINE}." >&2
    exit 1
  fi
  echo "$1 needs glibc ${required}."
}
check_glibc "${BIN_DIR}/argbfy"
check_glibc "${BIN_DIR}/argbfy-gui"

rm -rf "${STAGE_DIR}"
mkdir -p "${OUT_DIR}" "${STAGE_DIR}"
cp "${BIN_DIR}/argbfy" "${STAGE_DIR}/argbfy"
cp "${BIN_DIR}/argbfy-gui" "${STAGE_DIR}/argbfy-gui"
# The programs contain the DejaVu fonts. The font license must be in each package.
cp README.md LICENSE assets/fonts/LICENSE-DejaVu.txt "${STAGE_DIR}/"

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
# Trigger only the subsystems that the rules use.
UDEV_TRIGGER="udevadm trigger$(sed -nE 's/^SUBSYSTEM=="([^"]+)".*/\1/p' "${UDEV_FILE}" | sort -u \
  | sed 's/^/ --subsystem-match=/' | tr -d '\n')"
if [ "${UDEV_TRIGGER}" = "udevadm trigger" ]; then
  echo "error: ${UDEV_FILE} contains no SUBSYSTEM rule." >&2
  exit 1
fi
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
  {
    cat LICENSE
    printf '\nThe programs contain the DejaVu fonts. This license applies to the fonts:\n\n'
    cat assets/fonts/LICENSE-DejaVu.txt
  } | install -Dm644 /dev/stdin "${DEB_ROOT}/usr/share/doc/argbfy/copyright"
  # The GUI loads the graphics libraries at run time. The CLI and the daemon do not need them.
  cat > "${DEB_ROOT}/DEBIAN/control" <<EOF
Package: argbfy
Version: ${VERSION}
Section: utils
Priority: optional
Architecture: ${DEB_ARCH}
Maintainer: Jahanzaib Durrani <me@jahanzaibdurrani.com>
Homepage: https://github.com/jahkd/ARGBfy
Depends: libc6 (>= ${GLIBC_BASELINE}), libgcc-s1, libudev1
Recommends: libegl1, libgl1, libwayland-client0, libwayland-egl1, libx11-6, libx11-xcb1, libxcb1, libxcursor1, libxi6, libxkbcommon0, libxkbcommon-x11-0
Description: Standalone multi-vendor RGB/ARGB hardware controller
 Control ASUS Aura, Corsair, NZXT, MSI, Gigabyte, Lian Li, Cooler Master,
 Razer, and WLED RGB/ARGB hardware with perceptual luminosity and profiles.
EOF
  cat > "${DEB_ROOT}/DEBIAN/postinst" <<EOF
#!/bin/sh
set -e
if command -v udevadm >/dev/null 2>&1; then
  udevadm control --reload-rules || true
  ${UDEV_TRIGGER} || true
fi
EOF
  cat > "${DEB_ROOT}/DEBIAN/postrm" <<EOF
#!/bin/sh
set -e
if command -v udevadm >/dev/null 2>&1; then
  udevadm control --reload-rules || true
fi
EOF
  chmod 755 "${DEB_ROOT}/DEBIAN/postinst" "${DEB_ROOT}/DEBIAN/postrm"
  # The dpkg-deb of Ubuntu uses zstd by default. Older Debian versions cannot read it.
  dpkg-deb -Zxz --build --root-owner-group "${DEB_ROOT}" "${OUT_DIR}/argbfy_${VERSION}_${DEB_ARCH}.deb"
fi

# 3. RPM package
if command -v rpmbuild >/dev/null 2>&1; then
  RPM_TOP="${PWD}/${STAGE_DIR}/rpmbuild"
  mkdir -p "${RPM_TOP}"/{BUILD,RPMS,SOURCES,SPECS,SRPMS}
  # rpm finds the linked libraries. It cannot find the libraries that the GUI loads at run time.
  # The library names are the same on Fedora and openSUSE. The package names are not.
  RPM_RECOMMENDS=""
  for lib in libEGL.so.1 libGL.so.1 libwayland-client.so.0 libwayland-egl.so.1 libX11.so.6 \
    libX11-xcb.so.1 libxcb.so.1 libXcursor.so.1 libXi.so.6 libxkbcommon.so.0 libxkbcommon-x11.so.0; do
    RPM_RECOMMENDS+="Recommends:     ${lib}${RPM_ISA}"$'\n'
  done
  cat > "${RPM_TOP}/SPECS/argbfy.spec" <<EOF
Name:           argbfy
Version:        ${VERSION}
Release:        1
Summary:        Standalone multi-vendor RGB/ARGB hardware controller
License:        MIT
URL:            https://github.com/jahkd/ARGBfy
AutoProv:       no
${RPM_RECOMMENDS}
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
install -Dm644 ${PWD}/LICENSE %{buildroot}/usr/share/licenses/argbfy/LICENSE
install -Dm644 ${PWD}/assets/fonts/LICENSE-DejaVu.txt %{buildroot}/usr/share/licenses/argbfy/LICENSE-DejaVu.txt

%files
%dir /usr/share/licenses/argbfy
%license /usr/share/licenses/argbfy/LICENSE
%license /usr/share/licenses/argbfy/LICENSE-DejaVu.txt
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
  ${UDEV_TRIGGER} || true
fi

%postun
if command -v udevadm >/dev/null 2>&1; then
  udevadm control --reload-rules || true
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
  install -Dm644 LICENSE "${APPDIR}/usr/share/doc/argbfy/LICENSE"
  install -Dm644 assets/fonts/LICENSE-DejaVu.txt "${APPDIR}/usr/share/doc/argbfy/LICENSE-DejaVu.txt"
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
  ARCH="${APPIMAGE_ARCH}" "${APPIMAGETOOL}" --appimage-extract-and-run \
    ${APPIMAGE_RUNTIME:+--runtime-file "${APPIMAGE_RUNTIME}"} "${APPDIR}" "${APPIMAGE_OUT}"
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
  cat ./*.sha256 | sort -k2 > SHA256SUMS
)

echo "Packaged Linux release artifacts in ${OUT_DIR}:"
ls -lh "${OUT_DIR}"
cat "${OUT_DIR}/SHA256SUMS"
