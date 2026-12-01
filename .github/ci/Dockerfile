# CI image for .github/workflows/ci.yml: Rust plus the system packages the build needs, so a CI
# run does not install them each time. Rebuilt by .github/workflows/ci-image.yml.
FROM rust:1-slim-trixie

LABEL org.opencontainers.image.source=https://github.com/NuclleaR/astro-calendar-app
LABEL org.opencontainers.image.description="Astro Calendar CI: Rust and the GPUI build dependencies"

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        build-essential git ca-certificates \
        clang lld cmake pkg-config zstd \
        libfontconfig-dev libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev \
        libx11-xcb-dev libxcb1-dev libvulkan-dev mesa-vulkan-drivers \
        libdbus-1-dev libzstd-dev \
    && rm -rf /var/lib/apt/lists/* \
    && rustup component add rustfmt clippy
