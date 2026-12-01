# Astro Calendar

A desktop calendar for Linux that shows and edits the events of several Microsoft (work and
personal) and Google accounts in one place: day, week, month and agenda views, invitations,
reminders, and offline work with a local copy of today ± 3 months.

It has two processes:

- `astro-calendar`, the window (GPUI through `gpui-kit`). It reads the local SQLite store and
  ends when its window closes.
- `astro-daemon`, a small background process without an async runtime. It starts at login,
  shows a tray icon, syncs every 15 minutes by default, sends your changes, and shows reminder
  notifications. Only the daemon talks to the network.

The specification, the plan and the task list are in
[`specs/001-ms-google-calendar/`](specs/001-ms-google-calendar/).

## Supported systems

- **Linux** (primary): the reference environment is Arch Linux with KDE Plasma 6, on Wayland or
  X11, with Vulkan 1.3. Refresh tokens live in the Secret Service (KWallet).
- **macOS 12+ and Windows 10 1903+**: the code builds for them, but their CI builds are paused
  until the first release (see plan.md, Deviations). They have no tray in V1.

## Accounts

The OAuth client IDs are compiled into the daemon. Copy `.env.example` to `.env` (git ignores
it) and fill in the values; a variable set in the environment wins over `.env`. A build without
a client ID simply cannot connect that provider. How to register the apps with Microsoft and
Google: [quickstart.md, section 2](specs/001-ms-google-calendar/quickstart.md).

## Building and testing

The tools come from [mise](https://mise.jdx.dev/) (`mise install` reads `mise.toml`: Rust with
rustfmt and clippy, `just`, `cmake`). The GPUI build also needs the system packages listed in
[quickstart.md, section 1](specs/001-ms-google-calendar/quickstart.md), plus `clang` and the
D-Bus headers.

```sh
just build      # debug build of the app and the daemon
just test       # cargo test --workspace
just check      # fmt, clippy with -D warnings, and the tests, as in CI
just release    # release binaries
just run        # start the app; it starts the daemon itself
```

Without installing the system packages, the same commands run in the CI image with podman.
The output goes to `target/podman`, and downloaded crates stay in the `astro-cargo` volume:

```sh
just podman-check    # fmt, clippy and the tests
just podman-test
just podman-build
just podman-release
just podman-shell    # a shell in the image
```

CI (`.github/workflows/ci.yml`) runs fmt, clippy and the tests on every pull request and push
to `main` inside the same image (`.github/ci/Dockerfile`, published to GHCR). Release binaries
are built only when the workflow is started by hand.

## Layout

```text
crates/core     astro-core: model, SQLite store, pending-change queue, IPC protocol
crates/daemon   astro-daemon: sync engine, Microsoft Graph and Google clients, OAuth,
                secrets, reminders, tray, autostart
crates/app      astro-calendar: the window, views and the event dialog
```
