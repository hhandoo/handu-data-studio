# Release checklist

## One-time setup

- [ ] Generate the Ed25519 signing seed on a trusted offline machine: 32 random bytes, base64-encoded (`head -c 32 /dev/urandom | base64`).
- [ ] Store it as the repository secret `HDS_UPDATE_SIGNING_KEY`. Keep an offline backup. Never commit it.
- [ ] Derive the public key: `HDS_UPDATE_SIGNING_KEY=… cargo run -p hds-updater --bin hds-sign-manifest -- public-key` and store it as the repository variable `HDS_UPDATE_PUBLIC_KEY`.
- [ ] Set repository variables `HDS_GITHUB_OWNER` and `HDS_GITHUB_REPOSITORY` to the official repository.
- [ ] (Recommended) Configure OS code signing: Windows Authenticode certificate, Apple Developer ID + notarization credentials.

## How releases are cut

`main` is the release branch. Every push to `main` runs `.github/workflows/release.yml`: when the version in `Cargo.toml` / `pubspec.yaml` has no GitHub Release yet, it builds Linux, Windows and macOS packages and publishes release `v<version>` on that commit. Versions with a suffix (`-alpha.N`, `-beta.N`, `-rc.N`) are pre-releases. If the version is unchanged, nothing is released. Without the signing key the release is still published, but without `SHA256SUMS.sig`, and the in-app updater will not install it.

## Per release

- [ ] All CI checks green on `main`.
- [ ] Version bumped consistently: `Cargo.toml` `[workspace.package] version` and `apps/desktop/pubspec.yaml` `version` (the release workflow fails on mismatch with the tag).
- [ ] `CHANGELOG.md`: move "Unreleased" to the new version with date.
- [ ] `DEVELOPMENT_STATUS.md` updated.
- [ ] Migration tests cover any schema change; upgrade tested from the previous release with real data.
- [ ] Merge to `main` (or push tag `vX.Y.Z`); the workflow tags and publishes.
- [ ] Release workflow: builds, names artifacts `handu-data-studio-<ver>-<os>-<arch>[-setup].<ext>`, generates `SHA256SUMS`, signs `SHA256SUMS.sig` when configured, verifies the signature, publishes the release.
- [ ] Smoke-test downloads on each platform; confirm the in-app updater on the previous version detects and verifies the draft (use a pre-release channel build to test before publishing).
- [ ] Smoke-test the published downloads; if broken, mark the release as a pre-release and fix forward with a new version.

## Key rotation

Ship a release signed with the current key that embeds the new public key; switch the CI secret after that release is widely adopted. Document the rotation in the release notes.
