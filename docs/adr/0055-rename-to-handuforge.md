# ADR-0055: The product is renamed handuFORGE

- Status: Accepted. The kept identifiers (data folder, vault id, format tags, log stem) are revised by [ADR-0057](0057-native-linux-frame-and-application-id.md).
- Date: 2026-12-21

## Context

The product was called "handu Data Studio". The owner renamed it **handuFORGE** and gave it a logo (a shield with an eagle and a snake, delivered as a favicon package with PNGs at 16 to 512 px and an `.ico`). The repository is to be renamed `handu-forge` too.

A rename touches two kinds of names. Some are only shown to people: window titles, the About box, installer names, messages, the desktop entry. Others are keys under which an existing install keeps data: the per-user data folder, the credential-vault service, file-format tags inside project files, the marker in background-runtime unit files. Changing a key would make an upgraded app lose its settings, saved connections and passwords, or stop reading projects. Rule 3 forbids that.

## Decision

**Shown names change** to handuFORGE:
- the app (`APP_NAME`), window titles, the macOS menu, the About box, messages;
- the native runners: Windows `ProductName` and `FileDescription`, the macOS `PRODUCT_NAME`, the GTK title, and the Android and iOS labels;
- packaging: the desktop entry, the Inno Setup `AppName` and shortcuts, the `.dmg` volume and the SBOM;
- the release title.

**The binary and release files change** to `handu_forge` and `handu-forge-<version>-<os>-<arch>[-setup].<ext>`. The `.deb` package is `handu-forge`, with `Replaces`, `Conflicts` and `Provides: handu-data-studio`, so an install upgrades in place. The updater still reads release files named `handu-data-studio-…` (`LEGACY_ARTIFACT_PREFIX`), but writes and looks for the new names first.

**Keys stay as they were:**

| Key | Value kept | Why |
| --- | --- | --- |
| Data folder (`DATA_FOLDER_NAME`) | `handu Data Studio` (under the company folder) | settings, recent projects, logs and the encrypted credential file live there |
| `APP_ID` | `com.handu.datastudio` | OS vault service name for saved passwords; Linux application id; macOS bundle id |
| File-format tags | `handu-data-studio-project`, `-catalog`, `-glossary`, `-quality` | written into users' project files; older builds check them |
| Log file stem | `handu-data-studio` | log rotation finds earlier logs |
| Dart package and Android id | `handu_data_studio`, `com.handu.handu_data_studio` | internal; renaming them changes every import and the generated bridge |

Old installs are handled where they leave traces:
- The systemd marker is now `# Written by handuFORGE`. Units with the old marker are still recognised as the app's own (`LEGACY_MARKER`) and are rewritten.
- The `.deb` keeps `/opt/handu-data-studio` as a link to `/opt/handu-forge`, so a unit written before the rename still finds `hds-runtime`.
- The Windows installer keeps its `AppId`, so an upgrade goes into the same folder. It deletes only `handu_data_studio.exe` and the old shortcuts (`[InstallDelete]`).

**The logo** comes from the owner's 512 px PNG:
- resized (Lanczos) into the Windows `.ico` (16 to 256 px), the macOS and iOS icon sets, the Android mipmaps, and the Linux 256 and 512 px icons;
- iOS icons are flattened on white, since the App Store refuses transparency; the 1024 px icons are upscaled from 512;
- in the app, from `assets/brand/` at 64, 128 and 512 px.

**In the app:**
- The title bar's left side shows the logo, "handu" and a gold "FORGE", and the running version (`VersionBadge`).
- A splash screen shows while the engine really starts: logo, wordmark, tagline, a spinner with "Starting…", and the version. It fades into the workbench as soon as start-up finishes and is never held longer for show.
- One spinner (`HdsSpinner`), one activity bar (`HdsActivityBar`) and one loading view (`HdsLoadingView`) in the design system replace the plain Material indicators everywhere.

## Consequences

- Earlier versions (0.1.0-alpha.4 and before) look for `handu-data-studio-…` files and do not see 0.2.0-alpha.1 or later as an update. Users of those versions install 0.2.0-alpha.1 once by hand; it upgrades in place and keeps all data.
- After the repository rename, GitHub redirects the old API and download URLs. Builds made before the rename keep working through that redirect, as long as no new repository takes the old name.
- The data folder's name no longer matches the product's name. This is deliberate, and is documented in INSTALLATION.md.
- The Windows and macOS icons and installers are built only by the release workflow; they were not seen on those systems before release.
