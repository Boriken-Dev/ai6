import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import 'first_focus.dart';
import 'selectable_text_area.dart';

/// What a place says while it has nothing to show: why, and what to do first.
///
/// It is in the middle of its room and scrolls where that is low; a room lower than [iconFrom] leaves the icon out.
/// Where arrows steer and nobody has the focus, a control in it gets it, by a `FirstFocus` of its own.
///
/// It measures its room, so it has no intrinsic size: in slivers it goes in a plain `SliverFillRemaining`, not in one with
/// `hasScrollBody: false`.
class EmptyState extends StatelessWidget {
  const EmptyState({
    super.key,
    this.icon,
    this.symbol,
    required this.title,
    this.body,
    this.content,
    this.actions = const [],
    this.problem = false,
  });

  static const double iconFrom = 200;

  final IconData? icon;

  /// Drawn in place of [icon].
  final Widget? symbol;

  final String title;
  final String? body;

  /// Under [body]: a control the actions act on, or prose with links in it.
  final Widget? content;

  /// Buttons, the main one first.
  final List<Widget> actions;

  /// Something went wrong, and it is not only empty: the icon is in [LookTokens.danger], and a screen reader hears the
  /// words as they appear.
  final bool problem;

  @override
  Widget build(BuildContext context) =>
      PartText(child: FirstFocus(child: _built(context)));

  Widget _built(BuildContext context) {
    final look = LookTokens.of(context);
    final text = Theme.of(context).textTheme;
    return LayoutBuilder(
      builder: (context, room) {
        final picture = room.maxHeight < iconFrom
            ? null
            : symbol ?? (icon == null ? null : Icon(icon));
        final words = Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Semantics(
              header: true,
              child: Text(
                title,
                textAlign: TextAlign.center,
                style: text.titleMedium?.copyWith(color: look.text),
              ),
            ),
            if (body case final body?)
              Padding(
                padding: const EdgeInsets.only(top: 6),
                child: Text(
                  body,
                  textAlign: TextAlign.center,
                  style: text.bodyMedium?.copyWith(color: look.muted),
                ),
              ),
          ],
        );
        final all = Padding(
          padding: EdgeInsets.all(room.maxWidth < 320 ? 12 : 24),
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 440),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                if (picture != null)
                  Padding(
                    padding: const EdgeInsets.only(bottom: 12),
                    child: ExcludeSemantics(
                      child: IconTheme.merge(
                        data: IconThemeData(
                          size: 36,
                          color: problem ? look.danger : look.muted,
                        ),
                        child: picture,
                      ),
                    ),
                  ),
                if (problem)
                  Semantics(container: true, liveRegion: true, child: words)
                else
                  words,
                if (content case final content?)
                  Padding(
                    padding: const EdgeInsets.only(top: 16),
                    child: content,
                  ),
                if (actions.isNotEmpty)
                  Padding(
                    padding: const EdgeInsets.only(top: 16),
                    child: SelectionContainer.disabled(
                      child: Wrap(
                        alignment: WrapAlignment.center,
                        spacing: 8,
                        runSpacing: 8,
                        children: actions,
                      ),
                    ),
                  ),
              ],
            ),
          ),
        );
        return Center(
          heightFactor: room.hasBoundedHeight ? null : 1,
          child: room.hasBoundedHeight
              ? SingleChildScrollView(primary: false, child: all)
              : all,
        );
      },
    );
  }
}
