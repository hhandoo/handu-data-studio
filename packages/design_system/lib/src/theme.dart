import 'package:material_ui/material_ui.dart';

import 'tokens.dart';

/// Builds the dense desktop theme for the given brightness.
ThemeData buildHdsTheme(Brightness brightness) {
  final dark = brightness == Brightness.dark;
  final c = dark ? HdsColors.dark : HdsColors.light;
  final onSurface = dark ? const Color(0xFFDFE1E5) : const Color(0xFF1E1F22);
  final scheme = ColorScheme(
    brightness: brightness,
    primary: c.accent,
    onPrimary: Colors.white,
    secondary: c.accent,
    onSecondary: Colors.white,
    error: c.danger,
    onError: Colors.white,
    surface: c.panel,
    onSurface: onSurface,
    surfaceContainerLowest: c.canvas,
    surfaceContainerLow: c.panelAlt,
    surfaceContainer: c.panel,
    surfaceContainerHigh: c.hover,
    outline: c.border,
    outlineVariant: c.border,
  );

  final base = ThemeData(
    useMaterial3: true,
    colorScheme: scheme,
    brightness: brightness,
    visualDensity: VisualDensity.compact,
    materialTapTargetSize: MaterialTapTargetSize.shrinkWrap,
    splashFactory: NoSplash.splashFactory,
    scaffoldBackgroundColor: c.canvas,
    canvasColor: c.panel,
    dividerColor: c.border,
    extensions: <ThemeExtension<dynamic>>[c],
  );

  final text = base.textTheme.apply(bodyColor: onSurface, displayColor: onSurface);
  TextStyle size(TextStyle? s, double px, [FontWeight? w]) => (s ?? const TextStyle()).copyWith(fontSize: px, fontWeight: w, height: 1.3);

  return base.copyWith(
    textTheme: text.copyWith(
      headlineSmall: size(text.headlineSmall, HdsType.display, FontWeight.w600),
      titleLarge: size(text.titleLarge, HdsType.headline, FontWeight.w600),
      titleMedium: size(text.titleMedium, HdsType.title, FontWeight.w600),
      titleSmall: size(text.titleSmall, HdsType.body, FontWeight.w600),
      bodyLarge: size(text.bodyLarge, HdsType.bodyLarge),
      bodyMedium: size(text.bodyMedium, HdsType.body),
      bodySmall: size(text.bodySmall, HdsType.small),
      labelLarge: size(text.labelLarge, HdsType.body, FontWeight.w500),
      labelMedium: size(text.labelMedium, HdsType.small, FontWeight.w500),
      labelSmall: size(text.labelSmall, HdsType.caption, FontWeight.w500),
    ),
    dividerTheme: DividerThemeData(color: c.border, thickness: 1, space: 1),
    tooltipTheme: TooltipThemeData(
      waitDuration: const Duration(milliseconds: 500),
      textStyle: TextStyle(fontSize: 12, color: dark ? onSurface : Colors.white),
      decoration: BoxDecoration(
        color: dark ? const Color(0xFF3C3F41) : const Color(0xFF2B2D30),
        borderRadius: BorderRadius.circular(HdsSize.radius),
        border: Border.all(color: c.border),
      ),
    ),
    inputDecorationTheme: InputDecorationTheme(
      isDense: true,
      filled: true,
      fillColor: c.panelAlt,
      contentPadding: const EdgeInsets.symmetric(horizontal: 8, vertical: 8),
      border: OutlineInputBorder(
        borderRadius: BorderRadius.circular(HdsSize.radius),
        borderSide: BorderSide(color: c.border),
      ),
      enabledBorder: OutlineInputBorder(
        borderRadius: BorderRadius.circular(HdsSize.radius),
        borderSide: BorderSide(color: c.border),
      ),
      focusedBorder: OutlineInputBorder(
        borderRadius: BorderRadius.circular(HdsSize.radius),
        borderSide: BorderSide(color: c.accent, width: 1.5),
      ),
    ),
    filledButtonTheme: FilledButtonThemeData(
      style: FilledButton.styleFrom(
        minimumSize: const Size(0, 30),
        padding: const EdgeInsets.symmetric(horizontal: 14),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(HdsSize.radius)),
        textStyle: const TextStyle(fontSize: 13, fontWeight: FontWeight.w500),
      ),
    ),
    outlinedButtonTheme: OutlinedButtonThemeData(
      style: OutlinedButton.styleFrom(
        minimumSize: const Size(0, 30),
        padding: const EdgeInsets.symmetric(horizontal: 14),
        side: BorderSide(color: c.border),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(HdsSize.radius)),
        textStyle: const TextStyle(fontSize: 13),
      ),
    ),
    textButtonTheme: TextButtonThemeData(
      style: TextButton.styleFrom(
        minimumSize: const Size(0, 28),
        padding: const EdgeInsets.symmetric(horizontal: 10),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(HdsSize.radius)),
        textStyle: const TextStyle(fontSize: 13),
      ),
    ),
    dialogTheme: DialogThemeData(
      backgroundColor: c.panel,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(HdsRadius.md),
        side: BorderSide(color: c.border),
      ),
    ),
    menuTheme: MenuThemeData(
      style: MenuStyle(
        backgroundColor: WidgetStatePropertyAll(c.panel),
        side: WidgetStatePropertyAll(BorderSide(color: c.border)),
        padding: const WidgetStatePropertyAll(EdgeInsets.symmetric(vertical: 4)),
      ),
    ),
    scrollbarTheme: ScrollbarThemeData(
      thickness: const WidgetStatePropertyAll(8),
      thumbColor: WidgetStatePropertyAll(c.textMuted.withValues(alpha: 0.35)),
    ),
    snackBarTheme: SnackBarThemeData(
      behavior: SnackBarBehavior.floating,
      width: 480,
      backgroundColor: dark ? const Color(0xFF3C3F41) : const Color(0xFF2B2D30),
      contentTextStyle: const TextStyle(color: Colors.white, fontSize: 13),
    ),
  );
}
