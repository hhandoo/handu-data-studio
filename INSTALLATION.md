# Installation

handuFORGE is published on the repository's GitHub Releases page. Each release has:

| System | File | Notes |
| --- | --- | --- |
| Linux x86-64 | `handu-forge-<version>-linux-x64.deb` | Debian, Ubuntu and derivatives. Needs `libgtk-3-0` and `libsecret-1-0`. |
| Linux x86-64 | `handu-forge-<version>-linux-x64.AppImage` | Other distributions; make it executable and run it. |
| Windows x64 | `handu-forge-<version>-windows-x64-setup.exe` | Installs per user or for all users. |
| macOS (Apple silicon, Intel) | `handu-forge-<version>-macos-<arm64 or x64>.dmg` | macOS 12 or later. |
| All | `SHA256SUMS`, `SHA256SUMS.sig` | Checksums, and their Ed25519 signature when the release was signed. |
| All | `handu-forge-<version>-sbom.cdx.json` | Software bill of materials (CycloneDX). |

Releases with a suffix (`-alpha.N`, `-beta.N`, `-rc.N`) are pre-releases. The app is in alpha: keep backups of projects you care about. See [KNOWN_ISSUES.md](KNOWN_ISSUES.md).

## Check the download

```bash
sha256sum -c SHA256SUMS --ignore-missing
```

The in-app updater checks the signature itself, and refuses an update without a valid one.

## Linux

```bash
sudo apt install ./handu-forge-<version>-linux-x64.deb
```

The app is installed in `/opt/handu-forge`, with `handu-forge` on the path and a menu entry. Next to the app is the background runtime, `lib/hds-runtime`. Settings → Background runtime can register it as a systemd user service, so schedules run while the app is closed. Nothing is registered until you choose to.

With the AppImage:

```bash
chmod +x handu-forge-<version>-linux-x64.AppImage
./handu-forge-<version>-linux-x64.AppImage
```

## Windows

Run the setup program. Windows SmartScreen may warn about an unrecognised publisher while releases are not code-signed. Schedules run only while the app is open: the background runtime is not included on Windows yet.

## macOS

Open the `.dmg` and drag the app to Applications. Until releases are signed and notarised, macOS blocks the first start; open it with right-click → Open. Schedules run only while the app is open: the background runtime is not included on macOS yet.

## Upgrading

Install the new version over the old one, or use Settings → Updates. Your projects, settings, connections and history stay where they are. The app's database is migrated on first start, after a backup is taken.

On Linux, the `.deb` asks running background runtimes to stop first. They let runs in progress finish, for up to 60 seconds. systemd starts the service again 10 seconds later, on the new version. This works for a service registered by this version or a later one. For one registered earlier, click **Remove** and then **Start with the system** under Settings → Background runtime once, or it stays stopped until you next log in.

## Uninstalling

| System | How |
| --- | --- |
| Debian, Ubuntu | `sudo apt remove handu-forge` |
| AppImage | Delete the file |
| Windows | Settings → Apps → handuFORGE → Uninstall |
| macOS | Move the app to the Bin |

New installs keep their data in a folder named `handuFORGE` (under `Handu Corporation`; on Linux `~/.local/share/handuforge`). An install made before the rename keeps using its folder, `handu Data Studio` (`~/.local/share/handudatastudio` on Linux), so nothing is moved (ADR-0057). Settings shows the folder in use.

Uninstalling removes the program only. Your projects, the app's data folder (settings, connections, run history, warehouses) and passwords in the credential vault stay. To remove those too:
1. Delete your projects and the data folder yourself (the folder is shown in Settings).
2. Remove the "handuFORGE" entries from the system's credential vault: service `com.handu.handuforge`, and `com.handu.datastudio` for entries saved before the rename.

If you registered the background runtime as a service on Linux, click **Remove** under Settings → Background runtime first, or run `systemctl --user disable --now hds-runtime.service`.

## Building from source

See [docs/development/building.md](docs/development/building.md).
