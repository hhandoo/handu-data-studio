# Release checklist

## One-time setup

- [ ] Generate the Ed25519 signing seed on a trusted offline machine: 32 random bytes, base64-encoded (`head -c 32 /dev/urandom | base64`).
- [ ] Store it as the repository secret `HDS_UPDATE_SIGNING_KEY`, or better as a secret of the `release` environment (Settings → Environments), where required reviewers and a `main`-only branch rule can also be set. Keep an offline backup. Never commit it.
- [ ] Derive the public key: `HDS_UPDATE_SIGNING_KEY=… cargo run -p hds-updater --bin hds-sign-manifest -- public-key` and store it as the repository variable `HDS_UPDATE_PUBLIC_KEY`.
- [ ] Set repository variables `HDS_GITHUB_OWNER` and `HDS_GITHUB_REPOSITORY` to the official repository.
- [ ] (Recommended) Protect `main`: require a pull request and the CI checks "Rust" and "App", with branches up to date.

## How releases are cut

On GitHub's hosted runners (ADR-0056, ADR-0060): each release publishes an AppImage, a `.deb`, a Windows x64 installer, a macOS Apple Silicon disk image, the SBOM and `SHA256SUMS`, with a build provenance attestation for each file. The Windows and macOS packages are not signed by a known developer.

There are two long-lived branches:

- **`dev`**: all work lands here (pushes and Dependabot updates). No workflow runs on `dev`: work is tested locally before it is pushed (CONTRIBUTING.md).
- **`main`**: the release branch, and the repository's default branch. It only changes by merging a pull request from `dev`.

The cycle:

1. Run the checks locally, bump the version on `dev` (both files, plus CHANGELOG), push.
2. Open a pull request `dev` → `main`. CI (`.github/workflows/ci.yml`) runs on it: the `rust` job (version, format, clippy, tests, connectors against real servers, MSRV), then the `app` job (Dart checks and tests, licence policy, the end-to-end tests through the release-built engine, the release build of the app and the background runtime, a smoke test of that bundle, which also checks the versions `handu_forge --print-components` lists against the bundle's files). Then the `windows` and `macos` jobs run the Rust tests, build and package the app, and check the installed app. The run keeps the tested files for 30 days. A newer push to the pull request cancels the older run.
3. Merge only when CI has passed. The push to `main` runs `.github/workflows/release.yml`: `prepare` checks the version and finds CI's passed run of the merged pull request (it stops if there is none, and publishes nothing); `package` packages that run's tested bundle without building or testing again, then installs the `.deb` and extracts the AppImage on the runner and smoke tests both; `publish` writes `SHA256SUMS`, signs it when configured, attests provenance, uploads to a draft release, checks the uploaded files, and only then publishes `v<version>` on the merged commit.

Versions with a suffix (`-alpha.N`, `-beta.N`, `-rc.N`) are pre-releases. If the version already has a release, nothing is released. Without the signing key the release is still published, but without `SHA256SUMS.sig`, and the in-app updater will not install it.

If the release stops, `main` holds the merged commit but nothing is public (at most a draft, which the next run replaces). For a passing cause outside the code (a download or GitHub outage), use Re-run failed jobs on the release run. If the cause is in the code, fix it on `dev` and open a new pull request. If CI's bundle has expired (kept 30 days), re-run the pull request's CI run, then start the release by hand (Actions → Release → Run workflow; it runs only for `main`).

All jobs run on GitHub's `ubuntu-24.04`, one after another. The signing tool is compiled in its own `signing-tool` job, with a read-only token and no secrets, so the build scripts of its dependencies never run next to the release token, the OIDC token or the signing key. The publish job restores no cache, compiles nothing and uses the tool only when its SHA-256 matches the one the `signing-tool` job reported.

Pinned downloads (bundled Python, JRE, Spark, appimagetool 1.9.1, the AppImage runtime) are checked against their SHA-256 or SHA-512 by `scripts/package/fetch_pinned.sh`. The AppImage runtime has no versioned releases: when upstream replaces it, packaging fails at the checksum. Review the new runtime, then update the hash in `scripts/package/appimage_tools.sh`.

## Per release

- [ ] CI green on the `dev` → `main` pull request.
- [ ] Version bumped consistently: `Cargo.toml` `[workspace.package] version` and `apps/desktop/pubspec.yaml` `version` (the release workflow fails on mismatch with the tag).
- [ ] `CHANGELOG.md`: move "Unreleased" to the new version with date.
- [ ] `DEVELOPMENT_STATUS.md` updated.
- [ ] `python3 scripts/release/third_party.py check` passes (licence policy, ADR-0046). The release attaches `handu-forge-<ver>-sbom.cdx.json` and puts `THIRD_PARTY_NOTICES.txt`, `LICENSE` and `NOTICE` into every package.
- [ ] Upgrade with a job running: a run in the background runtime finishes before the old runtime stops (`.deb` prerm sends `SIGTERM`, the runtime drains for up to 60 s). User data folders are untouched by install, upgrade and uninstall.
- [ ] Migration tests cover any schema change; upgrade tested from the previous release with real data.
- [ ] Merge the pull request once CI has passed; the release workflow packages CI's tested bundle, then tags and publishes.
- [ ] Release workflow: packages `handu-forge-<ver>-linux-x64.{AppImage,deb}` and the SBOM, smoke tests both packages, generates `SHA256SUMS`, signs `SHA256SUMS.sig` when configured, verifies the signature, attests provenance, publishes the release from a checked draft.
- [ ] Try the AppImage and the `.deb` on a desktop; confirm the in-app updater on the previous version detects and verifies the draft (use a pre-release channel build to test before publishing).
- [ ] Smoke-test the published downloads; if broken, mark the release as a pre-release and fix forward with a new version.

## Key rotation

Ship a release signed with the current key that embeds the new public key; switch the CI secret after that release is widely adopted. Document the rotation in the release notes.
