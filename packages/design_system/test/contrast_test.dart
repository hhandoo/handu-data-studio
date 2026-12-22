// WCAG 2.2 contrast of every text-on-surface token pair, in both themes
// (ADR-0058). Body text needs 4.5:1 (success criterion 1.4.3). Icons, and
// the hover fill, which is shown only while the pointer is on a row, need 3:1
// (1.4.11).
import 'dart:math' as math;

import 'package:design_system/design_system.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';

double _luminance(Color c) {
  double channel(double v) => v <= 0.03928 ? v / 12.92 : math.pow((v + 0.055) / 1.055, 2.4).toDouble();
  return 0.2126 * channel(c.r) + 0.7152 * channel(c.g) + 0.0722 * channel(c.b);
}

double contrast(Color a, Color b) {
  final la = _luminance(a);
  final lb = _luminance(b);
  return (math.max(la, lb) + 0.05) / (math.min(la, lb) + 0.05);
}

void main() {
  test('the contrast formula matches WCAG reference values', () {
    expect(contrast(const Color(0xFF000000), const Color(0xFFFFFFFF)), closeTo(21, 0.01));
    expect(contrast(const Color(0xFF777777), const Color(0xFFFFFFFF)), closeTo(4.48, 0.01));
  });

  for (final (name, c, dark) in <(String, HdsColors, bool)>[('dark', HdsColors.dark, true), ('light', HdsColors.light, false)]) {
    group('$name theme', () {
      final onSurface = buildHdsTheme(dark ? Brightness.dark : Brightness.light).colorScheme.onSurface;
      final surfaces = <String, Color>{'canvas': c.canvas, 'panel': c.panel, 'panelAlt': c.panelAlt, 'gridHeader': c.gridHeader};
      final texts = <String, Color>{
        'text': onSurface,
        'textMuted': c.textMuted,
        'textSubtle': c.textSubtle,
        'accent': c.accent,
        'success': c.success,
        'warning': c.warning,
        'danger': c.danger,
        'info': c.info,
        'nullValue': c.nullValue,
        'sqlKeyword': c.sqlKeyword,
        'sqlString': c.sqlString,
        'sqlNumber': c.sqlNumber,
        'sqlComment': c.sqlComment,
        'sqlFunction': c.sqlFunction,
      };

      test('every text colour reaches 4.5:1 on every surface', () {
        final failures = <String>[
          for (final t in texts.entries)
            for (final s in surfaces.entries)
              if (contrast(t.value, s.value) < 4.5) '${t.key} on ${s.key}: ${contrast(t.value, s.value).toStringAsFixed(2)}',
        ];
        expect(failures, isEmpty);
      });

      test('primary and secondary text reach 4.5:1 on a selected row', () {
        expect(contrast(onSurface, c.selection), greaterThanOrEqualTo(4.5));
        expect(contrast(c.textMuted, c.selection), greaterThanOrEqualTo(4.5));
        expect(contrast(c.accent, c.selection), greaterThanOrEqualTo(3));
      });

      test('text colours reach 3:1 on the hover fill', () {
        for (final t in texts.entries) {
          expect(contrast(t.value, c.hover), greaterThanOrEqualTo(3), reason: '${t.key} on hover');
        }
      });

      test('chrome text reaches 4.5:1 on the chrome, its hover and its selection', () {
        for (final bg in <Color>[c.chrome, c.chromeHover, c.chromeSelection]) {
          expect(contrast(c.chromeText, bg), greaterThanOrEqualTo(4.5));
          expect(contrast(c.chromeMuted, bg), greaterThanOrEqualTo(4.5));
          expect(contrast(c.accent, bg), greaterThanOrEqualTo(3));
        }
        expect(contrast(c.accent, c.chrome), greaterThanOrEqualTo(4.5));
      });

      test('text on an accent fill reaches 4.5:1', () {
        expect(contrast(c.onAccent, c.accent), greaterThanOrEqualTo(4.5));
      });
    });
  }
}
