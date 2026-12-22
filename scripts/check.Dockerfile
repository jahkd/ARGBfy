# Toolchain for `scripts/check.sh --full`. It runs Clippy for one target.
# CodeQL also uses it, because it needs the source of the standard library.
FROM rust:latest
RUN dpkg --add-architecture armhf \
 && apt-get update \
 && apt-get install -y --no-install-recommends \
      mingw-w64 gcc-arm-linux-gnueabihf libc6-dev-armhf-cross pkg-config \
      libudev-dev libxkbcommon-dev libwayland-dev \
      libudev-dev:armhf libx11-dev:armhf libxkbcommon-dev:armhf libwayland-dev:armhf \
 && rm -rf /var/lib/apt/lists/* \
 && rustup component add clippy rust-src \
 && rustup target add x86_64-pc-windows-gnu i686-pc-windows-gnu armv7-unknown-linux-gnueabihf
ENV CARGO_TARGET_DIR=/target \
    CARGO_TARGET_ARMV7_UNKNOWN_LINUX_GNUEABIHF_LINKER=arm-linux-gnueabihf-gcc \
    CC_armv7_unknown_linux_gnueabihf=arm-linux-gnueabihf-gcc
WORKDIR /src
# The source mount is read-only. Build from a copy of it.
ENTRYPOINT ["sh", "-ec", "mkdir /work && tar -C /src --exclude=./target --exclude=./dist --exclude=./.git -cf - . | tar -C /work -xf - && cd /work && if [ \"$0\" = armv7-unknown-linux-gnueabihf ]; then export PKG_CONFIG_ALLOW_CROSS=1 PKG_CONFIG_LIBDIR=/usr/lib/arm-linux-gnueabihf/pkgconfig:/usr/share/pkgconfig PKG_CONFIG_SYSROOT_DIR=/; fi && cargo clippy --locked --workspace --all-targets --target \"$0\" -- -D warnings"]
