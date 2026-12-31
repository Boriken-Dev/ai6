import 'package:caney/shell.dart' show PageAction;
import 'package:material_ui/material_ui.dart';

import '../shell/operation_names.dart';
import '../shell/oo_shell.dart' show OoBreakpoints;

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
