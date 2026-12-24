import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import 'focus_ring.dart';
import 'shell_look.dart';

/// A section's side view: a title with an optional control, controls above a divider, a body, and
/// an optional footer, on the rail's ground.
class SidePane extends StatelessWidget {
  const SidePane({
    super.key,
    required this.title,
    required this.body,
    this.trailing,
    this.aboveDivider = const [],
    this.footer,
    this.titlePadding = const EdgeInsetsDirectional.fromSTEB(18, 14, 8, 6),
  });

  final String title;

  /// Beside the title, at the end.
  final Widget? trailing;

  /// Between the title and the divider.
  final List<Widget> aboveDivider;

  /// Fills the room between the divider and [footer].
  final Widget body;

  final Widget? footer;

  /// Around the title and [trailing].
  final EdgeInsetsGeometry titlePadding;

  @override
  Widget build(BuildContext context) {
    final tokens = LookTokens.of(context);
    return Material(
      color: ShellLook.of(context).rail,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Padding(
            padding: titlePadding,
            child: Row(
              children: [
                Expanded(
                  child: Semantics(
                    header: true,
                    child: Text(
                      title,
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                      style: Theme.of(context).textTheme.titleLarge
                          ?.copyWith(color: tokens.text),
                    ),
                  ),
                ),
                ?trailing,
              ],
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
    final look = ShellLook.of(context);
    final tokens = LookTokens.of(context);
    final text = Theme.of(context).textTheme;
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

    return Semantics(
      button: true,
      selected: selected,
      child: FocusRing(
        radius: BorderRadius.zero,
        child: Material(
          color: selected ? look.selected : Colors.transparent,
          child: InkWell(
            onTap: onTap,
            child: Padding(
              padding: const EdgeInsetsDirectional.fromSTEB(18, 10, 18, 10),
              child: Row(
                children: [
                  if (leading != null) ...[
                    IconTheme.merge(
                      data: IconThemeData(color: quiet, size: 20),
                      child: leading!,
                    ),
                    const SizedBox(width: 12),
                  ],
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        DefaultTextStyle.merge(
                          style: style(
                            text.bodyLarge,
                            tokens.text,
                            look.sideTitle,
                            look.sideTitleSelected,
                          ),
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          child: titleWidget ?? Text(title!),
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
