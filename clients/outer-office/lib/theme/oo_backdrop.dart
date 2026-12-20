import 'dart:async';

import 'package:caney/sign_in.dart' show recolourSvg;
import 'package:flutter/services.dart' show rootBundle;
import 'package:flutter_svg/flutter_svg.dart';
import 'package:material_ui/material_ui.dart';

import 'oo_tokens.dart';

/// The drawing every theme's wallpaper is, and its label's text as outlines.
const ooWallpaperAsset = 'assets/backdrops/wallpaper.svg';
const ooWallpaperLabelAsset = 'assets/backdrops/wallpaper-label.svg';

/// The size the label's outlines are drawn in.
const _labelText = Size(229, 21);

/// The colours the drawings are made in, each with the colour [wallpaper] paints in its place.
Map<String, Color> ooWallpaperColours(OoWallpaper wallpaper) => {
  '#a00001': wallpaper.centre,
  '#a00002': wallpaper.middle,
  '#a00003': wallpaper.edge,
  '#a00004': wallpaper.grid,
  '#a00005': wallpaper.circle,
  '#a00006': wallpaper.line,
  '#a00007': wallpaper.ring,
  '#a00008': wallpaper.dot,
  '#a00009': wallpaper.label,
};

/// The drawings already loaded: a page opened later paints at once.
final _loaded = <String, String>{};

/// The drawing [asset] in [wallpaper]'s colours; nothing until it has loaded, or if it cannot,
/// and the page's own background shows.
class _Drawing extends StatefulWidget {
  const _Drawing(this.asset, this.colours, {required this.fit});

  final String asset;

  /// Each colour the drawing is made in, with the colour painted in its place.
  final Map<String, Color> colours;
  final BoxFit fit;

  @override
  State<_Drawing> createState() => _DrawingState();
}

class _DrawingState extends State<_Drawing> {
  @override
  void initState() {
    super.initState();
    if (_loaded.containsKey(widget.asset)) return;
    unawaited(
      rootBundle
          .loadString(widget.asset)
          .then((svg) {
            _loaded[widget.asset] = svg;
            if (mounted) setState(() {});
          })
          .catchError((Object _) {}),
    );
  }

  @override
  Widget build(BuildContext context) {
    final svg = _loaded[widget.asset];
    if (svg == null) return const SizedBox.shrink();
    return SvgPicture.string(
      recolourSvg(svg, widget.colours),
      fit: widget.fit,
      excludeFromSemantics: true,
    );
  }
}

/// The theme's wallpaper behind [child], which sits on a `surface` panel at
/// [ooArtPanelOpacity] so text over it keeps its contrast.
///
/// Only for the sign-in page, the Overview header and empty states: never behind tables,
/// terminals, Run pages, dialogs, green ink, briefings or the chat. Paints only the panel
/// when the theme has no wallpaper, it is turned off, or high contrast is on.
class OoBackdrop extends StatelessWidget {
  const OoBackdrop({
    required this.child,
    this.padding = const EdgeInsets.all(24),
    this.alignment,
    super.key,
  });

  final Widget child;

  /// Around the panel, where the wallpaper shows when there is one.
  final EdgeInsets padding;

  /// Where the panel sits at its own size; without one it fills the space it is given.
  final AlignmentGeometry? alignment;

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    final panel = DecoratedBox(
      decoration: BoxDecoration(
        color: tokens.surface.withValues(alpha: ooArtPanelOpacity),
        borderRadius: BorderRadius.circular(12),
        border: Border.all(color: tokens.border),
      ),
      child: child,
    );
    final framed = Padding(
      padding: padding,
      child: alignment == null
          ? panel
          : Align(alignment: alignment!, child: panel),
    );
    final wallpaper = tokens.decorated ? tokens.backdrop : null;
    if (wallpaper == null) return framed;
    return Stack(
      fit: StackFit.passthrough,
      children: [
        Positioned.fill(
          // Paints once per size: the page above it may change every second.
          child: RepaintBoundary(
            child: ClipRect(
              child: _Drawing(
                ooWallpaperAsset,
                ooWallpaperColours(wallpaper),
                fit: BoxFit.cover,
              ),
            ),
          ),
        ),
        framed,
      ],
    );
  }
}

/// The wallpaper's label, its text as outlines in the theme's text colour, for
/// `SignInBackground.label`: caney draws it on a panel of the theme's surface.
Widget ooWallpaperLabel(OoWallpaper wallpaper) => Builder(
  builder: (context) => SizedBox.fromSize(
    key: const ValueKey('wallpaper-label'),
    size: _labelText,
    child: _Drawing(ooWallpaperLabelAsset, {
      ...ooWallpaperColours(wallpaper),
      '#a00009': Theme.of(context).colorScheme.onSurface,
    }, fit: BoxFit.contain),
  ),
);
