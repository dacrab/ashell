# Release Process

This fork has no automated GitHub Release pipeline: there is no cargo-dist
configuration (`dist-workspace.toml`, `[profile.dist]` in `Cargo.toml`), and
none of the upstream release workflows (`release.yml`, `pre-release.yml`,
`generate-installers.yml`, `release-drafter.yml`, `update-arch-package.yml`,
`remove-manifest-assets.yml`) exist in `.github/workflows/`.

What runs instead, on every push to `main`:

- **Copr**: `copr-build.yml` builds the release binary, submits an SRPM to
  `killcrb/ashell` for the `fedora-44-x86_64` chroot only, and fails the run
  if the Copr build fails. See [Packaging](packaging.md).
- **GitHub Pages**: `gh-pages-deploy.yml` deploys the website, this developer
  guide, and the experimental site together on push to `main`.

Releases are cut manually by bumping `version` in `Cargo.toml` (and
`Cargo.lock`). The `--version` flag shows `ashell <version> (<git-hash>)`,
from the `GIT_HASH` embedded by `build.rs`.
