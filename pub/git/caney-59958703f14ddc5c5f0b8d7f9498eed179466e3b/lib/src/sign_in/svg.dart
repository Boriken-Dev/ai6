import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter_svg/flutter_svg.dart';
import 'package:material_ui/material_ui.dart';

/// A theme colour, read from the colour scheme when the drawing is painted.
typedef SignInColour = Color Function(ColorScheme scheme);

/// A vector background as data: the drawing, and which of its colours the theme replaces.
///
/// The drawing is made in sentinel colours (`#a00001`, `#a00002`, ...). Each key of [colours] is one sentinel and its value reads the
/// replacement from the theme's [ColorScheme], so one drawing serves light and dark. A colour the drawing uses that is not a key
/// stays as drawn.
@immutable
class SignInSvg {
  /// The drawing in the asset [name] (in [package], when it is another package's), read from [bundle] or the surrounding bundle.
  const SignInSvg.asset(
    String name, {
    this.package,
    this.bundle,
    this.colours = const {},
  }) : asset = name,
       source = null;

  /// The drawing in [source], SVG text.
  const SignInSvg.string(String this.source, {this.colours = const {}})
    : asset = null,
      package = null,
      bundle = null;

  final String? asset;
  final String? package;
  final AssetBundle? bundle;
  final String? source;

  /// Sentinel colour, as `#rrggbb`, to the theme colour that replaces it.
  final Map<String, SignInColour> colours;

  /// The asset's key in a bundle.
  String? get assetKey => asset == null
      ? null
      : (package == null ? asset : 'packages/$package/$asset');

  /// [colours] read from [scheme].
  Map<String, Color> resolve(ColorScheme scheme) => {
    for (final entry in colours.entries) entry.key: entry.value(scheme),
  };
}

String _hex(Color color) =>
    '#${(color.toARGB32() & 0xFFFFFF).toRadixString(16).padLeft(6, '0')}';

/// [svg] with each sentinel in [colours] replaced by its colour, as `#rrggbb`, in one pass: a replacement is never replaced again.
/// Sentinels match whatever their case, and not as the start of a longer hex value.
String recolourSvg(String svg, Map<String, Color> colours) {
  if (colours.isEmpty) return svg;
  final byKey = {
    for (final entry in colours.entries)
      entry.key.toLowerCase(): _hex(entry.value),
  };
  final pattern = RegExp(
    '(?:${byKey.keys.map(RegExp.escape).join('|')})(?![0-9a-fA-F])',
    caseSensitive: false,
  );
  return svg.replaceAllMapped(pattern, (m) => byKey[m[0]!.toLowerCase()]!);
}

/// Draws a [SignInSvg] in the theme's colours.
///
/// The text is recoloured once per distinct set of resolved colours (a theme change), never per frame; a rebuild with the same
/// colours reuses the string and so the picture. An asset fades in when it loads, unless the person asked for reduced motion. A
/// drawing that cannot be read or parsed paints nothing, and the gradient under it shows.
class SignInSvgLayer extends StatefulWidget {
  const SignInSvgLayer({
    required this.svg,
    required this.fit,
    required this.alignment,
    super.key,
  });

  final SignInSvg svg;
  final BoxFit fit;
  final Alignment alignment;

  @override
  State<SignInSvgLayer> createState() => _SignInSvgLayerState();
}

class _SignInSvgLayerState extends State<SignInSvgLayer> {
  String? _text;
  Object? _loadedFor;
  Map<String, Color>? _resolved;
  String? _coloured;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _load();
  }

  @override
  void didUpdateWidget(SignInSvgLayer old) {
    super.didUpdateWidget(old);
    _load();
  }

  void _load() {
    final svg = widget.svg;
    final source = svg.source;
    if (source != null) {
      if (_loadedFor != source) {
        _loadedFor = source;
        _text = source;
        _coloured = null;
      }
      return;
    }
    final bundle = svg.bundle ?? DefaultAssetBundle.of(context);
    final key = svg.assetKey!;
    final identity = (bundle, key);
    if (_loadedFor == identity) return;
    _loadedFor = identity;
    _text = null;
    _coloured = null;
    unawaited(
      bundle
          .loadString(key)
          .then((text) {
            if (!mounted || _loadedFor != identity) return;
            setState(() => _text = text);
          })
          .catchError((Object _) {}),
    );
  }

  @override
  Widget build(BuildContext context) {
    final text = _text;
    if (text == null) return const SizedBox.shrink();
    final resolved = widget.svg.resolve(Theme.of(context).colorScheme);
    if (_coloured == null || !mapEquals(_resolved, resolved)) {
      _resolved = resolved;
      _coloured = recolourSvg(text, resolved);
    }
    final still = MediaQuery.maybeDisableAnimationsOf(context) ?? false;
    final picture = SvgPicture.string(
      _coloured!,
      fit: widget.fit,
      alignment: widget.alignment,
      excludeFromSemantics: true,
      errorBuilder: (context, error, stack) => const SizedBox.shrink(),
    );
    if (still || widget.svg.source != null) return picture;
    return TweenAnimationBuilder<double>(
      key: const ValueKey('sign-in-background-fade'),
      tween: Tween(begin: 0, end: 1),
      duration: const Duration(milliseconds: 300),
      builder: (context, opacity, child) =>
          Opacity(opacity: opacity, child: child),
      child: picture,
    );
  }
}
