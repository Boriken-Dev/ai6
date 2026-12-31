part of 'form.dart';

// A list whose entries are a few short fields, each entry on a line: the
// fields are named and explained once, above the list. It is drawn by a view
// of the list alone, whose controls are bare.

/// The most members an entry has for its list to be on lines unasked.
const _shortEntry = 2;

/// The least width a field on a line is given.
const _leastLineWidth = 180.0;

/// The width a button at the end of a line takes.
const _lineButtonWidth = 48.0;

/// The room between two fields of a line.
const _lineGap = 8.0;

/// Whether the list [slot] describes puts each entry on a line: by its form's
/// `oneLine`, else where it has one or two members of one line each.
bool _onLines(FormFieldSlot slot) {
  final entry = slot.schema.items;
  if (slot.widget == 'pages' ||
      !slot.schema.isList ||
      entry == null ||
      !entry.hasMembers) {
    return false;
  }
  final asked = slot.hints.node['oneLine'];
  if (asked == false) return false;
  final form = slot.hints.node['form'];
  if (form is Map && form['sections'] != null) return false;
  final hints = form is Map ? form['fields'] : null;
  final names = entry.memberKeys;
  if (names.isEmpty || asked != true && names.length > _shortEntry) {
    return false;
  }
  return names.every(
    (name) => _short(entry.member(name), hints is Map ? hints[name] : null),
  );
}

/// Whether [member] is drawn as a control of one line, shown in every entry.
bool _short(FieldSchema? member, Object? hints) =>
    member != null &&
    !member.hasMembers &&
    !member.isList &&
    !member.isObject &&
    !member.isBytes &&
    !member.isAny &&
    member.variantTag == null &&
    member.arms.isEmpty &&
    !member.advanced &&
    !member.deprecated &&
    member.section.isEmpty &&
    !(hints is Map &&
        (hints['visibleWhen'] != null ||
            const {'textarea', 'slider', 'radio'}.contains(hints['widget'])));

/// A view of one path inside a page, with a focus controller of its own: what
/// goes to a field in it asks here.
class _Within extends StatefulWidget {
  const _Within({required this.all, required this.path, required this.view});

  final Set<_WithinState> all;
  final String path;
  final Widget Function(FormFocusController focus) view;

  @override
  State<_Within> createState() => _WithinState();
}

class _WithinState extends State<_Within> {
  final focus = FormFocusController();

  @override
  void initState() {
    super.initState();
    widget.all.add(this);
  }

  @override
  void dispose() {
    widget.all.remove(this);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => widget.view(focus);
}

/// A view inside a page: of what, who goes to a field in it, whether its
/// controls are bare, and `unsetChoice` for it.
typedef _Inner = ({
  String path,
  FormFocusController focus,
  bool bare,
  bool unsetChoice,
});

/// Whether the fields of a line's entry stand one under another.
class _Stacked extends InheritedWidget {
  const _Stacked({required this.stacked, required super.child});

  final bool stacked;

  static bool of(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<_Stacked>()?.stacked ?? false;

  @override
  bool updateShouldNotify(_Stacked old) => stacked != old.stacked;
}

/// A bare control with what stays at it: its name where nothing else says it,
/// and what is wrong. A screen reader hears these from the control.
class _Bare extends StatelessWidget {
  const _Bare({required this.slot, required this.prose, required this.control});

  final FormFieldSlot slot;
  final FormProseBuilder? prose;
  final Widget control;

  @override
  Widget build(BuildContext context) {
    final look = LookTokens.of(context);
    final text = Theme.of(context).textTheme;
    final note = slot.note;
    final said = text.bodySmall?.copyWith(color: look.muted);
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        // Kept where it is, so that the control under it keeps its state.
        if (_Stacked.of(context))
          ExcludeSemantics(
            child: Padding(
              padding: const EdgeInsets.only(bottom: 4),
              child: Text(
                slot.required
                    ? slot.model.words.requiredTitle(slot.title)
                    : slot.title,
                style: text.bodySmall?.copyWith(color: look.text),
              ),
            ),
          )
        else
          const SizedBox.shrink(),
        control,
        if (slot.problem case final problem?)
          ExcludeSemantics(
            child: Padding(
              padding: const EdgeInsetsDirectional.only(top: 4, start: 12),
              child: Text(
                problem,
                style: text.bodySmall?.copyWith(color: look.danger),
              ),
            ),
          ),
        if (note != null)
          ExcludeSemantics(
            child: Padding(
              padding: const EdgeInsetsDirectional.only(top: 4, start: 12),
              child:
                  prose?.call(context, note, said) ??
                  FormProse(note, style: said),
            ),
          ),
      ],
    );
  }
}

mixin _Lines on State<CaneyForm> {
  /// The list [slot] describes under its title, drawn by [view].
  Widget _lineList(
    BuildContext context,
    Set<_WithinState> all,
    FormFieldSlot slot,
    Widget Function(FormFocusController focus) view,
  ) => Column(
    mainAxisSize: MainAxisSize.min,
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      Padding(
        padding: const EdgeInsets.only(bottom: 4),
        child: Text(
          slot.required
              ? widget.model.words.requiredTitle(slot.title)
              : slot.title,
          style: Theme.of(context).textTheme.bodyMedium,
        ),
      ),
      _Within(all: all, path: slot.path, view: view),
    ],
  );

  Widget _bare(BuildContext context, FormFieldSlot slot, Widget control) =>
      _Bare(slot: slot, prose: widget.prose, control: control);

  /// One entry: its members side by side where each has room, else under one
  /// another, and its buttons at the end.
  Widget _lineEntry(BuildContext context, FormEntrySlot entry) {
    final members = entry.members.values.toList();
    final buttons = entry.buttons;
    final needed =
        members.length * (_leastLineWidth + _lineGap) +
        buttons.length * _lineButtonWidth;
    return LayoutBuilder(
      builder: (context, room) {
        final stacked = room.maxWidth < needed;
        final look = LookTokens.of(context);
        return Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            if (entry.position == 0)
              _lineHeading(context, entry, stacked)
            else
              const SizedBox.shrink(),
            Padding(
              padding: EdgeInsets.only(bottom: stacked ? 8 : 0),
              child: DecoratedBox(
                decoration: stacked
                    ? BoxDecoration(
                        border: Border.all(color: look.border),
                        borderRadius: BorderRadius.circular(look.controlRadius),
                      )
                    : const BoxDecoration(),
                child: Padding(
                  padding: stacked
                      ? const EdgeInsets.fromLTRB(8, 8, 8, 0)
                      : EdgeInsets.zero,
                  child: _Stacked(
                    stacked: stacked,
                    // One tree either way: a field keeps its state and focus
                    // as the width changes.
                    child: Flex(
                      direction: stacked ? Axis.vertical : Axis.horizontal,
                      mainAxisSize: MainAxisSize.min,
                      crossAxisAlignment: stacked
                          ? CrossAxisAlignment.stretch
                          : CrossAxisAlignment.start,
                      spacing: stacked ? 0 : _lineGap,
                      children: [
                        for (final member in members)
                          Flexible(
                            flex: stacked ? 0 : 1,
                            fit: stacked ? FlexFit.loose : FlexFit.tight,
                            child: member,
                          ),
                        Row(
                          mainAxisSize: stacked
                              ? MainAxisSize.max
                              : MainAxisSize.min,
                          mainAxisAlignment: MainAxisAlignment.end,
                          children: buttons,
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            ),
            if (entry.reason case final reason?)
              Padding(
                padding: const EdgeInsets.only(bottom: 8),
                child:
                    widget.prose?.call(context, reason, null) ??
                    FormProse(reason),
              ),
          ],
        );
      },
    );
  }

  /// What the fields of [entry] are called and what they are for, over the
  /// first entry: side by side as the fields are.
  Widget _lineHeading(BuildContext context, FormEntrySlot entry, bool stacked) {
    final look = LookTokens.of(context);
    final text = Theme.of(context).textTheme;
    final muted = text.bodySmall?.copyWith(color: look.muted);
    final slots = {for (final slot in widget.model.fields()) slot.path: slot};
    Widget said(FormFieldSlot slot) => Padding(
      padding: const EdgeInsets.only(bottom: 8),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            slot.required
                ? widget.model.words.requiredTitle(slot.title)
                : slot.title,
            style: text.bodyMedium?.copyWith(color: look.text),
          ),
          if (slot.help.isNotEmpty)
            widget.prose?.call(context, slot.help, muted) ??
                FormProse(slot.help, style: muted),
        ],
      ),
    );
    final cells = [
      for (final name in entry.members.keys)
        if (slots[memberPath(entry.path, name)] case final slot?) said(slot),
    ];
    if (stacked) {
      return Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: cells,
      );
    }
    return Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      spacing: _lineGap,
      children: [
        for (final cell in cells) Expanded(child: cell),
        // As wide as the buttons under it.
        Visibility(
          visible: false,
          maintainSize: true,
          maintainAnimation: true,
          maintainState: true,
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              for (var i = 0; i < entry.buttons.length; i++)
                const IconButton(
                  onPressed: null,
                  icon: Icon(Icons.delete_outline),
                ),
            ],
          ),
        ),
      ],
    );
  }
}
