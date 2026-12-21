# Release checklist

## One-time setup

- [ ] Generate the Ed25519 signing seed on a trusted offline machine: 32 random bytes, base64-encoded (`head -c 32 /dev/urandom | base64`).
- [ ] Store it as the repository secret `HDS_UPDATE_SIGNING_KEY`, or better as a secret of the `release` environment (Settings → Environments), where required reviewers and a `main`-only branch rule can also be set. Keep an offline backup. Never commit it.
- [ ] Derive the public key: `HDS_UPDATE_SIGNING_KEY=… cargo run -p hds-updater --bin hds-sign-manifest -- public-key` and store it as the repository variable `HDS_UPDATE_PUBLIC_KEY`.
- [ ] Set repository variables `HDS_GITHUB_OWNER` and `HDS_GITHUB_REPOSITORY` to the official repository.
- [ ] (Recommended) Configure OS code signing: Windows Authenticode certificate, Apple Developer ID + notarization credentials.

## How releases are cut

There are two long-lived branches:

- **`dev`**: all work lands here (pushes and Dependabot updates). No workflow runs on `dev`: work is tested locally before it is pushed (CONTRIBUTING.md). CI (`.github/workflows/ci.yml`) can be started by hand from the Actions tab (CI → Run workflow) when a check on Windows or macOS is wanted before a release.
- **`main`**: the release branch, and the repository's default branch. It only changes by merging a pull request from `dev`. The pull request does not run CI; the release run checks the merged commit.

GitHub Actions jobs run one at a time, never in parallel: each job waits for the previous one, matrix entries (operating systems) run one after another, only one CI run and one release run are active at once, and a failure stops the jobs after it. This is slower end to end than running jobs side by side. CI runs automatically only inside the release run, once per release. If it fails there, `main` holds the merged commit but nothing is published: fix on `dev`, open a new pull request and merge again.

Every push to `main` runs `.github/workflows/release.yml`. When the version in `Cargo.toml` / `pubspec.yaml` has no GitHub Release yet, it first runs the whole CI workflow, then builds the Linux, Windows, macOS arm64 and macOS x64 packages one after another, and publishes release `v<version>` on the merged commit. Versions with a suffix (`-alpha.N`, `-beta.N`, `-rc.N`) are pre-releases. If the version is unchanged, nothing is released. Without the signing key the release is still published, but without `SHA256SUMS.sig`, and the in-app updater will not install it.

The release workflow runs only for `main`, also when started by hand. The Linux job uses appimagetool 1.9.1 and the AppImage runtime pinned by SHA-256 in `release.yml`. The runtime has no versioned releases: when upstream replaces it, the Linux build fails at the checksum. Review the new runtime, then update the hash.

To release: run the checks locally, bump the version on `dev` (both files, plus CHANGELOG), push, open a pull request `dev` → `main`, and merge it.

## Per release

- [ ] All CI checks green on `main`.
- [ ] Version bumped consistently: `Cargo.toml` `[workspace.package] version` and `apps/desktop/pubspec.yaml` `version` (the release workflow fails on mismatch with the tag).
- [ ] `CHANGELOG.md`: move "Unreleased" to the new version with date.
- [ ] `DEVELOPMENT_STATUS.md` updated.
- [ ] `python3 scripts/release/third_party.py check` passes (licence policy, ADR-0046). The release attaches `handu-data-studio-<ver>-sbom.cdx.json` and puts `THIRD_PARTY_NOTICES.txt`, `LICENSE` and `NOTICE` into every package.
- [ ] Upgrade with a job running: a run in the background runtime finishes before the old runtime stops (`.deb` prerm sends `SIGTERM`, the runtime drains for up to 60 s). User data folders are untouched by install, upgrade and uninstall.
- [ ] Migration tests cover any schema change; upgrade tested from the previous release with real data.
- [ ] Open a pull request `dev` → `main` and merge it; the release workflow runs CI, then tags and publishes.
- [ ] Release workflow: builds, names artifacts `handu-data-studio-<ver>-<os>-<arch>[-setup].<ext>`, generates `SHA256SUMS`, signs `SHA256SUMS.sig` when configured, verifies the signature, publishes the release.
- [ ] Smoke-test downloads on each platform; confirm the in-app updater on the previous version detects and verifies the draft (use a pre-release channel build to test before publishing).
- [ ] Smoke-test the published downloads; if broken, mark the release as a pre-release and fix forward with a new version.

## Key rotation

Ship a release signed with the current key that embeds the new public key; switch the CI secret after that release is widely adopted. Document the rotation in the release notes.
