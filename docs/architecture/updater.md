# Updater

The updater (`crates/updater`) discovers releases on the official GitHub repository, verifies downloads cryptographically, and hands verified packages to the platform's installer. It never installs without explicit user approval and never forces an update.

## Configuration (build time)

| Env var at build | Placeholder | Purpose |
| --- | --- | --- |
| `HDS_GITHUB_OWNER` | `GITHUB_OWNER` | repository owner |
| `HDS_GITHUB_REPOSITORY` | `GITHUB_REPOSITORY` | repository name |
| `HDS_GITHUB_API_BASE` | `https://api.github.com` | `GITHUB_RELEASES_API` base |
| `HDS_UPDATE_PUBLIC_KEY` | — | base64 Ed25519 public key (32 bytes) |

`GITHUB_RELEASES_API` = `{api}/repos/{owner}/{repo}/releases?per_page=30`; `GITHUB_RELEASES_PAGE` = `https://github.com/{owner}/{repo}/releases`. With placeholders still in place the updater reports **Not configured** and performs no request. Without a public key, checks work but **Download Update is disabled**, because nothing could be verified.

## Release contract

Every release attaches:

- Platform artifacts named `handu-forge-<version>-<os>-<arch>[-setup].<ext>`
  (`windows-x64-setup.exe`, `windows-x64.msix`, `macos-arm64.dmg`, `macos-x64.dmg`, `linux-x64.AppImage`, `linux-x64.deb`, `linux-x64.rpm`, `android-arm64.apk`, …).
- `SHA256SUMS` — coreutils format (`<hex>  <file name>`), one line per artifact, no paths.
- `SHA256SUMS.sig` — base64 Ed25519 signature over the exact bytes of `SHA256SUMS`, produced in CI by `hds-sign-manifest sign` with the `HDS_UPDATE_SIGNING_KEY` secret.

## Check

1. `NetworkPolicy::check(UpdateCheck)`.
2. GET the releases API (HTTPS only, `User-Agent: handu-forge-updater/<version>`, OS proxy settings, rustls + platform verifier).
3. Skip drafts and tags that aren't semver (`v1.2.3`, `v1.3.0-rc.1`).
4. Channel filter: Stable ignores pre-releases; Pre-release accepts both.
5. Newest version strictly greater than the installed version (semver ordering).
6. Must include an artifact for this OS/arch/package kind **with the same version** plus `SHA256SUMS` and `.sig`; otherwise **NoCompatibleArtifact** (the user can still open the release page).
7. Skipped versions and "remind me later" suppress the notification but not manual checks.

Automatic checks run asynchronously after startup (never blocking it) when enabled and due (default every 24 h).

## Download and verification

1. `NetworkPolicy::check(UpdateDownload)`; refuse without a public key.
2. URLs must be HTTPS on GitHub hosts.
3. Download `SHA256SUMS` and `.sig`, **verify the signature** (`verify_strict`), parse the manifest, find the artifact's expected hash.
4. Stream the artifact to `<cache>/updates/<name>.part`, hashing as it arrives; enforce the API-reported size; support cancellation.
5. Compare SHA-256; on any mismatch delete the partial file and report. Only then rename to the final name.
6. The result is a `VerifiedArtifact`, a type that can only be constructed by this function. Installation takes a `VerifiedArtifact` and **re-hashes the file immediately before executing** to close the time-of-check/time-of-use gap.

## Installation per platform

| Package | Action |
| --- | --- |
| Windows `-setup.exe` | Launch the installer (not code-signed yet, ADR-0060); the app exits so files can be replaced. |
| Windows `.msix` | Open with the system App Installer (no release has made one). |
| macOS `.dmg` | Open the disk image; the user drags the app (not notarised yet, so Gatekeeper asks, ADR-0060). |
| Linux AppImage | Replace the running AppImage atomically, keeping `<name>.previous` for rollback; restart. |
| Linux `.deb`/`.rpm` | Show the exact command (`sudo apt install ./file.deb` / `sudo dnf install ./file.rpm`); no privilege escalation by the app. |
| Android `.apk` | Hand the verified APK to the system package installer, which asks the user to confirm. |
| iOS | No binary installation; link to the App Store / TestFlight release page. |

The updater never deletes user data and never installs silently.
