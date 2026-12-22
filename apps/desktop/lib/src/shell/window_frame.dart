// window_manager 0.7 keeps its earlier `windowManager` API as a deprecated
// bridge over nativeapi. The bridge is used here because it finds the Flutter
// window while it is still hidden on Windows, so the system title bar is
// removed before the first frame and never shows (ADR-0033).
// ignore_for_file: deprecated_member_use

import 'dart:async';
import 'dart:io';

import 'package:design_system/design_system.dart';
import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';
import 'package:window_manager/legacy.dart';

/// Where the app draws the window's buttons (ADR-0033).
enum WindowButtons {
  /// The operating system's frame is shown, or there is no window (tests, mobile).
  none,

  /// Minimize, maximize or restore, and close at the right (Windows).
  trailing,

  /// Close, minimize and zoom at the left (macOS).
  leading,
}

/// Who draws the window's title bar and its buttons (ADR-0057).
enum FramePolicy {
  /// The operating system or window manager: the app draws no window buttons
  /// and no drag or resize areas.
  system,

  /// The app, with the system title bar hidden (Windows and macOS).
  app,
}

/// The one rule that decides who draws the window frame, so there is never
/// more than one title bar or set of window buttons.
///
/// - **Linux: always the system.** Window managers decorate windows in
///   different ways (KWin and Mutter server- or client-side, tiling managers
///   not at all), and on Wayland an app cannot tell whether its request to
///   drop the decorations was honoured: on KDE Plasma it was not, and the app
///   drew a second title bar under KWin's. The native frame also keeps the
///   desktop's own move, resize, snap, window menu and theme.
/// - **Windows and macOS: the app**, as ADR-0033 decided, unless
///   `HDS_SYSTEM_FRAME=1` asks for the system's.
/// - **Anything else** (Android, iOS, Fuchsia): there is no window frame.
FramePolicy framePolicy(String operatingSystem, Map<String, String> environment) {
  switch (operatingSystem) {
    case 'windows':
    case 'macos':
      return environment['HDS_SYSTEM_FRAME'] == '1' ? FramePolicy.system : FramePolicy.app;
    default:
      return FramePolicy.system;
  }
}

/// The app's window, without the operating system's title bar or buttons:
/// the app draws them and asks the window to move, resize, minimize,
/// maximize and close (ADR-0033).
abstract class WindowFrame extends ChangeNotifier {
  WindowButtons get buttons;
  bool get maximized;
  bool get focused;
  bool get fullScreen;

  Future<void> minimize();
  Future<void> toggleMaximize();

  /// Asks the app to exit, as the system's close button would: unsaved work
  /// and running schedules are handled by the app's exit handler first.
  Future<void> close();

  /// Moves the window with the pointer that is down now.
  Future<void> startDragging();

  /// Adds resize handles and a border where the system draws none.
  Widget frame(Widget child) => child;
}

/// No window to control: the system's frame, if any, stays.
class NoWindowFrame extends WindowFrame {
  @override
  WindowButtons get buttons => WindowButtons.none;
  @override
  bool get maximized => false;
  @override
  bool get focused => true;
  @override
  bool get fullScreen => false;
  @override
  Future<void> minimize() async {}
  @override
  Future<void> toggleMaximize() async {}
  @override
  Future<void> close() async {}
  @override
  Future<void> startDragging() async {}
}

/// The desktop window, through `window_manager`: the system title bar is
/// hidden on Windows and macOS, and its buttons too (never on Linux: see
/// [framePolicy]).
class NativeWindowFrame extends WindowFrame with WindowListener {
  NativeWindowFrame._(this.buttons);

  @override
  final WindowButtons buttons;
  bool _maximized = false;
  bool _focused = true;
  bool _fullScreen = false;

  @override
  bool get maximized => _maximized;
  @override
  bool get focused => _focused;
  @override
  bool get fullScreen => _fullScreen;

  /// Hides the system title bar and buttons before the first frame. Returns
  /// a [NoWindowFrame], leaving the system frame and its buttons, where the
  /// [framePolicy] keeps the system frame, there is no desktop window, or it
  /// cannot be changed.
  static Future<WindowFrame> start() async {
    if (kIsWeb) {
      return NoWindowFrame();
    }
    if (framePolicy(Platform.operatingSystem, Platform.environment) == FramePolicy.system) {
      return NoWindowFrame();
    }
    final f = NativeWindowFrame._(Platform.isMacOS ? WindowButtons.leading : WindowButtons.trailing);
    try {
      await windowManager.ensureInitialized();
      if (await windowManager.getId() == 0) {
        // No window was found: keep the system's frame and buttons.
        return NoWindowFrame();
      }
      // Before the first frame: the runners show the window when Flutter
      // has drawn it, so the system title bar is gone before it is seen.
      await windowManager.setTitleBarStyle(TitleBarStyle.hidden, windowButtonVisibility: false);
      await windowManager.setMinimumSize(const Size(800, 560));
      windowManager.addListener(f);
      f._maximized = await windowManager.isMaximized();
      f._fullScreen = await windowManager.isFullScreen();
      return f;
    } on Object catch (e) {
      // The system frame stays; nothing else depends on this.
      debugPrint('The window frame could not be changed: ${e.runtimeType}');
      return NoWindowFrame();
    }
  }

  void _set({bool? maximized, bool? focused, bool? fullScreen}) {
    final changed =
        (maximized != null && maximized != _maximized) ||
        (focused != null && focused != _focused) ||
        (fullScreen != null && fullScreen != _fullScreen);
    _maximized = maximized ?? _maximized;
    _focused = focused ?? _focused;
    _fullScreen = fullScreen ?? _fullScreen;
    if (changed) {
      notifyListeners();
    }
  }

  @override
  void onWindowMaximize() => _set(maximized: true);
  @override
  void onWindowUnmaximize() => _set(maximized: false);
  @override
  void onWindowFocus() => _set(focused: true);
  @override
  void onWindowBlur() => _set(focused: false);
  @override
  void onWindowEnterFullScreen() => _set(fullScreen: true);
  @override
  void onWindowLeaveFullScreen() => _set(fullScreen: false);

  @override
  Future<void> minimize() => windowManager.minimize();

  @override
  Future<void> toggleMaximize() async {
    if (await windowManager.isMaximized()) {
      await windowManager.unmaximize();
    } else {
      await windowManager.maximize();
    }
  }

  @override
  Future<void> close() async {
    // Asks the window to close, as the system's close button does (WM_CLOSE,
    // GTK delete-event, NSWindow close): the engine then asks the app's exit
    // handler, which stops schedules first. Calling exitApplication from
    // here instead made the Linux engine exit while a frame was being drawn.
    await windowManager.close();
  }

  @override
  Future<void> startDragging() => windowManager.startDragging();

  @override
  Widget frame(Widget child) => buttons == WindowButtons.trailing ? VirtualWindowFrame(child: child) : child;

  @override
  void dispose() {
    windowManager.removeListener(this);
    super.dispose();
  }
}

/// Moves the window when dragged and maximizes or restores it on a double
/// click. Children that handle the pointer themselves keep it.
class WindowDragArea extends StatelessWidget {
  const WindowDragArea({super.key, required this.window, required this.child});

  final WindowFrame window;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    if (window.buttons == WindowButtons.none) {
      return child;
    }
    return GestureDetector(
      key: const ValueKey<String>('window-drag'),
      behavior: HitTestBehavior.opaque,
      onPanStart: (_) => unawaited(window.startDragging()),
      onDoubleTap: () => unawaited(window.toggleMaximize()),
      child: child,
    );
  }
}

/// The window's buttons, drawn by the app in the style of the platform.
class WindowControls extends StatelessWidget {
  const WindowControls({super.key, required this.window, this.height = HdsSize.titleBarHeight});

  final WindowFrame window;
  final double height;

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: window,
    builder: (BuildContext context, _) => switch (window.buttons) {
      WindowButtons.none => const SizedBox.shrink(),
      WindowButtons.trailing => Row(
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          _CaptionButton(
            key: const ValueKey<String>('window-minimize'),
            tooltip: 'Minimize',
            icon: _CaptionIcon.minimize,
            height: height,
            onPressed: window.minimize,
          ),
          _CaptionButton(
            key: const ValueKey<String>('window-maximize'),
            tooltip: window.maximized ? 'Restore' : 'Maximize',
            icon: window.maximized ? _CaptionIcon.restore : _CaptionIcon.maximize,
            height: height,
            onPressed: window.toggleMaximize,
          ),
          _CaptionButton(
            key: const ValueKey<String>('window-close'),
            tooltip: 'Close',
            icon: _CaptionIcon.close,
            height: height,
            danger: true,
            onPressed: window.close,
          ),
        ],
      ),
      WindowButtons.leading => _TrafficLights(window: window),
    },
  );
}

enum _CaptionIcon { minimize, maximize, restore, close }

/// A flat 46-pixel-wide caption button; close turns red on hover.
class _CaptionButton extends StatefulWidget {
  const _CaptionButton({
    super.key,
    required this.tooltip,
    required this.icon,
    required this.height,
    required this.onPressed,
    this.danger = false,
  });

  final String tooltip;
  final _CaptionIcon icon;
  final double height;
  final Future<void> Function() onPressed;
  final bool danger;

  @override
  State<_CaptionButton> createState() => _CaptionButtonState();
}

class _CaptionButtonState extends State<_CaptionButton> {
  bool _hover = false;
  bool _down = false;

  static const Color _closeRed = Color(0xFFC42B1C);

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final background = widget.danger && (_hover || _down)
        ? (_down ? _closeRed.withValues(alpha: 0.85) : _closeRed)
        : _down
        ? c.chromeHover.withValues(alpha: 0.9)
        : _hover
        ? c.chromeHover
        : Colors.transparent;
    final ink = widget.danger && (_hover || _down) ? Colors.white : c.chromeText;
    return Semantics(
      button: true,
      label: widget.tooltip,
      child: Tooltip(
        message: widget.tooltip,
        waitDuration: const Duration(milliseconds: 600),
        child: MouseRegion(
          onEnter: (_) => setState(() => _hover = true),
          onExit: (_) => setState(() {
            _hover = false;
            _down = false;
          }),
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            onTapDown: (_) => setState(() => _down = true),
            onTapCancel: () => setState(() => _down = false),
            onTap: () {
              setState(() => _down = false);
              unawaited(widget.onPressed());
            },
            child: AnimatedContainer(
              duration: const Duration(milliseconds: 90),
              width: 46,
              height: widget.height,
              color: background,
              alignment: Alignment.center,
              child: CustomPaint(size: const Size(10, 10), painter: _CaptionIconPainter(widget.icon, ink)),
            ),
          ),
        ),
      ),
    );
  }
}

/// Thin line glyphs, crisp at any scale (no icon font).
class _CaptionIconPainter extends CustomPainter {
  _CaptionIconPainter(this.icon, this.color);

  final _CaptionIcon icon;
  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final p = Paint()
      ..color = color
      ..strokeWidth = 1
      ..style = PaintingStyle.stroke
      ..isAntiAlias = true;
    final w = size.width;
    final h = size.height;
    switch (icon) {
      case _CaptionIcon.minimize:
        canvas.drawLine(Offset(0, h / 2), Offset(w, h / 2), p);
      case _CaptionIcon.maximize:
        canvas.drawRect(Rect.fromLTWH(0.5, 0.5, w - 1, h - 1), p);
      case _CaptionIcon.restore:
        canvas.drawRect(Rect.fromLTWH(0.5, 2.5, w - 3, h - 3), p);
        canvas.drawPath(
          Path()
            ..moveTo(2.5, 2.5)
            ..lineTo(2.5, 0.5)
            ..lineTo(w - 0.5, 0.5)
            ..lineTo(w - 0.5, h - 2.5)
            ..lineTo(w - 2.5, h - 2.5),
          p,
        );
      case _CaptionIcon.close:
        canvas.drawLine(Offset.zero, Offset(w, h), p);
        canvas.drawLine(Offset(w, 0), Offset(0, h), p);
    }
  }

  @override
  bool shouldRepaint(_CaptionIconPainter old) => old.icon != icon || old.color != color;
}

/// macOS-style buttons drawn by the app: close, minimize and zoom, grey when
/// the window is in the background, with their symbols on hover.
class _TrafficLights extends StatefulWidget {
  const _TrafficLights({required this.window});

  final WindowFrame window;

  @override
  State<_TrafficLights> createState() => _TrafficLightsState();
}

class _TrafficLightsState extends State<_TrafficLights> {
  bool _hover = false;

  @override
  Widget build(BuildContext context) {
    final w = widget.window;
    final active = w.focused || _hover;
    Widget light(String key, String label, Color color, IconData glyph, Future<void> Function() onTap) => Semantics(
      button: true,
      label: label,
      child: GestureDetector(
        key: ValueKey<String>(key),
        behavior: HitTestBehavior.opaque,
        onTap: () => unawaited(onTap()),
        child: Container(
          width: 12,
          height: 12,
          decoration: BoxDecoration(
            shape: BoxShape.circle,
            color: active ? color : const Color(0xFFD1D1D6),
            border: Border.all(color: Colors.black.withValues(alpha: 0.12), width: 0.5),
          ),
          alignment: Alignment.center,
          child: _hover ? Icon(glyph, size: 8, color: Colors.black.withValues(alpha: 0.55)) : null,
        ),
      ),
    );
    return MouseRegion(
      onEnter: (_) => setState(() => _hover = true),
      onExit: (_) => setState(() => _hover = false),
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: HdsSpace.md),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            light('window-close', 'Close', const Color(0xFFFF5F57), Icons.close, w.close),
            const SizedBox(width: 8),
            light('window-minimize', 'Minimize', const Color(0xFFFEBC2E), Icons.remove, w.minimize),
            const SizedBox(width: 8),
            light(
              'window-maximize',
              w.maximized ? 'Restore' : 'Zoom',
              const Color(0xFF28C840),
              w.maximized ? Icons.close_fullscreen : Icons.open_in_full,
              w.toggleMaximize,
            ),
          ],
        ),
      ),
    );
  }
}

/// A plain title bar for screens shown before the workbench (start-up and
/// its failure): the product's name, a drag area and the window's buttons.
class PlainTitleBar extends StatelessWidget {
  const PlainTitleBar({super.key, required this.window, required this.title});

  final WindowFrame window;
  final String title;

  @override
  Widget build(BuildContext context) {
    if (window.buttons == WindowButtons.none) {
      return const SizedBox.shrink();
    }
    final c = context.hds;
    return SizedBox(
      key: const ValueKey<String>('plain-title-bar'),
      height: HdsSize.titleBarHeight,
      child: Stack(
        children: <Widget>[
          Positioned.fill(
            child: WindowDragArea(
              window: window,
              child: ColoredBox(color: c.chrome),
            ),
          ),
          Row(
            children: <Widget>[
              if (window.buttons == WindowButtons.leading) WindowControls(window: window),
              const SizedBox(width: HdsSpace.md),
              IgnorePointer(
                child: Text(
                  title,
                  style: TextStyle(color: c.chromeText, fontSize: HdsType.body),
                ),
              ),
              const Spacer(),
              if (window.buttons == WindowButtons.trailing) WindowControls(window: window),
            ],
          ),
        ],
      ),
    );
  }
}
