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
  static const double navWidthCollapsed = 48;
  static const double navWidthExpanded = 208;
  static const double iconSm = 16;
  static const double iconMd = 18;
  static const double radius = HdsRadius.sm;
}

/// Corner radii.
abstract final class HdsRadius {
  static const double sm = 4;
  static const double md = 6;
  static const double lg = 10;
}

/// Type scale (logical pixels). The theme maps Material text styles onto it.
abstract final class HdsType {
  static const double caption = 11;
  static const double small = 12;
  static const double body = 13;
  static const double bodyLarge = 14;
  static const double title = 14;
  static const double headline = 18;
  static const double display = 24;
}

/// Motion durations and curves. Use [HdsMotion.of] so animations are skipped
/// when the platform asks for reduced motion.
abstract final class HdsMotion {
  static const Duration fast = Duration(milliseconds: 120);
  static const Duration medium = Duration(milliseconds: 200);
  static const Duration slow = Duration(milliseconds: 320);
  static const Curve standard = Curves.easeOutCubic;

  /// [duration], or zero when animations are disabled (reduced motion).
  static Duration of(BuildContext context, Duration duration) =>
      (MediaQuery.maybeDisableAnimationsOf(context) ?? false) ? Duration.zero : duration;
}

/// Shadows for surfaces that float above the workbench.
abstract final class HdsElevation {
  /// Popovers, menus and the notification list.
  static List<BoxShadow> overlay(Brightness brightness) => <BoxShadow>[
    BoxShadow(
      color: Colors.black.withValues(alpha: brightness == Brightness.dark ? 0.45 : 0.14),
      blurRadius: 16,
      offset: const Offset(0, 6),
    ),
  ];

  /// Panels raised slightly above the canvas.
  static List<BoxShadow> raised(Brightness brightness) => <BoxShadow>[
    BoxShadow(
      color: Colors.black.withValues(alpha: brightness == Brightness.dark ? 0.3 : 0.08),
      blurRadius: 4,
      offset: const Offset(0, 1),
    ),
  ];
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
  HdsColors copyWith({
    Color? canvas,
    Color? panel,
    Color? panelAlt,
    Color? border,
    Color? textMuted,
    Color? accent,
    Color? selection,
    Color? hover,
    Color? success,
    Color? warning,
    Color? danger,
    Color? nullValue,
    Color? gridStripe,
    Color? sqlKeyword,
    Color? sqlString,
    Color? sqlNumber,
    Color? sqlComment,
    Color? sqlFunction,
  }) => HdsColors(
    canvas: canvas ?? this.canvas,
    panel: panel ?? this.panel,
    panelAlt: panelAlt ?? this.panelAlt,
    border: border ?? this.border,
    textMuted: textMuted ?? this.textMuted,
    accent: accent ?? this.accent,
    selection: selection ?? this.selection,
    hover: hover ?? this.hover,
    success: success ?? this.success,
    warning: warning ?? this.warning,
    danger: danger ?? this.danger,
    nullValue: nullValue ?? this.nullValue,
    gridStripe: gridStripe ?? this.gridStripe,
    sqlKeyword: sqlKeyword ?? this.sqlKeyword,
    sqlString: sqlString ?? this.sqlString,
    sqlNumber: sqlNumber ?? this.sqlNumber,
    sqlComment: sqlComment ?? this.sqlComment,
    sqlFunction: sqlFunction ?? this.sqlFunction,
  );

  /// Interpolates every colour, so theme changes animate smoothly.
  @override
  HdsColors lerp(HdsColors? other, double t) {
    if (other == null) {
      return this;
    }
    Color mix(Color a, Color b) => Color.lerp(a, b, t)!;
    return HdsColors(
      canvas: mix(canvas, other.canvas),
      panel: mix(panel, other.panel),
      panelAlt: mix(panelAlt, other.panelAlt),
      border: mix(border, other.border),
      textMuted: mix(textMuted, other.textMuted),
      accent: mix(accent, other.accent),
      selection: mix(selection, other.selection),
      hover: mix(hover, other.hover),
      success: mix(success, other.success),
      warning: mix(warning, other.warning),
      danger: mix(danger, other.danger),
      nullValue: mix(nullValue, other.nullValue),
      gridStripe: mix(gridStripe, other.gridStripe),
      sqlKeyword: mix(sqlKeyword, other.sqlKeyword),
      sqlString: mix(sqlString, other.sqlString),
      sqlNumber: mix(sqlNumber, other.sqlNumber),
      sqlComment: mix(sqlComment, other.sqlComment),
      sqlFunction: mix(sqlFunction, other.sqlFunction),
    );
  }

  @override
  bool operator ==(Object other) =>
      other is HdsColors &&
      canvas == other.canvas &&
      panel == other.panel &&
      panelAlt == other.panelAlt &&
      border == other.border &&
      textMuted == other.textMuted &&
      accent == other.accent &&
      selection == other.selection &&
      hover == other.hover &&
      success == other.success &&
      warning == other.warning &&
      danger == other.danger &&
      nullValue == other.nullValue &&
      gridStripe == other.gridStripe &&
      sqlKeyword == other.sqlKeyword &&
      sqlString == other.sqlString &&
      sqlNumber == other.sqlNumber &&
      sqlComment == other.sqlComment &&
      sqlFunction == other.sqlFunction;

  @override
  int get hashCode => Object.hashAll(<Object>[
    canvas,
    panel,
    panelAlt,
    border,
    textMuted,
    accent,
    selection,
    hover,
    success,
    warning,
    danger,
    nullValue,
    gridStripe,
    sqlKeyword,
    sqlString,
    sqlNumber,
    sqlComment,
    sqlFunction,
  ]);
}

extension HdsThemeContext on BuildContext {
  HdsColors get hds => Theme.of(this).extension<HdsColors>() ?? HdsColors.dark;
  TextTheme get text => Theme.of(this).textTheme;
  TextStyle get mono =>
      Theme.of(this).textTheme.bodySmall!
          .copyWith(fontFamily: hdsMonospaceFallback.first, fontFamilyFallback: hdsMonospaceFallback, fontSize: 12.5, height: 1.35);
}
