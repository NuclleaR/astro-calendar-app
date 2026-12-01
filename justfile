# Astro Calendar tasks. The OAuth client IDs come from .env (see .env.example).

# List the recipes.
default:
    @just --list

# Build the app and the daemon.
build:
    cargo build --workspace

# Build release binaries.
release:
    cargo build --workspace --release

# Run all tests.
test:
    cargo test --workspace

# Format the code.
fmt:
    cargo fmt --all

# Formatting, clippy and tests, as in CI.
check:
    cargo fmt --all --check
    cargo clippy --workspace --all-targets -- -D warnings
    cargo test --workspace

# Start the app; it starts the daemon itself when it is not running.
run: build
    target/debug/astro-calendar

# Start only the daemon.
daemon: build
    target/debug/astro-daemon

# --- The same commands inside the CI image (podman), no system packages needed. ---
# Output goes to target/podman so it does not mix with a host build; downloaded crates are kept
# in the astro-cargo volume between runs.

podman_run := "podman run --rm --init -v \"$PWD\":/src:Z -w /src -v astro-cargo:/usr/local/cargo/registry -e CARGO_TARGET_DIR=/src/target/podman astro-ci"

# Build the CI image locally from .github/ci/Dockerfile (fast when nothing changed).
podman-image:
    podman build -t astro-ci .github/ci

# Build the app and the daemon in the CI image.
podman-build: podman-image
    {{podman_run}} cargo build --workspace

# Build release binaries in the CI image (target/podman/release).
podman-release: podman-image
    {{podman_run}} cargo build --workspace --release

# Run all tests in the CI image.
podman-test: podman-image
    {{podman_run}} cargo test --workspace

# Formatting, clippy and tests in the CI image, as in CI.
podman-check: podman-image
    {{podman_run}} sh -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace'

# Open a shell in the CI image.
podman-shell: podman-image
    {{replace(podman_run, 'podman run', 'podman run -it')}} bash
