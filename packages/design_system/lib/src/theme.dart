import 'package:material_ui/material_ui.dart';

import 'tokens.dart';

/// Builds the dense desktop theme for the given brightness.
///
/// Every Material component the app uses is mapped onto the design tokens:
/// compact 30 px controls, 4 px corners (no pills), hairline borders, the
/// bundled Inter typeface, and one accent colour. Screens should rely on
/// these themes rather than styling individual widgets.
ThemeData buildHdsTheme(Brightness brightness) {
  final dark = brightness == Brightness.dark;
  final c = dark ? HdsColors.dark : HdsColors.light;
  final onSurface = dark ? const Color(0xFFE6E9EF) : const Color(0xFF111827);
  final scheme = ColorScheme(
    brightness: brightness,
    primary: c.accent,
    onPrimary: c.onAccent,
    primaryContainer: c.accentSoft,
    onPrimaryContainer: c.accent,
    secondary: c.accent,
    onSecondary: c.onAccent,
    secondaryContainer: c.accentSoft,
    onSecondaryContainer: onSurface,
    error: c.danger,
    onError: Colors.white,
    surface: c.panel,
    onSurface: onSurface,
    onSurfaceVariant: c.textMuted,
    surfaceContainerLowest: c.canvas,
    surfaceContainerLow: c.panelAlt,
    surfaceContainer: c.panel,
    surfaceContainerHigh: c.panel,
    surfaceContainerHighest: c.hover,
    surfaceTint: Colors.transparent,
    outline: c.borderStrong,
    outlineVariant: c.border,
    shadow: Colors.black,
    inverseSurface: dark ? const Color(0xFFE6E9EF) : const Color(0xFF1F2937),
    onInverseSurface: dark ? const Color(0xFF111827) : Colors.white,
  );

  final radius = BorderRadius.circular(HdsRadius.sm);
  final shape = RoundedRectangleBorder(borderRadius: radius);
  const controlSize = Size(0, HdsSize.controlHeight);

  final base = ThemeData(
    useMaterial3: true,
    colorScheme: scheme,
    brightness: brightness,
    fontFamily: HdsFonts.sans,
    package: HdsFonts.package,
    visualDensity: VisualDensity.compact,
    materialTapTargetSize: MaterialTapTargetSize.shrinkWrap,
    splashFactory: NoSplash.splashFactory,
    highlightColor: Colors.transparent,
    hoverColor: c.hover,
    focusColor: c.accent.withValues(alpha: 0.12),
    scaffoldBackgroundColor: c.canvas,
    canvasColor: c.panel,
    cardColor: c.panel,
    dividerColor: c.border,
    disabledColor: c.textSubtle,
    extensions: <ThemeExtension<dynamic>>[c],
  );

  final text = base.textTheme.apply(bodyColor: onSurface, displayColor: onSurface);
  TextStyle size(TextStyle? s, double px, [FontWeight? w, double? spacing]) =>
      (s ?? const TextStyle()).copyWith(fontSize: px, fontWeight: w, height: 1.35, letterSpacing: spacing ?? 0);

  final labelStyle = TextStyle(fontSize: HdsType.small, color: c.textMuted, fontWeight: FontWeight.w500);
  OutlineInputBorder outline(Color color, [double width = 1]) => OutlineInputBorder(
    borderRadius: radius,
    borderSide: BorderSide(color: color, width: width),
  );

  return base.copyWith(
    textTheme: text.copyWith(
      displaySmall: size(text.displaySmall, 28, FontWeight.w600, -0.4),
      headlineMedium: size(text.headlineMedium, 24, FontWeight.w600, -0.3),
      headlineSmall: size(text.headlineSmall, HdsType.display, FontWeight.w600, -0.2),
      titleLarge: size(text.titleLarge, HdsType.headline, FontWeight.w600, -0.1),
      titleMedium: size(text.titleMedium, HdsType.title, FontWeight.w600),
      titleSmall: size(text.titleSmall, HdsType.body, FontWeight.w600),
      bodyLarge: size(text.bodyLarge, HdsType.bodyLarge),
      bodyMedium: size(text.bodyMedium, HdsType.body),
      bodySmall: size(text.bodySmall, HdsType.small),
      labelLarge: size(text.labelLarge, HdsType.body, FontWeight.w500),
      labelMedium: size(text.labelMedium, HdsType.small, FontWeight.w500),
      labelSmall: size(text.labelSmall, HdsType.caption, FontWeight.w600, 0.4),
    ),
    iconTheme: IconThemeData(size: HdsSize.iconMd, color: c.textMuted),
    dividerTheme: DividerThemeData(color: c.border, thickness: 1, space: 1),
    tooltipTheme: TooltipThemeData(
      waitDuration: const Duration(milliseconds: 450),
      padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 5),
      textStyle: const TextStyle(fontSize: 12, color: Colors.white, fontFamily: HdsFonts.sans, package: HdsFonts.package),
      decoration: BoxDecoration(color: const Color(0xFF1F2937), borderRadius: radius),
    ),
    inputDecorationTheme: InputDecorationTheme(
      isDense: true,
      filled: true,
      fillColor: c.panel,
      hoverColor: Colors.transparent,
      contentPadding: const EdgeInsets.symmetric(horizontal: 10, vertical: 9),
      floatingLabelBehavior: FloatingLabelBehavior.always,
      labelStyle: labelStyle,
      floatingLabelStyle: labelStyle,
      hintStyle: TextStyle(fontSize: HdsType.body, color: c.textSubtle, fontFamily: HdsFonts.sans, package: HdsFonts.package),
      helperStyle: TextStyle(fontSize: HdsType.caption, color: c.textMuted, fontFamily: HdsFonts.sans, package: HdsFonts.package),
      errorStyle: TextStyle(fontSize: HdsType.caption, color: c.danger, fontFamily: HdsFonts.sans, package: HdsFonts.package),
      prefixIconColor: c.textMuted,
      suffixIconColor: c.textMuted,
      border: outline(c.borderStrong),
      enabledBorder: outline(c.borderStrong),
      disabledBorder: outline(c.border),
      focusedBorder: outline(c.accent, 1.5),
      errorBorder: outline(c.danger),
      focusedErrorBorder: outline(c.danger, 1.5),
    ),
    dropdownMenuTheme: DropdownMenuThemeData(
      textStyle: TextStyle(fontSize: HdsType.body, color: onSurface, fontFamily: HdsFonts.sans, package: HdsFonts.package),
      menuStyle: MenuStyle(
        backgroundColor: WidgetStatePropertyAll(c.panel),
        surfaceTintColor: const WidgetStatePropertyAll(Colors.transparent),
        side: WidgetStatePropertyAll(BorderSide(color: c.border)),
        shape: WidgetStatePropertyAll(RoundedRectangleBorder(borderRadius: BorderRadius.circular(HdsRadius.md))),
      ),
    ),
    filledButtonTheme: FilledButtonThemeData(
      style: FilledButton.styleFrom(
        // Standard density keeps the configured height: the theme's compact
        // density would take 8 px off, below the 24 px WCAG target size.
        visualDensity: VisualDensity.standard,
        minimumSize: controlSize,
        padding: const EdgeInsets.symmetric(horizontal: 14),
        shape: shape,
        elevation: 0,
        textStyle: const TextStyle(
          fontSize: HdsType.body,
          fontWeight: FontWeight.w600,
          fontFamily: HdsFonts.sans,
          package: HdsFonts.package,
        ),
      ),
    ),
    elevatedButtonTheme: ElevatedButtonThemeData(
      style: ElevatedButton.styleFrom(
        visualDensity: VisualDensity.standard,
        minimumSize: controlSize,
        shape: shape,
        elevation: 0,
        backgroundColor: c.panel,
      ),
    ),
    outlinedButtonTheme: OutlinedButtonThemeData(
      style: OutlinedButton.styleFrom(
        visualDensity: VisualDensity.standard,
        minimumSize: controlSize,
        padding: const EdgeInsets.symmetric(horizontal: 12),
        foregroundColor: onSurface,
        backgroundColor: c.panel,
        side: BorderSide(color: c.borderStrong),
        shape: shape,
        textStyle: const TextStyle(
          fontSize: HdsType.body,
          fontWeight: FontWeight.w500,
          fontFamily: HdsFonts.sans,
          package: HdsFonts.package,
        ),
      ),
    ),
    textButtonTheme: TextButtonThemeData(
      style: TextButton.styleFrom(
        visualDensity: VisualDensity.standard,
        minimumSize: const Size(0, 28),
        padding: const EdgeInsets.symmetric(horizontal: 10),
        shape: shape,
        textStyle: const TextStyle(
          fontSize: HdsType.body,
          fontWeight: FontWeight.w500,
          fontFamily: HdsFonts.sans,
          package: HdsFonts.package,
        ),
      ),
    ),
    iconButtonTheme: IconButtonThemeData(
      style: IconButton.styleFrom(
        minimumSize: const Size(28, 28),
        padding: const EdgeInsets.all(4),
        iconSize: HdsSize.iconMd,
        shape: shape,
        foregroundColor: c.textMuted,
      ),
    ),
    segmentedButtonTheme: SegmentedButtonThemeData(
      style: ButtonStyle(
        visualDensity: const VisualDensity(horizontal: -2, vertical: -3),
        minimumSize: const WidgetStatePropertyAll(Size(0, 28)),
        padding: const WidgetStatePropertyAll(EdgeInsets.symmetric(horizontal: 12)),
        shape: WidgetStatePropertyAll(shape),
        side: WidgetStatePropertyAll(BorderSide(color: c.borderStrong)),
        textStyle: const WidgetStatePropertyAll(
          TextStyle(fontSize: HdsType.body, fontWeight: FontWeight.w500, fontFamily: HdsFonts.sans, package: HdsFonts.package),
        ),
        backgroundColor: WidgetStateProperty.resolveWith((Set<WidgetState> s) => s.contains(WidgetState.selected) ? c.accentSoft : c.panel),
        foregroundColor: WidgetStateProperty.resolveWith((Set<WidgetState> s) => s.contains(WidgetState.selected) ? c.accent : onSurface),
        iconColor: WidgetStateProperty.resolveWith((Set<WidgetState> s) => s.contains(WidgetState.selected) ? c.accent : c.textMuted),
      ),
      selectedIcon: const Icon(Icons.check, size: 14),
    ),
    switchTheme: SwitchThemeData(
      materialTapTargetSize: MaterialTapTargetSize.shrinkWrap,
      thumbColor: WidgetStateProperty.resolveWith((Set<WidgetState> s) {
        if (s.contains(WidgetState.disabled)) {
          return c.textSubtle;
        }
        return s.contains(WidgetState.selected) ? Colors.white : (dark ? const Color(0xFFB8BFCB) : Colors.white);
      }),
      trackColor: WidgetStateProperty.resolveWith(
        (Set<WidgetState> s) => s.contains(WidgetState.selected) ? c.accent : (dark ? const Color(0xFF3A3F49) : const Color(0xFFD1D5DB)),
      ),
      trackOutlineColor: const WidgetStatePropertyAll(Colors.transparent),
      thumbIcon: const WidgetStatePropertyAll(Icon(null)),
    ),
    checkboxTheme: CheckboxThemeData(
      materialTapTargetSize: MaterialTapTargetSize.shrinkWrap,
      visualDensity: VisualDensity.compact,
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(3)),
      side: BorderSide(color: c.borderStrong, width: 1.5),
    ),
    radioTheme: const RadioThemeData(materialTapTargetSize: MaterialTapTargetSize.shrinkWrap, visualDensity: VisualDensity.compact),
    chipTheme: ChipThemeData(
      backgroundColor: c.panelAlt,
      selectedColor: c.accentSoft,
      side: BorderSide(color: c.border),
      shape: shape,
      labelStyle: TextStyle(fontSize: HdsType.small, color: onSurface, fontFamily: HdsFonts.sans, package: HdsFonts.package),
      padding: const EdgeInsets.symmetric(horizontal: 4),
      labelPadding: const EdgeInsets.symmetric(horizontal: 4),
    ),
    listTileTheme: ListTileThemeData(
      dense: true,
      visualDensity: VisualDensity.compact,
      contentPadding: const EdgeInsets.symmetric(horizontal: 12),
      minVerticalPadding: 4,
      horizontalTitleGap: 10,
      iconColor: c.textMuted,
      selectedColor: onSurface,
      selectedTileColor: c.selection,
      shape: shape,
      titleTextStyle: TextStyle(fontSize: HdsType.body, color: onSurface, fontFamily: HdsFonts.sans, package: HdsFonts.package),
      subtitleTextStyle: TextStyle(fontSize: HdsType.small, color: c.textMuted, fontFamily: HdsFonts.sans, package: HdsFonts.package),
    ),
    tabBarTheme: TabBarThemeData(
      labelColor: onSurface,
      unselectedLabelColor: c.textMuted,
      indicatorColor: c.accent,
      dividerColor: c.border,
      labelStyle: const TextStyle(
        fontSize: HdsType.body,
        fontWeight: FontWeight.w600,
        fontFamily: HdsFonts.sans,
        package: HdsFonts.package,
      ),
      unselectedLabelStyle: const TextStyle(
        fontSize: HdsType.body,
        fontWeight: FontWeight.w500,
        fontFamily: HdsFonts.sans,
        package: HdsFonts.package,
      ),
      indicatorSize: TabBarIndicatorSize.label,
    ),
    cardTheme: CardThemeData(
      color: c.panel,
      elevation: 0,
      margin: EdgeInsets.zero,
      surfaceTintColor: Colors.transparent,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(HdsRadius.md),
        side: BorderSide(color: c.border),
      ),
    ),
    dialogTheme: DialogThemeData(
      backgroundColor: c.panel,
      surfaceTintColor: Colors.transparent,
      elevation: 0,
      shadowColor: Colors.black,
      titleTextStyle: TextStyle(
        fontSize: HdsType.headline,
        fontWeight: FontWeight.w600,
        color: onSurface,
        fontFamily: HdsFonts.sans,
        package: HdsFonts.package,
      ),
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(HdsRadius.lg),
        side: BorderSide(color: c.border),
      ),
    ),
    popupMenuTheme: PopupMenuThemeData(
      color: c.panel,
      surfaceTintColor: Colors.transparent,
      elevation: 6,
      shadowColor: Colors.black.withValues(alpha: 0.4),
      menuPadding: const EdgeInsets.symmetric(vertical: 4),
      textStyle: TextStyle(fontSize: HdsType.body, color: onSurface, fontFamily: HdsFonts.sans, package: HdsFonts.package),
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(HdsRadius.md),
        side: BorderSide(color: c.border),
      ),
    ),
    menuTheme: MenuThemeData(
      style: MenuStyle(
        backgroundColor: WidgetStatePropertyAll(c.panel),
        surfaceTintColor: const WidgetStatePropertyAll(Colors.transparent),
        elevation: const WidgetStatePropertyAll(6),
        shadowColor: WidgetStatePropertyAll(Colors.black.withValues(alpha: 0.4)),
        side: WidgetStatePropertyAll(BorderSide(color: c.border)),
        shape: WidgetStatePropertyAll(RoundedRectangleBorder(borderRadius: BorderRadius.circular(HdsRadius.md))),
        padding: const WidgetStatePropertyAll(EdgeInsets.symmetric(vertical: 4)),
      ),
    ),
    menuButtonTheme: MenuButtonThemeData(
      style: ButtonStyle(
        visualDensity: VisualDensity.standard,
        minimumSize: const WidgetStatePropertyAll(Size(180, 30)),
        padding: const WidgetStatePropertyAll(EdgeInsets.symmetric(horizontal: 12)),
        textStyle: const WidgetStatePropertyAll(TextStyle(fontSize: HdsType.body, fontFamily: HdsFonts.sans, package: HdsFonts.package)),
        shape: WidgetStatePropertyAll(shape),
      ),
    ),
    scrollbarTheme: ScrollbarThemeData(
      thickness: const WidgetStatePropertyAll(8),
      radius: const Radius.circular(4),
      thumbColor: WidgetStatePropertyAll(c.textMuted.withValues(alpha: 0.35)),
    ),
    progressIndicatorTheme: ProgressIndicatorThemeData(
      color: c.accent,
      linearTrackColor: c.accentSoft,
      circularTrackColor: Colors.transparent,
    ),
    badgeTheme: BadgeThemeData(
      backgroundColor: c.accent,
      textColor: c.onAccent,
      textStyle: const TextStyle(fontSize: 10, fontWeight: FontWeight.w600, fontFamily: HdsFonts.sans, package: HdsFonts.package),
    ),
    navigationBarTheme: NavigationBarThemeData(
      backgroundColor: c.panel,
      indicatorColor: c.accentSoft,
      surfaceTintColor: Colors.transparent,
    ),
    snackBarTheme: SnackBarThemeData(
      behavior: SnackBarBehavior.floating,
      width: 460,
      elevation: 8,
      backgroundColor: dark ? const Color(0xFF262A31) : const Color(0xFF1F2937),
      contentTextStyle: const TextStyle(color: Colors.white, fontSize: HdsType.body, fontFamily: HdsFonts.sans, package: HdsFonts.package),
      actionTextColor: dark ? c.accent : const Color(0xFF93C5FD),
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(HdsRadius.md)),
    ),
  );
}
