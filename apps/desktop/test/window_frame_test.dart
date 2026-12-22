import 'dart:async';

import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:design_system/design_system.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:handu_forge/src/app/app.dart';
import 'package:handu_forge/src/engine/engine.dart';
import 'package:handu_forge/src/shell/brand.dart';
import 'package:handu_forge/src/shell/shell.dart';
import 'package:handu_forge/src/shell/window_frame.dart';
import 'package:material_ui/material_ui.dart';

import 'fake_engine.dart';

/// A window that records what the app asked of it.
class FakeWindowFrame extends WindowFrame {
  FakeWindowFrame(this.buttons);

  @override
  final WindowButtons buttons;
  final List<String> calls = <String>[];
  bool _maximized = false;
  bool _focused = true;

  @override
  bool get maximized => _maximized;
  @override
  bool get focused => _focused;
  @override
  bool get fullScreen => false;

  set focused(bool value) {
    _focused = value;
    notifyListeners();
  }

  @override
  Future<void> minimize() async => calls.add('minimize');

  @override
  Future<void> toggleMaximize() async {
    calls.add('toggleMaximize');
    _maximized = !_maximized;
    notifyListeners();
  }

  @override
  Future<void> close() async => calls.add('close');

  @override
  Future<void> startDragging() async => calls.add('startDragging');

  @override
  Widget frame(Widget child) => KeyedSubtree(key: const ValueKey<String>('fake-frame'), child: child);
}

/// An engine whose start-up fails, to show the start-up failure screen.
class _FailingEngine extends FakeEngine {
  @override
  Future<EngineStatus> init({String? dataDirOverride}) async => throw StateError('the data folder is read-only');
}

Future<void> pumpWithWindow(WidgetTester tester, WindowFrame window, {FakeEngine? engine, Size size = const Size(1600, 1000)}) async {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(HanduForgeApp(engine: engine ?? FakeEngine(), checkUpdatesOnLaunch: false, window: window));
  await tester.pumpAndSettle();
}

const ValueKey<String> _minimize = ValueKey<String>('window-minimize');
const ValueKey<String> _maximize = ValueKey<String>('window-maximize');
const ValueKey<String> _close = ValueKey<String>('window-close');

void main() {
  testWidgets('without a window frame the title bar draws no window buttons', (WidgetTester tester) async {
    tester.view.physicalSize = const Size(1600, 1000);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(HanduForgeApp(engine: FakeEngine(), checkUpdatesOnLaunch: false));
    await tester.pumpAndSettle();
    expect(find.byKey(const ValueKey<String>('title-bar')), findsOneWidget);
    expect(find.byKey(_close), findsNothing);
    expect(find.byKey(const ValueKey<String>('window-drag')), findsNothing);
  });

  testWidgets('the app draws minimize, maximize and close at the right of its title bar', (WidgetTester tester) async {
    final window = FakeWindowFrame(WindowButtons.trailing);
    await pumpWithWindow(tester, window);
    // The frame wraps the whole app (resize edges and border).
    expect(find.byKey(const ValueKey<String>('fake-frame')), findsOneWidget);

    final bar = tester.getRect(find.byKey(const ValueKey<String>('title-bar')));
    final close = tester.getRect(find.byKey(_close));
    final maximize = tester.getRect(find.byKey(_maximize));
    final minimize = tester.getRect(find.byKey(_minimize));
    // In order at the right edge, inside the title bar.
    expect(close.right, bar.right);
    expect(maximize.right, lessThanOrEqualTo(close.left));
    expect(minimize.right, lessThanOrEqualTo(maximize.left));
    expect(close.top, greaterThanOrEqualTo(bar.top));
    expect(close.bottom, lessThanOrEqualTo(bar.bottom));
    // The network chip is still there, left of the buttons.
    expect(tester.getRect(find.text('Local-first')).right, lessThan(minimize.left));

    await tester.tap(find.byKey(_minimize));
    await tester.pump();
    expect(window.calls, <String>['minimize']);

    expect(find.byTooltip('Maximize'), findsOneWidget);
    await tester.tap(find.byKey(_maximize));
    await tester.pumpAndSettle();
    expect(window.calls.last, 'toggleMaximize');
    // Maximized: the button now restores.
    expect(find.byTooltip('Restore'), findsOneWidget);
    expect(find.byTooltip('Maximize'), findsNothing);
    await tester.tap(find.byKey(_maximize));
    await tester.pumpAndSettle();
    expect(find.byTooltip('Maximize'), findsOneWidget);

    await tester.tap(find.byKey(_close));
    await tester.pump();
    expect(window.calls.last, 'close');
  });

  testWidgets('the empty title bar moves the window and a double click maximizes it', (WidgetTester tester) async {
    final window = FakeWindowFrame(WindowButtons.trailing);
    await pumpWithWindow(tester, window);
    final bar = tester.getRect(find.byKey(const ValueKey<String>('title-bar')));
    final help = tester.getRect(find.text('Help'));
    final search = tester.getRect(
      find.ancestor(of: find.text('Search commands, workspaces and actions'), matching: find.byType(Material)).first,
    );
    // Room is kept on both sides of the search box to move the window by.
    expect(search.left - help.right, greaterThanOrEqualTo(32));
    final project = tester.getRect(find.byKey(const ValueKey<String>('title-project')));
    expect(project.left - search.right, greaterThanOrEqualTo(32));
    // Empty space between the last menu and the command search box.
    final empty = Offset((help.right + search.left) / 2, bar.center.dy);

    await tester.dragFrom(empty, const Offset(120, 40));
    await tester.pumpAndSettle();
    expect(window.calls, <String>['startDragging']);

    window.calls.clear();
    await tester.tapAt(empty);
    await tester.pump(kDoubleTapMinTime);
    await tester.tapAt(empty);
    await tester.pumpAndSettle();
    expect(window.calls, <String>['toggleMaximize']);
    expect(window.maximized, isTrue);

    // The product mark is part of the drag area too.
    window.calls.clear();
    await tester.dragFrom(tester.getCenter(find.byKey(const ValueKey<String>('product-mark'))), const Offset(80, 0));
    await tester.pumpAndSettle();
    expect(window.calls, <String>['startDragging']);
  });

  testWidgets('controls in the title bar keep their own clicks', (WidgetTester tester) async {
    final window = FakeWindowFrame(WindowButtons.trailing);
    await pumpWithWindow(tester, window);
    // The command search opens the palette and does not move the window.
    await tester.tap(find.text('Search commands, workspaces and actions'));
    await tester.pumpAndSettle();
    expect(find.byKey(const ValueKey<String>('command-palette')), findsOneWidget);
    expect(window.calls, isEmpty);
    await tester.sendKeyEvent(LogicalKeyboardKey.escape);
    await tester.pumpAndSettle();

    // A menu opens on click; it does not maximize on a double click.
    await tester.tap(find.text('File'));
    await tester.pumpAndSettle();
    expect(window.calls, isEmpty);
  });

  testWidgets('macOS-style buttons sit at the left, before the product name', (WidgetTester tester) async {
    final window = FakeWindowFrame(WindowButtons.leading);
    await pumpWithWindow(tester, window);
    final close = tester.getRect(find.byKey(_close));
    final minimize = tester.getRect(find.byKey(_minimize));
    final zoom = tester.getRect(find.byKey(_maximize));
    final product = tester.getRect(find.byKey(const ValueKey<String>('product-mark')));
    expect(close.right, lessThan(minimize.left));
    expect(minimize.right, lessThan(zoom.left));
    expect(zoom.right, lessThan(product.left));
    expect(close.width, 12);

    await tester.tap(find.byKey(_close));
    await tester.tap(find.byKey(_minimize));
    await tester.tap(find.byKey(_maximize));
    await tester.pumpAndSettle();
    expect(window.calls, <String>['close', 'minimize', 'toggleMaximize']);
    expect(find.bySemanticsLabel('Restore'), findsOneWidget);

    // A window in the background shows grey buttons.
    Color fill() =>
        ((tester.widget<Container>(find.descendant(of: find.byKey(_close), matching: find.byType(Container))).decoration! as BoxDecoration)
            .color)!;
    final active = fill();
    window.focused = false;
    await tester.pump();
    expect(fill(), isNot(active));
  });

  testWidgets('a narrow window keeps a title bar with the window buttons', (WidgetTester tester) async {
    final window = FakeWindowFrame(WindowButtons.trailing);
    await pumpWithWindow(tester, window, size: const Size(640, 900));
    expect(find.byKey(const ValueKey<String>('title-bar')), findsNothing);
    expect(find.byKey(const ValueKey<String>('plain-title-bar')), findsOneWidget);
    await tester.tap(find.byKey(_close));
    await tester.pump();
    expect(window.calls, <String>['close']);
  });

  testWidgets('the start-up failure screen can still be moved and closed', (WidgetTester tester) async {
    final window = FakeWindowFrame(WindowButtons.trailing);
    await pumpWithWindow(tester, window, engine: _FailingEngine());
    expect(find.text('handuFORGE could not start'), findsOneWidget);
    expect(find.byType(Shell), findsNothing);
    expect(find.byKey(const ValueKey<String>('plain-title-bar')), findsOneWidget);
    await tester.dragFrom(
      tester.getTopLeft(find.byKey(const ValueKey<String>('plain-title-bar'))) + const Offset(300, 20),
      const Offset(60, 0),
    );
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(_close));
    await tester.pump();
    expect(window.calls, <String>['startDragging', 'close']);
  });

  testWidgets('the splash screen has the title bar while the engine starts', (WidgetTester tester) async {
    final window = FakeWindowFrame(WindowButtons.trailing);
    final engine = _SlowEngine();
    tester.view.physicalSize = const Size(1600, 1000);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(HanduForgeApp(engine: engine, checkUpdatesOnLaunch: false, window: window));
    await tester.pump();
    // The splash: logo, name, version and a spinner while the engine starts.
    expect(find.byKey(const ValueKey<String>('splash')), findsOneWidget);
    expect(find.byType(BrandLogo), findsOneWidget);
    expect(find.text('Starting…'), findsOneWidget);
    expect(find.byType(HdsSpinner), findsOneWidget);
    expect(find.text('v${engine.appInfo().version}'), findsOneWidget);
    expect(find.byKey(const ValueKey<String>('plain-title-bar')), findsOneWidget);
    await tester.tap(find.byKey(_minimize));
    expect(window.calls, <String>['minimize']);
    engine.started.complete();
    await tester.pumpAndSettle();
    expect(find.byType(Shell), findsOneWidget);
    // The splash has faded out; the title bar shows the logo, name and version.
    expect(find.byKey(const ValueKey<String>('splash')), findsNothing);
    final mark = find.byKey(const ValueKey<String>('product-mark'));
    expect(find.descendant(of: mark, matching: find.byType(BrandLogo)), findsOneWidget);
    expect(find.descendant(of: mark, matching: find.bySemanticsLabel('handuFORGE')), findsOneWidget);
    expect(find.descendant(of: mark, matching: find.text('v${engine.appInfo().version}')), findsOneWidget);
    expect(tester.getTopLeft(mark).dx, lessThan(40), reason: 'the brand sits at the top left');
  });

  testWidgets('NoWindowFrame draws nothing and ignores requests', (WidgetTester tester) async {
    final window = NoWindowFrame();
    addTearDown(window.dispose);
    await tester.pumpWidget(
      MaterialApp(
        home: Material(
          child: Column(
            children: <Widget>[
              PlainTitleBar(window: window, title: 'x'),
              WindowControls(window: window),
            ],
          ),
        ),
      ),
    );
    expect(find.byKey(const ValueKey<String>('plain-title-bar')), findsNothing);
    expect(find.byKey(_close), findsNothing);
    await window.close();
    await window.toggleMaximize();
    expect(window.maximized, isFalse);
  });

  group('framePolicy (ADR-0057)', () {
    test('Linux always keeps the system frame, so KDE and GNOME show one title bar', () {
      expect(framePolicy('linux', const <String, String>{}), FramePolicy.system);
      expect(framePolicy('linux', const <String, String>{'HDS_SYSTEM_FRAME': '0'}), FramePolicy.system);
      expect(framePolicy('linux', const <String, String>{'XDG_SESSION_TYPE': 'wayland'}), FramePolicy.system);
      expect(framePolicy('linux', const <String, String>{'XDG_SESSION_TYPE': 'x11'}), FramePolicy.system);
    });

    test('Windows and macOS use the app frame unless HDS_SYSTEM_FRAME=1', () {
      for (final os in <String>['windows', 'macos']) {
        expect(framePolicy(os, const <String, String>{}), FramePolicy.app, reason: os);
        expect(framePolicy(os, const <String, String>{'HDS_SYSTEM_FRAME': '1'}), FramePolicy.system, reason: os);
      }
    });

    test('mobile and other systems have no window frame to draw', () {
      for (final os in <String>['android', 'ios', 'fuchsia']) {
        expect(framePolicy(os, const <String, String>{}), FramePolicy.system, reason: os);
      }
    });
  });

  testWidgets('with the system frame the workbench draws no window buttons and no drag area', (WidgetTester tester) async {
    final engine = FakeEngine();
    final window = NoWindowFrame();
    addTearDown(window.dispose);
    await tester.binding.setSurfaceSize(const Size(1400, 900));
    addTearDown(() => tester.binding.setSurfaceSize(null));
    await tester.pumpWidget(HanduForgeApp(engine: engine, checkUpdatesOnLaunch: false, window: window));
    await tester.pumpAndSettle();
    for (final key in <String>['window-minimize', 'window-maximize', 'window-close', 'window-drag']) {
      expect(find.byKey(ValueKey<String>(key)), findsNothing, reason: key);
    }
    // The app's own menu and command bar stays: it is a toolbar, not a title bar.
    expect(find.byKey(const ValueKey<String>('product-mark')), findsOneWidget);
  });
}

/// An engine that starts only when the test says so.
class _SlowEngine extends FakeEngine {
  final Completer<void> started = Completer<void>();

  @override
  Future<EngineStatus> init({String? dataDirOverride}) async {
    await started.future;
    return super.init(dataDirOverride: dataDirOverride);
  }
}
