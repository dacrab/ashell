# Packaging (rpm, Nix)

This fork does not generate .deb/.rpm installer packages or a shell installer:
there is no cargo-dist configuration (`dist-workspace.toml`, `[profile.dist]`),
no nfpm metadata in `Cargo.toml`, and none of the upstream
release/installer workflows. What exists is Copr (below) and the Nix flake.

## .rpm Packages (Fedora/RHEL) via Copr

`.github/workflows/copr-build.yml` runs on every push to `main` (and manually
via workflow_dispatch). It:

1. builds the release binary in a `fedora:44` container with
   `cargo build --release --locked`,
2. stages the binary and licence into a source tarball and builds
   `.rpm/ashell.spec` into an SRPM,
3. submits the SRPM to the `killcrb/ashell` Copr project restricted to the
   `fedora-44-x86_64` chroot (`copr-cli build --chroot fedora-44-x86_64`),
4. watches the Copr build (`copr-cli watch-build`), so a failed Copr build
   fails the workflow run.

Runtime dependencies are declared as `Requires:` in `.rpm/ashell.spec`:
`libxkbcommon`, `libwayland-client`, `pipewire-libs`, `pulseaudio-libs`,
`systemd-libs`, `dbus`.

Note: the spec's `%install` copies the prebuilt binary staged in the tarball
(`cp -a * %{buildroot}`); Copr does not rebuild from source. Rewriting the
spec to build from source in Copr is a possible follow-up, not done here.

## Nix

The `flake.nix` provides a Nix package:

```bash
# Run directly
nix run github:MalpenZibo/ashell

# Install
nix profile install github:MalpenZibo/ashell
```

## Common Dependencies Across Formats

All packages share these runtime dependencies:

| Dependency | Purpose |
|-----------|---------|
| `libxkbcommon` | Keyboard handling |
| `dbus` | D-Bus daemon |
| `libwayland-client` | Wayland protocol |
| `pipewire-libs` | PipeWire audio |
| `pulseaudio-libs` | PulseAudio compatibility |
