import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../shell/focus_ring.dart';
import '../shell/selectable_text_area.dart';
import 'background.dart';
import 'model.dart';

/// The look every sign-in panel shares: the theme with the brand's accent, the background, and the raised panel.
///
/// [builder] draws what is inside the panel, given the theme with the accent applied.
class SignInChrome extends StatefulWidget {
  const SignInChrome({
    required this.brand,
    required this.background,
    required this.builder,
    super.key,
  });

  final SignInBrand brand;
  final SignInBackground? background;
  final Widget Function(BuildContext context, ThemeData theme) builder;

  @override
  State<SignInChrome> createState() => _SignInChromeState();
}

class _SignInChromeState extends State<SignInChrome> {
  final _panelKey = GlobalKey();
  final _panelSize = ValueNotifier<Size?>(null);

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) => _measurePanel());
  }

  void _measurePanel() {
    if (!mounted) return;
    _panelSize.value = _panelKey.currentContext?.size;
  }

  @override
  void dispose() {
    _panelSize.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final base = Theme.of(context);
    final accent = widget.brand.accent;
    final scheme = accent == null
        ? base.colorScheme
        : base.colorScheme.copyWith(
            primary: accent,
            onPrimary:
                contrastRatio(accent, const Color(0xFFFFFFFF)) >=
                    contrastRatio(accent, const Color(0xFF000000))
                ? const Color(0xFFFFFFFF)
                : const Color(0xFF000000),
          );
    final theme = base.copyWith(colorScheme: scheme);
    final background = widget.background;
    final opacity = background == null
        ? 1.0
        : panelOpacityFor(
            surface: scheme.surface,
            text: scheme.onSurface,
            opacity: background.panelOpacity,
          );
    final panel = NotificationListener<SizeChangedLayoutNotification>(
      onNotification: (_) {
        WidgetsBinding.instance.addPostFrameCallback((_) => _measurePanel());
        return false;
      },
      child: SizeChangedLayoutNotifier(
        child: DecoratedBox(
          key: _panelKey,
          decoration: BoxDecoration(
            color: scheme.surface.withValues(alpha: opacity),
            borderRadius: BorderRadius.circular(12),
            border: Border.all(color: scheme.outlineVariant),
          ),
          child: Padding(
            padding: const EdgeInsets.all(24),
            child: PartText(child: widget.builder(context, theme)),
          ),
        ),
      ),
    );
    final body = SafeArea(
      child: Center(
        child: SingleChildScrollView(
          padding: const EdgeInsets.all(16),
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 420),
            child: panel,
          ),
        ),
      ),
    );
    return Theme(
      data: theme,
      child: Material(
        color: scheme.surface,
        child: SignInBackdrop(
          background: background ?? const SignInBackground(scrim: 0),
          brightness: scheme.brightness,
          base: scheme.surfaceContainerLow,
          child: Stack(
            fit: StackFit.passthrough,
            children: [
              body,
              if (background?.label case final label?)
                _cornerLabel(label, scheme),
            ],
          ),
        ),
      ),
    );
  }

  /// The background's label at the lower start corner, left out when its slot would touch the panel.
  Widget _cornerLabel(Widget label, ColorScheme scheme) {
    const margin = 16.0;
    return Positioned.fill(
      child: LayoutBuilder(
        builder: (context, box) => ValueListenableBuilder<Size?>(
          valueListenable: _panelSize,
          builder: (context, panel, _) {
            final width = math.min(
              signInLabelMaxWidth,
              box.maxWidth - 2 * margin,
            );
            if (panel == null || width <= 0) return const SizedBox.shrink();
            final rtl = Directionality.of(context) == TextDirection.rtl;
            final slot = Rect.fromLTWH(
              rtl ? box.maxWidth - margin - width : margin,
              box.maxHeight - margin - signInLabelMaxHeight,
              width,
              signInLabelMaxHeight,
            );
            final panelRect = Rect.fromCenter(
              center: box.biggest.center(Offset.zero),
              width: panel.width,
              height: panel.height,
            ).inflate(margin / 2);
            if (slot.overlaps(panelRect)) return const SizedBox.shrink();
            final opacity = panelOpacityFor(
              surface: scheme.surface,
              text: scheme.onSurface,
              opacity: widget.background!.panelOpacity,
            );
            return Stack(
              children: [
                PositionedDirectional(
                  start: margin,
                  bottom: margin,
                  child: ConstrainedBox(
                    key: const ValueKey('sign-in-label'),
                    constraints: BoxConstraints(
                      maxWidth: width,
                      maxHeight: signInLabelMaxHeight,
                    ),
                    child: DecoratedBox(
                      decoration: BoxDecoration(
                        color: scheme.surface.withValues(alpha: opacity),
                        borderRadius: BorderRadius.circular(8),
                      ),
                      child: ClipRRect(
                        borderRadius: BorderRadius.circular(8),
                        child: Padding(
                          padding: const EdgeInsets.symmetric(
                            horizontal: 8,
                            vertical: 4,
                          ),
                          child: DefaultTextStyle.merge(
                            style: Theme.of(context).textTheme.bodySmall
                                ?.copyWith(color: scheme.onSurface),
                            child: label,
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
              ],
            );
          },
        ),
      ),
    );
  }
}

/// The brand's mark and name (or wordmark), then the heading: the top of every panel.
List<Widget> signInHeader(
  SignInBrand brand,
  SignInStrings strings,
  ThemeData theme, {
  String? heading,
}) {
  final text = theme.textTheme;
  final scheme = theme.colorScheme;
  return [
    if (brand.mark case final mark?)
      Padding(
        padding: const EdgeInsets.only(bottom: 12),
        child: Image(
          image: mark,
          height: 56,
          excludeFromSemantics: true,
          errorBuilder: (context, error, stack) => const SizedBox(height: 56),
        ),
      ),
    if (brand.wordmark case final wordmark?)
      Semantics(
        label: brand.name,
        image: true,
        child: ExcludeSemantics(child: Center(child: wordmark)),
      )
    else
      Text(
        brand.name,
        textAlign: TextAlign.center,
        style: text.titleMedium?.copyWith(color: scheme.onSurfaceVariant),
      ),
    const SizedBox(height: 8),
    Semantics(
      header: true,
      child: Text(
        heading ?? strings.heading,
        textAlign: TextAlign.center,
        style: text.headlineSmall,
      ),
    ),
  ];
}

/// A panel with one message in a live region (so a screen reader announces it) and, when given, a button under it.
///
/// [busy] shows a progress indicator beside the message. The button takes the focus as it appears, unless another control has
/// it, so the keyboard reaches it at once.
class SignInMessagePanel extends StatelessWidget {
  const SignInMessagePanel({
    required this.brand,
    required this.background,
    required this.strings,
    required this.message,
    this.busy = false,
    this.announced,
    this.retry,
    this.retryLabel,
    this.heading,
    super.key,
  });

  final SignInBrand brand;
  final SignInBackground? background;
  final SignInStrings strings;
  final String message;
  final bool busy;

  /// What a screen reader is told in place of [message] while the message changes by itself (a countdown), so it speaks once.
  final String? announced;

  /// Pressed by the person to ask again; no button when null.
  final VoidCallback? retry;

  /// The button's words; [SignInStrings.retry] when null.
  final String? retryLabel;

  /// The panel's heading; [SignInStrings.heading] when null.
  final String? heading;

  @override
  Widget build(BuildContext context) {
    return SignInChrome(
      brand: brand,
      background: background,
      builder: (context, theme) => Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          ...signInHeader(brand, strings, theme, heading: heading),
          const SizedBox(height: 16),
          Semantics(
            liveRegion: true,
            label: announced,
            excludeSemantics: announced != null,
            container: true,
            child: Row(
              mainAxisAlignment: MainAxisAlignment.center,
              children: [
                if (busy) ...[
                  const SizedBox(
                    width: 16,
                    height: 16,
                    child: CircularProgressIndicator(strokeWidth: 2),
                  ),
                  const SizedBox(width: 8),
                ],
                Flexible(
                  child: Text(
                    message,
                    key: const ValueKey('sign-in-message'),
                    textAlign: TextAlign.center,
                    style: theme.textTheme.bodyMedium,
                  ),
                ),
              ],
            ),
          ),
          if (retry != null) ...[
            const SizedBox(height: 16),
            FilledButton(
              key: const ValueKey('sign-in-retry'),
              style: ButtonStyle(
                side: ringSide(
                  context,
                  themed: Theme.of(context).filledButtonTheme.style,
                  filled: true,
                ),
              ),
              autofocus: true,
              onPressed: retry,
              child: Text(retryLabel ?? strings.retry),
            ),
          ],
        ],
      ),
    );
  }
}
