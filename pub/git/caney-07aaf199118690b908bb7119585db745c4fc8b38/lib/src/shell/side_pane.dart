import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import 'focus_ring.dart';
import 'shell_look.dart';
import 'tab_strip.dart' show TabStrip;
import 'tool_button.dart' show compactnessOf;

/// A section's side view: a title with an optional control, controls above a divider, a body, and
/// an optional footer, on the rail's ground. For a pointer ([LookTokens.density]) its title is a line as high as a panel's bar.
class SidePane extends StatelessWidget {
  const SidePane({
    super.key,
    required this.title,
    required this.body,
    this.trailing,
    this.aboveDivider = const [],
    this.footer,
    this.titlePadding,
  });

  final String title;

  /// Beside the title, at the end.
  final Widget? trailing;

  /// Between the title and the divider.
  final List<Widget> aboveDivider;

  /// Fills the room between the divider and [footer].
  final Widget body;

  final Widget? footer;

  /// Around the title and [trailing]; by the density when null.
  final EdgeInsetsGeometry? titlePadding;

  @override
  Widget build(BuildContext context) {
    final tokens = LookTokens.of(context);
    final text = Theme.of(context).textTheme;
    final dense = compactnessOf(context) > .5;
    return Material(
      color: ShellLook.of(context).rail,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Padding(
            padding:
                titlePadding ??
                (dense
                    ? const EdgeInsetsDirectional.fromSTEB(12, 0, 4, 0)
                    : const EdgeInsetsDirectional.fromSTEB(18, 14, 8, 6)),
            child: ConstrainedBox(
              constraints: BoxConstraints(
                minHeight: dense ? TabStrip.heightOf(context) : 0,
              ),
              child: Row(
                children: [
                  Expanded(
                    child: Semantics(
                      header: true,
                      child: Text(
                        title,
                        maxLines: 2,
                        overflow: TextOverflow.ellipsis,
                        style: (dense ? text.titleSmall : text.titleLarge)
                            ?.copyWith(color: tokens.text),
                      ),
                    ),
                  ),
                  ?trailing,
                ],
              ),
            ),
          ),
          ...aboveDivider,
          Divider(height: 1, color: tokens.border),
          Expanded(child: body),
          ?footer,
        ],
      ),
    );
  }
}

/// One selectable row of a [SidePane]: an icon or picture, a title, an optional second line and
/// controls at the end.
class SideRow extends StatelessWidget {
  const SideRow({
    super.key,
    this.leading,
    this.title,
    this.titleWidget,
    this.subtitle,
    this.selected = false,
    required this.onTap,
    this.trailing = const [],
  }) : assert(
         (title == null) != (titleWidget == null),
         'give title or titleWidget',
       );

  final Widget? leading;
  final String? title;

  /// Drawn in place of [title], in its style.
  final Widget? titleWidget;
  final String? subtitle;
  final bool selected;
  final VoidCallback onTap;
  final List<Widget> trailing;

  @override
  Widget build(BuildContext context) {
    final dense = compactnessOf(context) > .5;
    return Semantics(
      button: true,
      selected: selected,
      child: FocusRing(
        radius: BorderRadius.zero,
        child: Material(
          color: selected ? ShellLook.of(context).selected : Colors.transparent,
          child: InkWell(
            onTap: onTap,
            child: Padding(
              padding: dense
                  ? const EdgeInsetsDirectional.fromSTEB(12, 5, 12, 5)
                  : const EdgeInsetsDirectional.fromSTEB(18, 10, 18, 10),
              child: Row(
                children: [
                  Expanded(
                    child: SideLine(
                      leading: leading,
                      title: titleWidget ?? Text(title!),
                      subtitle: subtitle,
                      selected: selected,
                    ),
                  ),
                  ...trailing,
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// What a [SideRow] and a tree's row show: an icon, a title and a line under it, in the look of a row that is [selected].
class SideLine extends StatelessWidget {
  const SideLine({
    super.key,
    this.leading,
    required this.title,
    this.subtitle,
    required this.selected,
  });

  final Widget? leading;
  final Widget title;
  final String? subtitle;
  final bool selected;

  @override
  Widget build(BuildContext context) {
    final look = ShellLook.of(context);
    final tokens = LookTokens.of(context);
    final text = Theme.of(context).textTheme;
    final dense = compactnessOf(context) > .5;
    final quiet = selected ? look.onSelected : tokens.muted;
    TextStyle style(
      TextStyle? base,
      Color color,
      TextStyle? own,
      TextStyle? chosen,
    ) {
      final plain = (base ?? const TextStyle())
          .copyWith(color: color)
          .merge(own);
      return selected
          ? plain.copyWith(color: look.onSelected).merge(chosen)
          : plain;
    }

    return Row(
      children: [
        if (leading != null) ...[
          IconTheme.merge(
            data: IconThemeData(color: quiet, size: dense ? 18 : 20),
            child: leading!,
          ),
          SizedBox(width: dense ? 10 : 12),
        ],
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              DefaultTextStyle.merge(
                style: style(
                  dense ? text.bodyMedium : text.bodyLarge,
                  tokens.text,
                  look.sideTitle,
                  look.sideTitleSelected,
                ),
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                child: title,
              ),
              if (subtitle != null)
                Text(
                  subtitle!,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: style(
                    text.bodySmall,
                    tokens.muted,
                    look.sideSubtitle,
                    look.sideSubtitleSelected,
                  ),
                ),
            ],
          ),
        ),
      ],
    );
  }
}
