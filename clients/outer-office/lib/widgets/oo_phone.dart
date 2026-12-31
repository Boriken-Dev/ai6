import 'package:caney/shell.dart' show PageAction;
import 'package:material_ui/material_ui.dart';

import '../shell/operation_names.dart';
import '../shell/oo_shell.dart' show OoBreakpoints;
import '../theme/oo_tokens.dart';

/// Whether the window is a phone's: a page then starts with what the person came for.
bool onPhone(BuildContext context) =>
    MediaQuery.sizeOf(context).width < OoBreakpoints.phone;

/// The least side of what a finger presses.
const double ooTouch = 44;

/// A page's one action, such as Add account.
typedef OoAction = ({String label, IconData icon, VoidCallback? onPressed});

/// A page of a list: [bar] and [notes] over [body], with the page's [action] where caney's
/// [PageAction] puts it, at the thumb or in the bar.
class OoListPage extends StatefulWidget {
  const OoListPage({
    required this.body,
    this.bar,
    this.notes = const [],
    this.action,
    super.key,
  });

  /// The list's `OoListBar`; none where [body] draws its own, as a table does.
  final Widget? bar;

  /// What must be said above the list, such as what could not be read.
  final List<Widget> notes;

  /// Built below the action, so that `ooListPadding` knows the room it floats over.
  final WidgetBuilder body;
  final OoAction? action;

  @override
  State<OoListPage> createState() => _OoListPageState();
}

class _OoListPageState extends State<OoListPage> {
  // The page keeps its state when its action comes or goes.
  final _page = GlobalKey();

  @override
  Widget build(BuildContext context) {
    final page = Column(
      key: _page,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        ?widget.bar,
        ...widget.notes,
        Expanded(child: Builder(builder: widget.body)),
      ],
    );
    return switch (widget.action) {
      null => page,
      final action => PageAction(
        label: action.label,
        icon: action.icon,
        onPressed: action.onPressed,
        child: page,
      ),
    };
  }
}

/// What the card of a Mission on the board says on a phone: its name, what is wrong or wanted,
/// and one line of the rest. Every other list says it with caney's `ItemBrief`; this card has a
/// menu where caney's has its arrow.
@immutable
class OoBrief {
  const OoBrief({
    required this.name,
    this.sign,
    this.wrong,
    this.wrongColor,
    this.rest = const [],
    this.end,
    this.nameLines = 1,
  });

  final String name;

  /// Before the name: an icon of 18 px.
  final Widget? sign;

  /// What is wrong with it or wanted of a person; nothing for a row that needs nobody.
  final String? wrong;

  /// The theme's warning colour when null.
  final Color? wrongColor;

  /// One line of what else there is to say, the first first.
  final List<String?> rest;

  /// A word or a time at the end of the name's line.
  final String? end;
  final int nameLines;
}

/// [brief] drawn in two or three lines, with [trailing] at its end.
class OoBriefLines extends StatelessWidget {
  const OoBriefLines(this.brief, {this.trailing, super.key});

  final OoBrief brief;
  final Widget? trailing;

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    final text = Theme.of(context).textTheme;
    final muted = text.bodySmall?.copyWith(color: tokens.muted);
    final rest = [
      for (final part in brief.rest)
        if (part != null && part.trim().isNotEmpty) part,
    ].join(' · ');
    return Row(
      children: [
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            mainAxisSize: MainAxisSize.min,
            children: [
              Row(
                children: [
                  if (brief.sign case final sign?) ...[
                    sign,
                    const SizedBox(width: 6),
                  ],
                  Expanded(
                    child: Text(
                      brief.name,
                      maxLines: brief.nameLines,
                      overflow: TextOverflow.ellipsis,
                      style: text.titleSmall,
                    ),
                  ),
                  if (brief.end case final end?) ...[
                    const SizedBox(width: 8),
                    Text(end, style: muted),
                  ],
                ],
              ),
              if (brief.wrong case final wrong?)
                Text(
                  wrong,
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis,
                  style: text.bodySmall?.copyWith(
                    color: brief.wrongColor ?? tokens.warning,
                    fontWeight: FontWeight.w600,
                  ),
                ),
              if (rest.isNotEmpty)
                Text(
                  rest,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: muted,
                ),
            ],
          ),
        ),
        ?trailing,
      ],
    );
  }
}

/// The words of an Operation field that a row of badges would show: the first and how many more.
String operationsInShort(List<String> operations) => switch (operations) {
  [] => '',
  [final one] => OperationNames.of(one),
  [final first, ...final more] => '${OperationNames.of(first)} +${more.length}',
};

/// The room around a page's list: a phone gives the width to the rows. Under the last is the
/// room the page's action floats over.
EdgeInsets ooListPadding(BuildContext context, {double wide = 24}) {
  final under = PageAction.roomUnderOf(context);
  return onPhone(context)
      ? EdgeInsets.fromLTRB(8, 4, 8, 8 + under)
      : EdgeInsets.fromLTRB(wide, 8, wide, wide + under);
}
