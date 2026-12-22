# ADR-0057: The desktop's own window frame on Linux, one application id, and the last old identifiers renamed

- **Status:** Accepted
- **Date:** 2026-12-22
- **Supersedes:** the Linux part of [ADR-0033](0033-app-drawn-window-frame.md). Revises the "kept names" of [ADR-0055](0055-rename-to-handuforge.md).

## Context

The owner ran 0.2.0-alpha.1 from the `.deb` on KDE Plasma and saw two title bars: KWin's, with its minimize, maximize and close buttons, and under it the app's own title bar with a second set. The window's icon in the title bar and task manager was KDE's generic Wayland "W", not the product's logo.

Two causes, both in our code:

1. **Two title bars.** ADR-0033 hid the system title bar with `window_manager` (through `nativeapi`, which calls `gtk_window_set_decorated(FALSE)` on Linux), then drew the app's own buttons whenever that call reported success. The app never learns whether the window manager honoured the request, and on Wayland it cannot. KWin kept its server-side decorations, so both title bars showed. ADR-0033's verification was X11 under Xvfb with no window manager (`_MOTIF_WM_HINTS` set), which does not show this.
2. **The generic icon.** The GTK application id, which is also the Wayland `app_id` and the X11 `WM_CLASS` (the runner sets the program name to it), was still `com.handu.datastudio`. The installed desktop entry was `handu-forge.desktop`, with `StartupWMClass=handu_forge`. KDE and GNOME match a window to its entry by these names, so no entry matched and no icon was found.

The owner also asked that no old product identifier be left in newly generated files, packages or metadata, where that can be done without losing data.

## Decision

### Window frame

1. **One rule decides who draws the frame**, `framePolicy()` in `lib/src/shell/window_frame.dart`:
   - **Linux: always the system.** The app does not call `window_manager` on Linux at all. It draws no window buttons, no drag area and no resize handles. KWin, Mutter and other window managers draw one title bar, on Wayland and X11 alike, with the desktop's own move, resize, snap, window menu and theme. Tiling window managers that draw no title bar keep working as they expect.
   - **Windows and macOS:** unchanged from ADR-0033 (the app draws its frame; `HDS_SYSTEM_FRAME=1` keeps the system's).
   - **Mobile and other systems:** no frame.
2. The app's top bar (product mark, version, menus, command search, project and network chips) stays on every platform. Under a native title bar it is a menu and command bar, not a second title bar: it carries no window buttons and does not move the window.
3. The GTK runner asks the window manager for a minimum size of 800×560 (`gtk_window_set_geometry_hints`), which `window_manager` used to set.

### Application id

4. **`com.handu.handuforge`** is the one application id: the GTK application id and Wayland `app_id`, the X11 `WM_CLASS`, the desktop entry's file name (`com.handu.handuforge.desktop`, with `StartupWMClass=com.handu.handuforge`), the hicolor icon name, the macOS and iOS bundle id and the Android application id and namespace. `hds_core::APP_ID` holds it, and `LEGACY_APP_ID` the old one.
5. The packages install the entry and the owner's icon in every hicolor size from 16 to 512 px (`scripts/package/linux.sh`). Icons are generated from the owner's package in `branding/handuforge/` by `scripts/brand/make_icons.py`.

### The remaining old identifiers

Each one is renamed for new data and read in its old form, so an upgrade loses nothing:

| Identifier | New | Old | How old data is kept |
| --- | --- | --- | --- |
| Vault service name | `com.handu.handuforge` | `com.handu.datastudio` | `RenamedStore`: writes go to the new name. A secret found only under the old name is returned and copied forward. The old entry is removed when it is superseded (written again or deleted), never while it is the only copy. |
| Data folder | `handuFORGE` | `handu Data Studio` | An install with data under the old folder, and nothing under the new one, keeps using the old folder. Nothing is moved or copied. The app and the background runtime run the same rule. |
| Project, catalogue, glossary and quality format tags | `handuforge-project`, `handuforge-catalog`, `handuforge-glossary`, `handuforge-quality` | `handu-data-studio-…` | Both are read. New files get the new tag. A file keeps the tag it was read with when saved, so a project shared through Git still opens in versions released before the rename. |
| Log file stem | `handuforge.<date>.log` | `handu-data-studio.<date>.log` | Old log files are no longer pruned by rotation. They are left in place; the user can delete them. |
| Dart package | `handu_forge` | `handu_data_studio` | Not user data. The generated bindings were regenerated. |

Kept on purpose, because they are how old installs are found: the Windows installer's clean-up of `handu_data_studio.exe` and the old shortcuts, the `.deb`'s `Replaces/Conflicts/Provides: handu-data-studio` and its `/opt/handu-data-studio` link, the updater's `LEGACY_ARTIFACT_PREFIX`, and the background runtime's `LEGACY_MARKER`.

## Consequences

- On Linux the window has exactly one title bar and one set of window buttons, the desktop's. The app no longer builds or calls the `window_manager` window code on Linux at run time, though the plugin is still linked.
- The desktop entry, Wayland `app_id` and `WM_CLASS` agree, so KDE Plasma and GNOME show the product icon in the title bar, task manager and Alt+Tab. This holds for the `.deb`, and for an AppImage once it is integrated with the desktop (for example by AppImageLauncher or Gear Lever). An AppImage run straight from a download has no installed entry; that is how AppImages work.
- Existing installs keep their data folder name (`handu Data Studio`) until a future, explicit, backup-first migration moves it.
- Projects created by this version cannot be opened by 0.2.0-alpha.1 or older (unknown format tag). Projects created earlier keep opening in both.
- Android's application id changed. No Android build has been released, so nothing is orphaned.

## Verification

- `test/window_frame_test.dart`: the frame rule for Linux (Wayland and X11), Windows, macOS and mobile, and that with the system frame the workbench draws no window buttons or drag area.
- `hds_credentials` unit tests: an old entry is read and copied forward, a new entry wins, deletion removes both, and a failed copy or write never removes the only copy.
- `hds_core::paths` unit tests: a new install uses the new folder, an upgrade keeps the old one, and the new folder wins once it exists.
- `hds_project::manifest` unit tests: new projects get the new tag, old projects open and keep theirs, other tags are refused.
- **Not verified here:** this container has no KDE Plasma or GNOME session. The behaviour rests on GTK's default decorations, which every Linux desktop already applies to undecorated-by-default GTK windows. The owner's KDE machine is the confirmation still outstanding.
