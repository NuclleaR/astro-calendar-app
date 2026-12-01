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
