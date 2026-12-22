# ADR-0033: An app-drawn window frame on Windows, Linux and macOS

- **Status:** Accepted. The Linux part is superseded by [ADR-0057](0057-native-linux-frame-and-application-id.md): Linux keeps the desktop's own frame.
- **Date:** 2026-12-20

## Context

The desktop app opened in the operating system's own window frame: a system title bar with the system's minimize, maximize and close buttons above the app's own title bar (product mark, menus, command search, project and network chips). On Windows that meant two title bars stacked, and system buttons that do not match the app's look. The request was for the app to draw its whole window, with no system title bar or buttons, and to behave the same on Linux and macOS.

What must keep working without the system frame:
- moving the window by its title bar, and maximizing or restoring it with a double click;
- resizing from the edges where the system no longer draws a resizable border;
- minimize, maximize or restore, and close;
- closing through the app's exit handler, which stops running schedules first (ADR-0021);
- a window manager that cannot move or resize an undecorated window must not leave the person stuck.

Constraints:
- **No network.** The library must not download anything at build or run time.
- **Never claim unverified support.** This container runs Linux only, so Windows and macOS can be built for but not run here.
- **Tests** run in a Dart VM with no native window, so the frame must be replaceable.

## Decision

1. **`window_manager` 0.7.2** (MIT) hides the system title bar, through `nativeapi` 0.6.3 (MIT). Its C++ core (`cnativeapi`) is compiled from source by a Dart build hook using the local C/C++ toolchain; nothing is downloaded. The library's earlier `windowManager` API is used: it is a deprecated bridge in 0.7, chosen because it finds the Flutter window while it is still hidden on Windows, so the system title bar is removed before the first frame and never flashes. The `^0.7.2` constraint keeps the bridge until it is replaced on purpose.
2. **`WindowFrame`** (`lib/src/shell/window_frame.dart`) is the app's view of its window: which buttons to draw (`none`, `trailing` or `leading`), whether the window is maximized, focused or full screen, and `minimize`, `toggleMaximize`, `close`, `startDragging` and `frame`. Widgets depend only on it, through `AppScope.window`.
   - `NativeWindowFrame.start()` runs in `main()` before `runApp`. It sets `TitleBarStyle.hidden` with the system buttons hidden and a minimum size of 800×560. The runners show the window only once Flutter has drawn it, so the system title bar is never seen.
   - Where no window is found, or anything fails, it returns `NoWindowFrame`, and the system frame and its buttons stay. Tests and mobile use `NoWindowFrame` too.
   - **`HDS_SYSTEM_FRAME=1`** keeps the system's title bar, for window managers that cannot move or resize an undecorated window.
3. **What the app draws:**
   - **Windows and Linux:** minimize, maximize or restore, and close at the right of the title bar: 46-pixel-wide flat buttons with line glyphs painted by the app (no icon font), close red on hover.
   - **macOS:** close, minimize and zoom at the left, as 12-pixel circles in the platform's colours, grey while the window is in the background, with their symbols on hover. The macOS menu bar stays the system's (`PlatformMenuBar`), as on every Mac app.
   - **Resizing:** on Linux the window has no system border at all, so `VirtualWindowFrame` puts resize handles on every edge and draws a 1-pixel border and shadow. On Windows the system keeps the resizable frame and `VirtualWindowFrame` adds the top edge. On macOS the system keeps edge resizing.
4. **Moving the window:** the title bar is a `Stack` with a drag layer under the controls. Empty space and the product mark (wrapped in `IgnorePointer`) move the window, and a double click maximizes or restores it. Menus, the command search, the chips and the buttons keep their own clicks. With the app's frame, 32 pixels on each side of the command search are kept free to grab the window. Screens shown before the workbench (start-up and start-up failure) and the narrow layout get a plain title bar with the same drag area and buttons, so the window can always be moved and closed.
5. **Closing:** the close button asks the window to close (`WM_CLOSE`, GTK `delete-event`, `NSWindow` close), the same path as the system's close button. The engine then asks the app's exit handler. That handler stops schedules, then stops every animation (`TickerMode` off) and waits for the last frame before answering, so no frame is being drawn while the engine takes the window down.

## Consequences

- One title bar, drawn by the app, on every desktop platform. Its look follows the app's theme in light and dark.
- The person loses the system's window menu on the title bar (right click), and on Windows the Snap Layouts flyout of the maximize button. Keyboard snapping (Win+arrows) and edge snapping by dragging still work, because the window keeps its system frame style.
- The app now builds `cnativeapi` from C++ source. On Linux this needs `gtk+-3.0`, `x11` and `xi` development files, which Flutter's Linux toolchain already requires.
- **Verified here (Linux, Xvfb, no window manager):** the real window carries `_MOTIF_WM_HINTS` with no decorations; `HDS_SYSTEM_FRAME=1` leaves it decorated; clicking the app's close button exits with status 0 (12 of 12 runs). Moving, maximizing and edge resizing need a window manager, which this container does not have, so they are covered by widget tests of the calls made, not by the real window.
- **Found and mitigated:** closing the window while an animation was running crashed the Linux process on exit (segfault in the GL driver on Flutter's raster thread) in about 1 run in 8, with the system frame as well. A click on the app's close button always leaves a hover animation running, which made it 5 runs in 10. With animations stopped before the window goes, 12 of 12 clicks and 20 of 20 system close requests exited cleanly. This was measured under software rendering (Mesa llvmpipe) only.
- **Not verified:** Windows and macOS are not built or run in this container. The Windows and macOS code paths are the library's, plus the same Dart widgets tested here; they stay marked not verified until they run on those systems.

## Alternatives considered

- **Keep the system frame and hide only our own title bar.** Two looks and two title bars on Windows were the complaint.
- **`bitsdojo_window`.** It needs changes to each runner's C++ or Swift code and has not been kept up to date with recent Flutter releases.
- **Write the runner changes ourselves** (`WM_NCCALCSIZE` handling on Windows, `gtk_window_set_decorated` on Linux, `NSWindow` style masks on macOS). That means more native code to maintain on platforms this container cannot test, for what a maintained library already does.
- **The new `nativeapi` `Window` API directly.** On Windows it reports only the active window, so a window still hidden before its first frame is out of reach; the title bar would flash before it is hidden.
