import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

/// Spacing scale (logical pixels), on a 4 px grid with half steps.
abstract final class HdsSpace {
  static const double xxs = 2;
  static const double xs = 4;
  static const double sm = 6;
  static const double md = 8;
  static const double lg = 12;
  static const double xl = 16;
  static const double xxl = 24;
  static const double xxxl = 32;
}

/// Fixed component dimensions shared across the application.
abstract final class HdsSize {
  static const double rowHeight = 26;
  static const double headerHeight = 32;
  static const double toolbarHeight = 36;
  // 1 px border plus clickable items of 24 px (WCAG 2.2 target size).
  static const double statusBarHeight = 26;
  static const double titleBarHeight = 40;
  static const double controlHeight = 30;
  static const double activityRailWidth = 44;
  static const double navWidthCollapsed = 52;
  static const double navWidthExpanded = 224;
  static const double iconSm = 16;
  static const double iconMd = 18;
  static const double radius = HdsRadius.sm;
}

/// Corner radii. Controls use [sm]; cards and dialogs [md]; nothing is a pill.
abstract final class HdsRadius {
  static const double sm = 4;
  static const double md = 6;
  static const double lg = 8;
}

/// Type scale (logical pixels). The theme maps Material text styles onto it.
abstract final class HdsType {
  static const double caption = 11;
  static const double small = 12;
  static const double body = 13;
  static const double bodyLarge = 14;
  static const double title = 14;
  static const double headline = 18;
  static const double display = 22;
}

/// Bundled font families (SIL Open Font License; see `fonts/`). They ship
/// inside the application: nothing is downloaded at runtime.
abstract final class HdsFonts {
  /// Interface text.
  static const String sans = 'Inter';

  /// Code, SQL and data cells.
  static const String mono = 'JetBrains Mono';

  /// The package that declares the fonts.
  static const String package = 'design_system';

  /// Registers the font licences with Flutter's licence page.
  static void registerLicenses() {
    LicenseRegistry.addLicense(() async* {
      for (final (font, file) in <(String, String)>[('Inter', 'Inter-OFL.txt'), ('JetBrains Mono', 'JetBrainsMono-OFL.txt')]) {
        final text = await rootBundle.loadString('packages/$package/fonts/$file');
        yield LicenseEntryWithLineBreaks(<String>[font], text);
      }
    });
  }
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
  /// Popovers, menus, toasts and the command palette.
  static List<BoxShadow> overlay(Brightness brightness) => <BoxShadow>[
    BoxShadow(
      color: Colors.black.withValues(alpha: brightness == Brightness.dark ? 0.5 : 0.16),
      blurRadius: 24,
      offset: const Offset(0, 8),
    ),
  ];

  /// Cards and panels raised slightly above the canvas.
  static List<BoxShadow> raised(Brightness brightness) => <BoxShadow>[
    BoxShadow(
      color: Colors.black.withValues(alpha: brightness == Brightness.dark ? 0.3 : 0.05),
      blurRadius: 3,
      offset: const Offset(0, 1),
    ),
  ];
}

/// Monospace stack used for code, SQL and data cells: the bundled font
/// first, then common system monospace fonts.
const List<String> hdsMonospaceFallback = <String>[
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
    required this.borderStrong,
    required this.textMuted,
    required this.textSubtle,
    required this.accent,
    required this.accentSoft,
    required this.selection,
    required this.hover,
    required this.success,
    required this.warning,
    required this.danger,
    required this.info,
    required this.nullValue,
    required this.gridStripe,
    required this.gridHeader,
    required this.chrome,
    required this.chromeBorder,
    required this.chromeText,
    required this.chromeMuted,
    required this.chromeHover,
    required this.chromeSelection,
    required this.sqlKeyword,
    required this.sqlString,
    required this.sqlNumber,
    required this.sqlComment,
    required this.sqlFunction,
  });

  /// Workbench background behind panels.
  final Color canvas;

  /// Panels, editors, grids and cards.
  final Color panel;

  /// Secondary surfaces: side panels, headers, inputs.
  final Color panelAlt;

  /// Hairline borders between surfaces.
  final Color border;

  /// Borders of inputs and controls.
  final Color borderStrong;

  /// Secondary text.
  final Color textMuted;

  /// Tertiary text: hints, captions, placeholders.
  final Color textSubtle;

  /// The single brand and action colour.
  final Color accent;

  /// Tinted background for selected and accented items.
  final Color accentSoft;

  /// Text and icons on an [accent] fill: white on the light theme's darker
  /// accent, near-black on the dark theme's lighter one, so both meet WCAG AA
  /// (4.5:1).
  Color get onAccent =>
      ThemeData.estimateBrightnessForColor(accent) == Brightness.light ? const Color(0xFF0B1220) : const Color(0xFFFFFFFF);

  /// Selected rows and items.
  final Color selection;

  /// Hovered rows and items.
  final Color hover;

  /// Success, healthy, connected.
  final Color success;

  /// Warnings and offline state.
  final Color warning;

  /// Errors and destructive actions.
  final Color danger;

  /// Neutral information.
  final Color info;

  /// NULL values in grids.
  final Color nullValue;

  /// Alternate grid rows.
  final Color gridStripe;

  /// Grid and table column headers.
  final Color gridHeader;

  /// Title bar (the app's menu and command bar) and navigation background.
  /// It follows the theme, so it sits naturally under the desktop's own
  /// window title bar (ADR-0058).
  final Color chrome;

  /// Borders on the chrome.
  final Color chromeBorder;

  /// Text on the chrome.
  final Color chromeText;

  /// Secondary text and icons on the chrome.
  final Color chromeMuted;

  /// Hovered items on the chrome.
  final Color chromeHover;

  /// The selected item on the chrome.
  final Color chromeSelection;

  final Color sqlKeyword;
  final Color sqlString;
  final Color sqlNumber;
  final Color sqlComment;
  final Color sqlFunction;

  static const HdsColors dark = HdsColors(
    canvas: Color(0xFF15171B),
    panel: Color(0xFF1C1F24),
    panelAlt: Color(0xFF181A1F),
    border: Color(0xFF2C3038),
    borderStrong: Color(0xFF3A3F49),
    textMuted: Color(0xFF969EAA),
    textSubtle: Color(0xFF89909A),
    accent: Color(0xFF6AA1FF),
    accentSoft: Color(0xFF1E2D4A),
    selection: Color(0xFF233556),
    hover: Color(0xFF242830),
    success: Color(0xFF4CB782),
    warning: Color(0xFFE5A54B),
    danger: Color(0xFFF0636B),
    info: Color(0xFF5AA9E6),
    nullValue: Color(0xFF8E96A3),
    gridStripe: Color(0xFF1F2228),
    gridHeader: Color(0xFF20232A),
    chrome: Color(0xFF0F1115),
    chromeBorder: Color(0xFF22262E),
    chromeText: Color(0xFFE3E7EE),
    chromeMuted: Color(0xFF8B93A1),
    chromeHover: Color(0xFF1B1F26),
    chromeSelection: Color(0xFF1E2A40),
    sqlKeyword: Color(0xFFCF8E6D),
    sqlString: Color(0xFF6AAB73),
    sqlNumber: Color(0xFF2AACB8),
    sqlComment: Color(0xFF878B90),
    sqlFunction: Color(0xFF56A8F5),
  );

  static const HdsColors light = HdsColors(
    canvas: Color(0xFFF4F5F7),
    panel: Color(0xFFFFFFFF),
    panelAlt: Color(0xFFF8F9FA),
    border: Color(0xFFE3E6EA),
    borderStrong: Color(0xFFCDD2D9),
    textMuted: Color(0xFF5D6977),
    textSubtle: Color(0xFF686F7B),
    accent: Color(0xFF2562E9),
    accentSoft: Color(0xFFE8F0FE),
    selection: Color(0xFFDCE7FD),
    hover: Color(0xFFEEF0F3),
    success: Color(0xFF137333),
    warning: Color(0xFFB45309),
    danger: Color(0xFFD62626),
    info: Color(0xFF0369A1),
    nullValue: Color(0xFF676F7C),
    gridStripe: Color(0xFFF9FAFB),
    gridHeader: Color(0xFFF3F4F6),
    chrome: Color(0xFFEDEFF2),
    chromeBorder: Color(0xFFD9DDE3),
    chromeText: Color(0xFF1B2230),
    chromeMuted: Color(0xFF566173),
    chromeHover: Color(0xFFE2E5EA),
    chromeSelection: Color(0xFFD6E2F8),
    sqlKeyword: Color(0xFF0033B3),
    sqlString: Color(0xFF067D17),
    sqlNumber: Color(0xFF1750EB),
    sqlComment: Color(0xFF6F6F6F),
    sqlFunction: Color(0xFF00627A),
  );

  @override
  HdsColors copyWith({
    Color? canvas,
    Color? panel,
    Color? panelAlt,
    Color? border,
    Color? borderStrong,
    Color? textMuted,
    Color? textSubtle,
    Color? accent,
    Color? accentSoft,
    Color? selection,
    Color? hover,
    Color? success,
    Color? warning,
    Color? danger,
    Color? info,
    Color? nullValue,
    Color? gridStripe,
    Color? gridHeader,
    Color? chrome,
    Color? chromeBorder,
    Color? chromeText,
    Color? chromeMuted,
    Color? chromeHover,
    Color? chromeSelection,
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
    borderStrong: borderStrong ?? this.borderStrong,
    textMuted: textMuted ?? this.textMuted,
    textSubtle: textSubtle ?? this.textSubtle,
    accent: accent ?? this.accent,
    accentSoft: accentSoft ?? this.accentSoft,
    selection: selection ?? this.selection,
    hover: hover ?? this.hover,
    success: success ?? this.success,
    warning: warning ?? this.warning,
    danger: danger ?? this.danger,
    info: info ?? this.info,
    nullValue: nullValue ?? this.nullValue,
    gridStripe: gridStripe ?? this.gridStripe,
    gridHeader: gridHeader ?? this.gridHeader,
    chrome: chrome ?? this.chrome,
    chromeBorder: chromeBorder ?? this.chromeBorder,
    chromeText: chromeText ?? this.chromeText,
    chromeMuted: chromeMuted ?? this.chromeMuted,
    chromeHover: chromeHover ?? this.chromeHover,
    chromeSelection: chromeSelection ?? this.chromeSelection,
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
      borderStrong: mix(borderStrong, other.borderStrong),
      textMuted: mix(textMuted, other.textMuted),
      textSubtle: mix(textSubtle, other.textSubtle),
      accent: mix(accent, other.accent),
      accentSoft: mix(accentSoft, other.accentSoft),
      selection: mix(selection, other.selection),
      hover: mix(hover, other.hover),
      success: mix(success, other.success),
      warning: mix(warning, other.warning),
      danger: mix(danger, other.danger),
      info: mix(info, other.info),
      nullValue: mix(nullValue, other.nullValue),
      gridStripe: mix(gridStripe, other.gridStripe),
      gridHeader: mix(gridHeader, other.gridHeader),
      chrome: mix(chrome, other.chrome),
      chromeBorder: mix(chromeBorder, other.chromeBorder),
      chromeText: mix(chromeText, other.chromeText),
      chromeMuted: mix(chromeMuted, other.chromeMuted),
      chromeHover: mix(chromeHover, other.chromeHover),
      chromeSelection: mix(chromeSelection, other.chromeSelection),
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
      borderStrong == other.borderStrong &&
      textMuted == other.textMuted &&
      textSubtle == other.textSubtle &&
      accent == other.accent &&
      accentSoft == other.accentSoft &&
      selection == other.selection &&
      hover == other.hover &&
      success == other.success &&
      warning == other.warning &&
      danger == other.danger &&
      info == other.info &&
      nullValue == other.nullValue &&
      gridStripe == other.gridStripe &&
      gridHeader == other.gridHeader &&
      chrome == other.chrome &&
      chromeBorder == other.chromeBorder &&
      chromeText == other.chromeText &&
      chromeMuted == other.chromeMuted &&
      chromeHover == other.chromeHover &&
      chromeSelection == other.chromeSelection &&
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
    borderStrong,
    textMuted,
    textSubtle,
    accent,
    accentSoft,
    selection,
    hover,
    success,
    warning,
    danger,
    info,
    nullValue,
    gridStripe,
    gridHeader,
    chrome,
    chromeBorder,
    chromeText,
    chromeMuted,
    chromeHover,
    chromeSelection,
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
  TextStyle get mono => Theme.of(this).textTheme.bodySmall!.copyWith(
    fontFamily: HdsFonts.mono,
    package: HdsFonts.package,
    fontFamilyFallback: hdsMonospaceFallback,
    fontSize: 12.5,
    height: 1.35,
  );
}
