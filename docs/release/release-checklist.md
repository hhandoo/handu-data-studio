# Release checklist

## One-time setup

- [ ] Generate the Ed25519 signing seed on a trusted offline machine: 32 random bytes, base64-encoded (`head -c 32 /dev/urandom | base64`).
- [ ] Store it as the repository secret `HDS_UPDATE_SIGNING_KEY`. Keep an offline backup. Never commit it.
- [ ] Derive the public key: `HDS_UPDATE_SIGNING_KEY=… cargo run -p hds-updater --bin hds-sign-manifest -- public-key` and store it as the repository variable `HDS_UPDATE_PUBLIC_KEY`.
- [ ] Set repository variables `HDS_GITHUB_OWNER` and `HDS_GITHUB_REPOSITORY` to the official repository.
- [ ] (Recommended) Configure OS code signing: Windows Authenticode certificate, Apple Developer ID + notarization credentials.

## Per release

- [ ] All CI checks green on `main`.
- [ ] Version bumped consistently: `Cargo.toml` `[workspace.package] version` and `apps/desktop/pubspec.yaml` `version` (the release workflow fails on mismatch with the tag).
- [ ] `CHANGELOG.md`: move "Unreleased" to the new version with date.
- [ ] `DEVELOPMENT_STATUS.md` updated.
- [ ] Migration tests cover any schema change; upgrade tested from the previous release with real data.
- [ ] Tag `vX.Y.Z` (or `vX.Y.Z-rc.N` for pre-releases) and push the tag.
- [ ] Release workflow: builds, names artifacts `handu-data-studio-<ver>-<os>-<arch>[-setup].<ext>`, generates `SHA256SUMS`, signs `SHA256SUMS.sig`, verifies the signature, creates a **draft** release.
- [ ] Smoke-test downloads on each platform; confirm the in-app updater on the previous version detects and verifies the draft (use a pre-release channel build to test before publishing).
- [ ] Publish the release notes and un-draft.

## Key rotation

Ship a release signed with the current key that embeds the new public key; switch the CI secret after that release is widely adopted. Document the rotation in the release notes.
