import 'dart:async';

import 'package:caney/shell.dart' show EmptyState, HintButton;
import 'package:material_ui/material_ui.dart';

import '../main.dart';
import '../routes/oo_route.dart';
import '../theme/oo_backdrop.dart';
import '../theme/oo_icon.dart';
import '../theme/oo_tokens.dart';
import 'oo_freshness.dart';
import 'oo_link.dart';
import '../widgets/oo_inline.dart';
import '../widgets/oo_phone.dart';

/// Why [source] has nothing to show when that is not because it is empty: the person may not
/// read it, or the read failed. Null while it can be taken at its word.
Widget? boardProblem(MissionBoard board, BoardSource source) =>
    switch (board.freshness(source)) {
      OoFreshness.noAccess => OoEmptyState(
        icon: OoIconName.settings,
        title: 'Your account may not read ${source.label}.',
        body: 'A controller grants access.',
      ),
      OoFreshness.unavailable => OoEmptyState(
        icon: OoIconName.notifications,
        title: '${source.label} could not be read.',
        body: 'Universal Exports did not answer. The app keeps trying.',
        problem: true,
        action: ('Try again', () => unawaited(board.refresh())),
      ),
      _ => null,
    };

/// What stands where anything read for the person was while the gateway refuses their profile.
Widget accessRefusedState(MissionBoard board) => OoEmptyState(
  icon: OoIconName.settings,
  title: 'Your account has no access.',
  body: 'A controller grants access.',
  action: ('Try again', () => unawaited(board.refresh())),
);

/// A page with nothing to list: what it is for and what to do first, not only "No X".
/// [link] opens another page, [action] does something here; [actions] are for several.
class OoEmptyState extends StatelessWidget {
  const OoEmptyState({
    required this.icon,
    required this.title,
    required this.body,
    this.link,
    this.action,
    this.actions = const [],
    this.controls,
    this.secondary = const [],
    this.backdrop = false,
    this.problem = false,
    super.key,
  });

  final OoIconName icon;
  final String title;
  final String body;

  /// A label and the page it opens; shown only when the person may open that page.
  final (String, OoRoute)? link;

  /// A label and what it does.
  final (String, VoidCallback)? action;
  final List<(String, VoidCallback)> actions;

  /// A control above the buttons, such as a picker the buttons act on.
  final Widget? controls;

  /// Buttons after [actions] that are not the primary one.
  final List<(String, VoidCallback)> secondary;

  /// Whether the wallpaper shows behind it; not on pages that must stay plain, such as green ink.
  final bool backdrop;

  /// That it failed to show something, not only that there is nothing: a danger icon, and said
  /// as it appears to a screen reader.
  final bool problem;

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    final open = switch (link) {
      (final label, final route) => switch (OoLinks.opener(context, route)) {
        final open? => (label, open),
        null => null,
      },
      null => null,
    };
    // The words, the room they sit in, the scroll where it is low and the picture left out
    // where it is lower still are caney's `EmptyState`; what is ours is the prose with code in
    // it, the design kit's icon, the buttons' kinds and the wallpaper.
    final empty = EmptyState(
      symbol: OoIcon(icon),
      title: title,
      problem: problem,
      content: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          // A failure says why where it stands; what a page is for is one press away on a phone.
          if (onPhone(context) && !problem && body.isNotEmpty)
            HintButton(about: title, text: withoutBackticks(body))
          else
            OoInline(
              body,
              textAlign: TextAlign.center,
              style: Theme.of(context).textTheme.bodyMedium
                  ?.copyWith(color: tokens.muted),
            ),
          if (controls != null) ...[const SizedBox(height: 16), controls!],
        ],
      ),
      actions: [
        for (final (label, onPressed) in [...actions, ?action])
          FilledButton(onPressed: onPressed, child: Text(label)),
        for (final (label, onPressed) in secondary)
          OutlinedButton(onPressed: onPressed, child: Text(label)),
        if (open case (final label, final onPressed))
          OutlinedButton(onPressed: onPressed, child: Text(label)),
      ],
    );
    // The wallpaper fills the page: around only the text it would be a band with hard edges.
    return backdrop
        ? SizedBox.expand(
            child: OoBackdrop(alignment: Alignment.center, child: empty),
          )
        : empty;
  }
}
