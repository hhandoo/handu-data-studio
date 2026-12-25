# Known issues

What does not work yet, or works with limits, in the current version (0.2.1). The details are in:
- [DEVELOPMENT_STATUS.md](DEVELOPMENT_STATUS.md): what is built;
- [ISSUE_REGISTER.md](ISSUE_REGISTER.md): defects and their fixes;
- [TEST_REPORT.md](TEST_REPORT.md): what was verified, and how.

## Platforms

- **Windows and macOS have had little use by hand.** CI runs the engine's tests there, installs or opens the app and checks that it keeps running (0.2.1). The end-to-end tests of the interface run on Linux only.
- **macOS: Apple Silicon only.** There is no Intel version.
- **Windows: one opener per DuckDB file.** A DuckDB file that is open in a connection cannot be opened by a scheduled pipeline at the same time (HDS-145).
- **Background runtime: Linux only.** On Windows and macOS schedules run only while the app is open (no service, named-pipe or launchd adapter yet), and the packages do not include `hds-runtime`.
- **Window frame:** on Linux the desktop draws the window's title bar and buttons (ADR-0057). That was checked in tests and under Xvfb, not yet on a KDE Plasma or GNOME desktop. The app-drawn frame on Windows and macOS (ADR-0033) has not been checked by hand there.
- **AppImage icon:** an AppImage started straight from a download has no installed desktop entry, so some desktops show a generic window icon. Integrate it with the desktop (for example with AppImageLauncher or Gear Lever), or use the `.deb`.
- **Login triggers** read systemd-logind, so they work only on Linux with systemd.
- **Kernel memory and processor limits** apply on Linux only.
- **Releases are not code-signed.** Windows SmartScreen and macOS Gatekeeper warn on first start (see INSTALLATION.md). No update signing key is set yet either, so the in-app updater does not offer new versions: install them by hand.

## Renamed to handuFORGE (ADR-0055)

- **0.1.0-alpha.4 and older do not offer 0.2.0-alpha.1 as an update**: release files are now named `handu-forge-…`. Download 0.2.0-alpha.1 once from the Releases page; it upgrades in place and keeps your data.
- **Installs from before the rename keep their data folder's old name**, `handu Data Studio`, so upgrades keep their settings, connections and passwords. New installs use `handuFORGE` (ADR-0057).
- **Projects created by this version do not open in 0.2.0-alpha.1 or older**: their format tag is now `handuforge-project`. Projects created earlier keep their tag and open in both.
- **The new icons were not seen on Windows, macOS or phones.** They are generated from the owner's icon package (largest image 512 px) by `scripts/brand/make_icons.py`; the 1024 px macOS and iOS icons are upscaled from it.

## Not built yet

- **Python is bundled on Linux only.** Linux packages carry Python 3.12 with ipykernel, pandas and pyarrow. On Windows and macOS, notebooks and Python activities need a Python 3 with `ipykernel` that you choose under Notebooks → Python. `uv` is not bundled; environments use `venv` and `pip`, offline. The bundled Python needs glibc 2.34 or later (for example Ubuntu 22.04, Debian 12, Fedora 35).
- **Spark** (ADR-0053) is bundled only in the Linux packages. It does not run in offline mode, or while Python is cut off from the network, because Spark's parts talk over this computer's network ports. It needs a kernel memory limit of at least 2,048 MiB, or none. A session takes about 8 seconds to start. There is no Spark web UI or job monitor. pyspark warns that pandas 3 is not yet fully supported. Data Preparation has no Spark steps.
- **Source control:** **Sign In with GitHub** appears only in builds made with a GitHub OAuth client id; current builds have none, so paste a token instead. It has not been tried against github.com itself. No SSH remotes, LFS, submodules or rebase.
- **Data quality:** custom Python rules check warehouse tables only, and read the whole table into memory.
- **Network isolation of Python workers (D14):** on Linux 6.7 or later, offline mode (or **Block network access for Python**) cuts kernels and the programs they start off from the network. Unix sockets stay open. On Windows, macOS and older Linux such kernels are refused, so offline mode stops notebooks and Python activities there. Otherwise Python code runs with your account's network access.
- **Data Preparation:** no Python or Spark steps (Spark runs in notebooks and Spark activities). Previews show the first rows, not a sample.
- **Data Explorer:** no Avro, ORC, Arrow IPC, PDF or ZIP files.
- **Connections:** no SSH tunnels, proxies, data editing or import.
- **Installers:** no repair option. Clean-machine install, upgrade and uninstall tests have not been run on any system.

## Limits and behaviour to know

- **Run history is never pruned.** Each pipeline run adds about 5.5 KB to `runtime.sqlite` in the data folder (PERFORMANCE_REPORT.md). That is about 190 MB a year for a trigger every 15 minutes. No retention setting exists yet.
- **Restart after an upgrade (Linux):** a background runtime service registered before this version is not started again after a `.deb` upgrade until you next log in. Clicking **Remove** and then **Start with the system** under Settings → Background runtime once registers it in the form that restarts.
- **Large CSV files:** CSV is read again for each page, sort or search, so a search across 10 million rows takes about 1.6 s. Parquet is much faster (PERFORMANCE_REPORT.md).
- **SQL-condition triggers** check at most once a minute, and only keep a hash of the value they saw.
- **File-arrival triggers** scan the folder every 5 seconds; they do not use OS file notifications.
- **Schedules pinned to a Git commit** read their recipes, notebooks and scripts from the project folder. They refuse to run while those files differ from the commit, so check the commit out (or discard the edits) before the run. A checkout that converts line endings (`core.autocrlf`) makes a recipe differ from the commit; save the schedule again after such a checkout.
- **Accessibility:** contrast, labels and target sizes are checked automatically on every workspace in both themes. Screen readers (NVDA, VoiceOver, Orca) have not been tried with the app.
- **The Messages panel** keeps notices for the current session only.

## Reporting a problem

Open an issue on the repository. Do not include passwords, tokens, connection settings or data you may not share. Logs are in the app's log folder (shown in Settings) and contain none of these.
