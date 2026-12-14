import 'package:material_ui/material_ui.dart';

/// Spacing scale (logical pixels).
abstract final class HdsSpace {
  static const double xxs = 2;
  static const double xs = 4;
  static const double sm = 6;
  static const double md = 8;
  static const double lg = 12;
  static const double xl = 16;
  static const double xxl = 24;
}

/// Fixed component dimensions shared across the application.
abstract final class HdsSize {
  static const double rowHeight = 24;
  static const double headerHeight = 28;
  static const double toolbarHeight = 34;
  static const double statusBarHeight = 24;
  static const double activityRailWidth = 44;
  static const double iconSm = 16;
  static const double iconMd = 18;
  static const double radius = 4;
}

/// Monospace stack used for code, SQL and data cells.
const List<String> hdsMonospaceFallback = <String>[
  'JetBrains Mono',
  'Cascadia Mono',
  'SF Mono',
  'Menlo',
  'Consolas',
  'DejaVu Sans Mono',
  'Liberation Mono',
  'monospace',
];

/// Semantic colours not covered by [ColorScheme].
@immutable
class HdsColors extends ThemeExtension<HdsColors> {
  const HdsColors({
    required this.canvas,
    required this.panel,
    required this.panelAlt,
    required this.border,
    required this.textMuted,
    required this.accent,
    required this.selection,
    required this.hover,
    required this.success,
    required this.warning,
    required this.danger,
    required this.nullValue,
    required this.gridStripe,
    required this.sqlKeyword,
    required this.sqlString,
    required this.sqlNumber,
    required this.sqlComment,
    required this.sqlFunction,
  });

  final Color canvas;
  final Color panel;
  final Color panelAlt;
  final Color border;
  final Color textMuted;
  final Color accent;
  final Color selection;
  final Color hover;
  final Color success;
  final Color warning;
  final Color danger;
  final Color nullValue;
  final Color gridStripe;
  final Color sqlKeyword;
  final Color sqlString;
  final Color sqlNumber;
  final Color sqlComment;
  final Color sqlFunction;

  static const HdsColors dark = HdsColors(
    canvas: Color(0xFF1E1F22),
    panel: Color(0xFF2B2D30),
    panelAlt: Color(0xFF26282B),
    border: Color(0xFF393B40),
    textMuted: Color(0xFF9DA0A8),
    accent: Color(0xFF3574F0),
    selection: Color(0xFF2E436E),
    hover: Color(0xFF34363B),
    success: Color(0xFF5FB865),
    warning: Color(0xFFE0A33A),
    danger: Color(0xFFE5555A),
    nullValue: Color(0xFF6F737A),
    gridStripe: Color(0xFF232427),
    sqlKeyword: Color(0xFFCF8E6D),
    sqlString: Color(0xFF6AAB73),
    sqlNumber: Color(0xFF2AACB8),
    sqlComment: Color(0xFF7A7E85),
    sqlFunction: Color(0xFF56A8F5),
  );

  static const HdsColors light = HdsColors(
    canvas: Color(0xFFF7F8FA),
    panel: Color(0xFFFFFFFF),
    panelAlt: Color(0xFFF2F3F5),
    border: Color(0xFFDFE1E5),
    textMuted: Color(0xFF6C707E),
    accent: Color(0xFF3574F0),
    selection: Color(0xFFD4E2FF),
    hover: Color(0xFFEBECF0),
    success: Color(0xFF208A3C),
    warning: Color(0xFFB5701A),
    danger: Color(0xFFDB3B4B),
    nullValue: Color(0xFFA0A4AD),
    gridStripe: Color(0xFFF7F8FA),
    sqlKeyword: Color(0xFF0033B3),
    sqlString: Color(0xFF067D17),
    sqlNumber: Color(0xFF1750EB),
    sqlComment: Color(0xFF8C8C8C),
    sqlFunction: Color(0xFF00627A),
  );

  @override
  HdsColors copyWith({Color? accent}) => HdsColors(
    canvas: canvas,
    panel: panel,
    panelAlt: panelAlt,
    border: border,
    textMuted: textMuted,
    accent: accent ?? this.accent,
    selection: selection,
    hover: hover,
    success: success,
    warning: warning,
    danger: danger,
    nullValue: nullValue,
    gridStripe: gridStripe,
    sqlKeyword: sqlKeyword,
    sqlString: sqlString,
    sqlNumber: sqlNumber,
    sqlComment: sqlComment,
    sqlFunction: sqlFunction,
  );

  @override
  HdsColors lerp(HdsColors? other, double t) => t < 0.5 || other == null ? this : other;
}

extension HdsThemeContext on BuildContext {
  HdsColors get hds => Theme.of(this).extension<HdsColors>() ?? HdsColors.dark;
  TextTheme get text => Theme.of(this).textTheme;
  TextStyle get mono =>
      Theme.of(this).textTheme.bodySmall!
          .copyWith(fontFamily: hdsMonospaceFallback.first, fontFamilyFallback: hdsMonospaceFallback, fontSize: 12.5, height: 1.35);
}
