import 'package:design_system/design_system.dart';
import 'package:material_ui/material_ui.dart';

/// The product's name as shown to people (ADR-0055).
const String productName = 'handuFORGE';

/// The brand's blue, taken from the logo's server-room light, for "FORGE"
/// and the splash's spinner on dark surfaces (ADR-0058).
const Color brandBlue = Color(0xFF5AA7F0);

/// The logo's deep blue, with enough contrast on light surfaces (about 6.5:1
/// on white), for "FORGE" on a light title bar.
const Color brandBlueDeep = Color(0xFF0F5A9E);

/// The night blue behind the logo on the splash screen.
const Color brandNight = Color(0xFF070D1A);

/// The product logo (the shield), drawn from the app's own assets.
class BrandLogo extends StatelessWidget {
  const BrandLogo({super.key, this.size = 24});

  final double size;

  @override
  Widget build(BuildContext context) {
    final dpr = MediaQuery.maybeDevicePixelRatioOf(context) ?? 1;
    // The smallest asset that is still sharp at this size and screen density.
    final px = size * dpr;
    final asset = px <= 64
        ? 'assets/brand/handuforge-64.png'
        : px <= 128
        ? 'assets/brand/handuforge-128.png'
        : 'assets/brand/handuforge-512.png';
    return Image.asset(
      asset,
      width: size,
      height: size,
      filterQuality: FilterQuality.medium,
      excludeFromSemantics: true,
      // A missing asset never breaks the frame around it.
      errorBuilder: (BuildContext context, Object error, StackTrace? stack) => SizedBox.square(dimension: size),
    );
  }
}

/// "handu" and "FORGE", the product's wordmark.
class BrandWordmark extends StatelessWidget {
  const BrandWordmark({super.key, this.fontSize = HdsType.body, this.color, this.forgeColor});

  final double fontSize;

  /// Colour of "handu"; defaults to the title-bar text colour.
  final Color? color;

  /// Colour of "FORGE"; defaults to the brand blue that reads on the title bar.
  final Color? forgeColor;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    // Pick the blue by what the title bar is: light or dark with the theme.
    final dark = ThemeData.estimateBrightnessForColor(c.chrome) == Brightness.dark;
    return Text.rich(
      TextSpan(
        children: <InlineSpan>[
          TextSpan(
            text: 'handu',
            style: TextStyle(color: color ?? c.chromeText, fontWeight: FontWeight.w600),
          ),
          TextSpan(
            text: 'FORGE',
            style: TextStyle(
              color: forgeColor ?? (dark ? brandBlue : brandBlueDeep),
              fontWeight: FontWeight.w800,
              letterSpacing: fontSize * 0.04,
            ),
          ),
        ],
      ),
      semanticsLabel: productName,
      maxLines: 1,
      style: TextStyle(fontSize: fontSize, height: 1.1),
    );
  }
}

/// The running version in a small outlined badge, as "v0.2.0".
class VersionBadge extends StatelessWidget {
  const VersionBadge({super.key, required this.version, this.color, this.borderColor});

  final String version;
  final Color? color;
  final Color? borderColor;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    return Semantics(
      label: 'Version $version',
      child: ExcludeSemantics(
        child: Container(
          key: const ValueKey<String>('version-badge'),
          padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 1),
          decoration: BoxDecoration(
            borderRadius: BorderRadius.circular(HdsRadius.sm),
            border: Border.all(color: borderColor ?? c.chromeBorder),
          ),
          child: Text(
            'v$version',
            maxLines: 1,
            style: TextStyle(fontSize: HdsType.caption, color: color ?? c.chromeMuted, height: 1.3),
          ),
        ),
      ),
    );
  }
}

/// The start-up screen: the logo, the wordmark, the version and a spinner,
/// on the brand's night blue in both themes. It is shown only while the
/// engine really starts; nothing here waits for show.
class SplashView extends StatefulWidget {
  const SplashView({super.key, required this.version, this.titleBar, this.status = 'Starting…'});

  final String version;

  /// The window's own title bar (with its buttons), when it has one.
  final Widget? titleBar;
  final String status;

  @override
  State<SplashView> createState() => _SplashViewState();
}

class _SplashViewState extends State<SplashView> with SingleTickerProviderStateMixin {
  late final AnimationController _enter = AnimationController(vsync: this, duration: const Duration(milliseconds: 700))..forward();

  @override
  void dispose() {
    _enter.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final logoIn = CurvedAnimation(
      parent: _enter,
      curve: const Interval(0, 0.8, curve: Curves.easeOutBack),
    );
    final textIn = CurvedAnimation(
      parent: _enter,
      curve: const Interval(0.3, 1, curve: Curves.easeOut),
    );
    return ColoredBox(
      key: const ValueKey<String>('splash'),
      color: brandNight,
      child: Column(
        children: <Widget>[
          ?widget.titleBar,
          Expanded(
            child: DecoratedBox(
              decoration: const BoxDecoration(gradient: RadialGradient(radius: 0.9, colors: <Color>[Color(0xFF162B4D), brandNight])),
              child: Column(
                children: <Widget>[
                  Expanded(
                    child: Center(
                      child: SingleChildScrollView(
                        child: Column(
                          mainAxisSize: MainAxisSize.min,
                          children: <Widget>[
                            ScaleTransition(
                              scale: Tween<double>(begin: 0.85, end: 1).animate(logoIn),
                              child: FadeTransition(
                                opacity: _enter.drive(CurveTween(curve: const Interval(0, 0.5))),
                                // A soft blue halo behind the shield.
                                child: Container(
                                  width: 220,
                                  height: 220,
                                  alignment: Alignment.center,
                                  decoration: BoxDecoration(
                                    gradient: RadialGradient(
                                      colors: <Color>[brandBlue.withValues(alpha: 0.22), brandBlue.withValues(alpha: 0)],
                                    ),
                                  ),
                                  child: const BrandLogo(size: 148),
                                ),
                              ),
                            ),
                            const SizedBox(height: HdsSpace.lg),
                            FadeTransition(
                              opacity: textIn,
                              child: Column(
                                children: <Widget>[
                                  const BrandWordmark(fontSize: 34, color: Colors.white, forgeColor: brandBlue),
                                  const SizedBox(height: HdsSpace.sm),
                                  Text(
                                    'Model. Connect. Explore.',
                                    style: TextStyle(
                                      color: Colors.white.withValues(alpha: 0.72),
                                      fontSize: HdsType.body,
                                      letterSpacing: 0.4,
                                    ),
                                  ),
                                  const SizedBox(height: HdsSpace.xl),
                                  Row(
                                    mainAxisSize: MainAxisSize.min,
                                    children: <Widget>[
                                      const HdsSpinner(size: 18, strokeWidth: 2, color: brandBlue, semanticsLabel: null),
                                      const SizedBox(width: HdsSpace.md),
                                      Text(
                                        widget.status,
                                        key: const ValueKey<String>('splash-status'),
                                        style: TextStyle(color: Colors.white.withValues(alpha: 0.8), fontSize: HdsType.body),
                                      ),
                                    ],
                                  ),
                                ],
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),
                  ),
                  Padding(
                    padding: const EdgeInsets.only(bottom: HdsSpace.lg),
                    child: VersionBadge(
                      version: widget.version,
                      color: Colors.white.withValues(alpha: 0.7),
                      borderColor: Colors.white.withValues(alpha: 0.2),
                    ),
                  ),
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }
}
