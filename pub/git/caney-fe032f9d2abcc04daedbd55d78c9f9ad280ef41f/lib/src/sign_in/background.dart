import 'dart:math' as math;

import 'package:flutter/widgets.dart';

import 'svg.dart';

/// Contrast ratio of two opaque colours, as WCAG 2 defines it (1 to 21).
double contrastRatio(Color a, Color b) {
  final la = a.computeLuminance();
  final lb = b.computeLuminance();
  final hi = math.max(la, lb);
  final lo = math.min(la, lb);
  return (hi + 0.05) / (lo + 0.05);
}

/// Text over a panel of [surface] at [opacity] stays at [minimum] contrast whatever the background below is, from black to
/// white; the smallest opacity at or above [opacity] that does so (1 at most).
double panelOpacityFor({
  required Color surface,
  required Color text,
  required double opacity,
  double minimum = 4.5,
}) {
  var alpha = opacity.clamp(0.0, 1.0);
  while (alpha < 1) {
    var worst = double.infinity;
    for (final below in const [Color(0xFF000000), Color(0xFFFFFFFF)]) {
      final blended = Color.alphaBlend(surface.withValues(alpha: alpha), below);
      worst = math.min(worst, contrastRatio(text, blended));
    }
    if (worst >= minimum) return alpha;
    alpha = math.min(1.0, alpha + 0.01);
  }
  return 1;
}

/// How a sign-in screen's background is drawn, as data: one shape for every product.
///
/// The text never sits on the picture. It sits on a panel of the theme's surface colour, which [panelOpacityFor] raises as far as
/// 4.5:1 contrast needs against the lightest and the darkest picture alike. [scrim] and [tint] only shape the picture.
@immutable
class SignInBackground {
  const SignInBackground({
    this.image,
    this.svg,
    this.fit = BoxFit.cover,
    this.alignment = Alignment.center,
    this.scrim = 0.35,
    this.tint,
    this.gradient,
    this.panelOpacity = 0.92,
    this.label,
  }) : assert(image == null || svg == null, 'a picture or a drawing, not both'),
       assert(scrim >= 0 && scrim <= 1),
       assert(panelOpacity >= 0 && panelOpacity <= 1);

  /// A picture from the app's assets.
  SignInBackground.asset(
    String name, {
    String? package,
    this.fit = BoxFit.cover,
    this.alignment = Alignment.center,
    this.scrim = 0.35,
    this.tint,
    this.gradient,
    this.panelOpacity = 0.92,
    this.label,
  }) : image = AssetImage(name, package: package),
       svg = null;

  /// A picture at [uri]. On the web the page's content policy usually allows only its own origin: give an address on it.
  SignInBackground.network(
    Uri uri, {
    this.fit = BoxFit.cover,
    this.alignment = Alignment.center,
    this.scrim = 0.35,
    this.tint,
    this.gradient,
    this.panelOpacity = 0.92,
    this.label,
  }) : image = NetworkImage(uri.toString()),
       svg = null;

  /// A vector drawing from the app's assets, made in sentinel colours that [colours] replaces with the theme's (see [SignInSvg]).
  /// It scales to any window without a raster copy.
  SignInBackground.svgAsset(
    String name, {
    String? package,
    AssetBundle? bundle,
    Map<String, SignInColour> colours = const {},
    this.fit = BoxFit.cover,
    this.alignment = Alignment.center,
    this.scrim = 0.35,
    this.tint,
    this.gradient,
    this.panelOpacity = 0.92,
    this.label,
  }) : image = null,
       svg = SignInSvg.asset(
         name,
         package: package,
         bundle: bundle,
         colours: colours,
       );

  /// A vector drawing given as SVG text, recoloured as [SignInBackground.svgAsset] does.
  SignInBackground.svgString(
    String source, {
    Map<String, SignInColour> colours = const {},
    this.fit = BoxFit.cover,
    this.alignment = Alignment.center,
    this.scrim = 0.35,
    this.tint,
    this.gradient,
    this.panelOpacity = 0.92,
    this.label,
  }) : image = null,
       svg = SignInSvg.string(source, colours: colours);

  /// Colours alone, no picture.
  const SignInBackground.gradient(SignInGradient this.gradient, {this.label})
    : image = null,
      svg = null,
      fit = BoxFit.cover,
      alignment = Alignment.center,
      scrim = 0,
      tint = null,
      panelOpacity = 0.92;

  /// The picture; null draws only [gradient] (or the theme's background). At most one of [image] and [svg].
  final ImageProvider? image;

  /// The vector drawing, in place of [image].
  final SignInSvg? svg;

  /// Whether there is a picture of either kind.
  bool get hasPicture => image != null || svg != null;
  final BoxFit fit;
  final Alignment alignment;

  /// How far the picture is darkened in a dark theme, or lightened in a light one, 0 to 1.
  final double scrim;

  /// A colour laid over the picture, before the scrim.
  final Color? tint;

  /// Drawn under the picture, and alone while it loads, when it fails or when there is none.
  final SignInGradient? gradient;

  /// The panel's opacity before contrast raises it.
  final double panelOpacity;

  /// The picture's credit or title, drawn at the lower start corner on a small panel of the theme's surface that keeps 4.5:1
  /// contrast like the main panel. It gets at most [signInLabelMaxWidth] by [signInLabelMaxHeight] logical pixels and is left
  /// out when the window is too small for that to clear the sign-in panel.
  final Widget? label;
}

/// The widest the background's [SignInBackground.label] is drawn.
const double signInLabelMaxWidth = 320;

/// The tallest the background's [SignInBackground.label] is drawn.
const double signInLabelMaxHeight = 48;

/// Two or more colours for each brightness, top to bottom.
@immutable
class SignInGradient {
  const SignInGradient({required this.light, required this.dark});

  final List<Color> light;
  final List<Color> dark;

  LinearGradient of(Brightness brightness) => LinearGradient(
    begin: Alignment.topCenter,
    end: Alignment.bottomCenter,
    colors: brightness == Brightness.dark ? dark : light,
  );
}

/// Draws [background] behind [child]: gradient, then picture (faded in unless the person asked for reduced motion), tint, scrim.
class SignInBackdrop extends StatelessWidget {
  const SignInBackdrop({
    required this.background,
    required this.brightness,
    required this.base,
    required this.child,
    super.key,
  });

  final SignInBackground background;
  final Brightness brightness;

  /// The colour under everything, when there is no gradient.
  final Color base;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    final still = MediaQuery.maybeDisableAnimationsOf(context) ?? false;
    final image = background.image;
    final svg = background.svg;
    final tint = background.tint;
    final scrimColor =
        (brightness == Brightness.dark
                ? const Color(0xFF000000)
                : const Color(0xFFFFFFFF))
            .withValues(alpha: background.scrim);
    return Stack(
      fit: StackFit.passthrough,
      children: [
        Positioned.fill(
          child: DecoratedBox(
            decoration: BoxDecoration(
              color: base,
              gradient: background.gradient?.of(brightness),
            ),
          ),
        ),
        if (image != null)
          Positioned.fill(
            child: RepaintBoundary(
              child: Image(
                image: image,
                fit: background.fit,
                alignment: background.alignment,
                excludeFromSemantics: true,
                gaplessPlayback: true,
                frameBuilder: (context, child, frame, sync) {
                  if (still || sync) return child;
                  return AnimatedOpacity(
                    key: const ValueKey('sign-in-background-fade'),
                    opacity: frame == null ? 0 : 1,
                    duration: const Duration(milliseconds: 300),
                    child: child,
                  );
                },
                errorBuilder: (context, error, stack) =>
                    const SizedBox.shrink(),
              ),
            ),
          ),
        if (svg != null)
          Positioned.fill(
            child: RepaintBoundary(
              child: SignInSvgLayer(
                svg: svg,
                fit: background.fit,
                alignment: background.alignment,
              ),
            ),
          ),
        if (background.hasPicture && tint != null)
          Positioned.fill(child: ColoredBox(color: tint)),
        if (background.hasPicture && background.scrim > 0)
          Positioned.fill(child: ColoredBox(color: scrimColor)),
        child,
      ],
    );
  }
}
