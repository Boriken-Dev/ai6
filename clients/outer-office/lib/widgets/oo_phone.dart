import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../routes/oo_filters.dart';
import '../routes/oo_route.dart';
import '../routes/oo_scope.dart';
import '../shell/operation_names.dart';
import '../shell/oo_shell.dart' show OoBreakpoints;
import '../theme/oo_icon.dart';
import '../theme/oo_tokens.dart';
import 'oo_inline.dart';
import 'oo_search_field.dart';

/// Whether the window is a phone's: a page then starts with what the person came for.
bool onPhone(BuildContext context) =>
    MediaQuery.sizeOf(context).width < OoBreakpoints.phone;

/// The least side of what a finger presses.
const double ooTouch = 44;

/// The room a list leaves under its last row on a phone, so that no row stays behind the page's
/// action.
const double ooUnderAction = 88;

/// Shows [text], which explains [about], over the page.
Future<void> showOoHint(BuildContext context, String about, String text) =>
    showDialog<void>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text(about),
        content: SingleChildScrollView(child: OoInline(text)),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(context).pop(),
            child: const Text('Close'),
          ),
        ],
      ),
    );

/// The small "i" which holds what explains a page, a card or an empty list.
class OoHint extends StatelessWidget {
  const OoHint(this.text, {required this.about, super.key});

  final String about;
  final String text;

  @override
  Widget build(BuildContext context) => IconButton(
    tooltip: 'About $about',
    icon: Icon(Icons.info_outline, size: 20, color: OoTokens.of(context).muted),
    onPressed: () => unawaited(showOoHint(context, about, text)),
  );
}

/// What a page does to the list under it: which Operation, refresh, its own [tools], what is set,
/// and the page's one [action]. A wide window has them as a row of fields; a phone has icons that
/// open what they need, and a chip for each thing that is set.
class OoPageTools extends StatelessWidget {
  const OoPageTools({
    this.route,
    this.onRoute,
    this.scope,
    this.narrower = const [],
    this.own = const [],
    this.refresh,
    this.tools = const [],
    this.one,
    this.about,
    this.lead,
    this.action,
    this.count,
    super.key,
  });

  /// The route whose fields are chips; none when the page shows them itself.
  final OoRoute? route;
  final ValueChanged<OoRoute>? onRoute;

  /// The Operations the page may show, with the picker for them.
  final OoScope? scope;

  /// The fields that belong to one Operation, which another choice drops.
  final List<String> narrower;

  /// The fields the table below shows as its own chips, beside its text and sort.
  final List<String> own;

  /// What the refresh button is called and does.
  final (String, VoidCallback)? refresh;

  /// Icon buttons and menus, 44 px a side.
  final List<Widget> tools;

  /// The Operations of a page that shows one at a time, the one shown, and what a pick does.
  final (List<String> all, String? shown, ValueChanged<String?> pick)? one;

  /// A name and the sentence that explains the list: under the row, or behind the "i" of a phone.
  final (String, String)? about;

  /// What a wide window has in place of the row, where the page's own fields say more.
  final Widget? lead;

  /// The page's one action, such as Add account. On a phone [OoToolPage] keeps it at the thumb.
  final Widget? action;

  /// How many rows there are, said first on a phone.
  final String? count;

  Widget? get _refresh => switch (refresh) {
    (final label, final press) => IconButton(
      tooltip: label,
      onPressed: press,
      icon: const Icon(Icons.refresh),
    ),
    null => null,
  };

  List<String> get _set => [
    for (final key in route?.keys ?? const <String>[])
      if (!const ['tab', 'section', 'text', 'sort', 'order'].contains(key) &&
          !own.contains(key))
        key,
  ];

  /// The icons of a phone, without the refresh, which comes after the table's own.
  List<Widget> icons(BuildContext context) => [
    if (scope case final scope?)
      if (scope.readable.length > 1 || scope.unreadable)
        OoOperationPicker(
          scope: scope,
          onRoute: onRoute!,
          narrower: narrower,
          compact: true,
        ),
    if (one case (final all, final shown, final pick) when all.length > 1)
      PopupMenuButton<String>(
        tooltip: 'Operation',
        icon: const OoIcon(OoIconName.operations),
        onSelected: pick,
        itemBuilder: (context) => [
          for (final id in all)
            CheckedPopupMenuItem(
              value: id,
              checked: id == shown,
              child: Text(OperationNames.of(id)),
            ),
        ],
      ),
    ...tools,
    if (about case (final name, final text)) OoHint(text, about: name),
  ];

  /// Said before the count: the one Operation shown, which has no chip.
  String? get countText => switch (one) {
    (_, final shown?, _) => [OperationNames.of(shown), ?count].join(' · '),
    _ => count,
  };

  Widget? get refreshIcon => _refresh;

  /// What is set, each chip taking it off.
  List<Widget> chips() => [
    for (final key in _set)
      OoSetChip(
        key: ValueKey('filter-$key'),
        label: routeFieldLabel(route!, key),
        onRemove: () => onRoute!(route!.without(key)),
      ),
  ];

  @override
  Widget build(BuildContext context) {
    if (onPhone(context)) {
      final refresh = _refresh;
      final icons = [...this.icons(context), ?refresh];
      final set = chips();
      if (icons.isEmpty && set.isEmpty && countText == null) {
        return const SizedBox.shrink();
      }
      return OoToolRow(count: countText, tools: icons, chips: set);
    }
    final row = [
      if (scope case final scope?)
        OoOperationPicker(scope: scope, onRoute: onRoute!, narrower: narrower),
      if (one case (final all, final shown, final pick))
        ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 420),
          child: DropdownButtonFormField<String>(
            // Keyed so that a route change replaces the field's first value.
            key: ValueKey(shown),
            initialValue: shown,
            decoration: const InputDecoration(labelText: 'Operation'),
            items: [
              for (final id in all)
                DropdownMenuItem(value: id, child: Text(id)),
            ],
            onChanged: pick,
          ),
        ),
      ...tools,
      ?_refresh,
      ?action,
    ];
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      mainAxisSize: MainAxisSize.min,
      children: [
        if (lead case final lead?)
          lead
        else if (row.isNotEmpty)
          Padding(
            padding: const EdgeInsets.fromLTRB(24, 16, 24, 8),
            child: Wrap(
              spacing: 16,
              runSpacing: 8,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: row,
            ),
          ),
        if (_set.isNotEmpty)
          OoFilterBar(route: route!, onRoute: onRoute!, only: _set),
        if (about case (_, final text))
          Padding(
            padding: const EdgeInsets.fromLTRB(24, 0, 24, 4),
            child: Text(text, style: Theme.of(context).textTheme.titleMedium),
          ),
      ],
    );
  }
}

/// A chip saying one thing that is set, with the button that takes it off.
class OoSetChip extends StatelessWidget {
  const OoSetChip({
    required this.label,
    required this.onRemove,
    this.onPressed,
    super.key,
  });

  final String label;
  final VoidCallback onRemove;
  final VoidCallback? onPressed;

  @override
  Widget build(BuildContext context) => InputChip(
    label: Text(label, overflow: TextOverflow.ellipsis),
    onPressed: onPressed,
    onDeleted: onRemove,
    deleteButtonTooltipMessage: 'Remove this filter',
  );
}

/// What the search of a list is on a phone: the field an icon opens, and the chip which says the
/// text once the field is closed.
@immutable
class OoToolSearch {
  const OoToolSearch({
    required this.hint,
    required this.controller,
    required this.focusNode,
    required this.onChanged,
    required this.onSubmitted,
    required this.onClear,
    this.fieldKey,
  });

  final String hint;
  final TextEditingController controller;
  final FocusNode focusNode;
  final ValueChanged<String> onChanged;
  final ValueChanged<String> onSubmitted;
  final VoidCallback onClear;
  final Key? fieldKey;
}

/// The one row of a phone page above its list: how many there are, then the icons, or the search
/// field while it is open; under it, only while something is set, the chips.
class OoToolRow extends StatefulWidget {
  const OoToolRow({
    this.count,
    this.countLabel,
    this.countKey,
    this.search,
    this.tools = const [],
    this.chips = const [],
    super.key,
  });

  /// Short, such as `5 of 12`; [countLabel] is the whole of it for a screen reader.
  final String? count;
  final String? countLabel;
  final Key? countKey;
  final OoToolSearch? search;
  final List<Widget> tools;
  final List<Widget> chips;

  @override
  State<OoToolRow> createState() => OoToolRowState();
}

class OoToolRowState extends State<OoToolRow> {
  bool _searching = false;

  void openSearch() {
    setState(() => _searching = true);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) widget.search?.focusNode.requestFocus();
    });
  }

  void _closeSearch() {
    widget.search?.onSubmitted(widget.search!.controller.text);
    setState(() => _searching = false);
  }

  @override
  Widget build(BuildContext context) {
    final search = widget.search;
    final searching = _searching && search != null;
    final text = search?.controller.text.trim() ?? '';
    final chips = [
      if (search != null && !searching && text.isNotEmpty)
        OoSetChip(
          key: const ValueKey('filter-text'),
          label: 'Text: $text',
          onPressed: openSearch,
          onRemove: search.onClear,
        ),
      ...widget.chips,
    ];
    return Padding(
      padding: const EdgeInsets.fromLTRB(12, 2, 4, 2),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        mainAxisSize: MainAxisSize.min,
        children: [
          IconButtonTheme(
            data: const IconButtonThemeData(
              style: ButtonStyle(
                fixedSize: WidgetStatePropertyAll(Size.square(ooTouch)),
                minimumSize: WidgetStatePropertyAll(Size.square(ooTouch)),
                padding: WidgetStatePropertyAll(EdgeInsets.zero),
                tapTargetSize: MaterialTapTargetSize.shrinkWrap,
              ),
            ),
            child: ConstrainedBox(
              constraints: const BoxConstraints(minHeight: ooTouch),
              child: Row(
                children: searching
                    ? [
                        Expanded(
                          child: OoSearchField(
                            fieldKey: search.fieldKey,
                            controller: search.controller,
                            focusNode: search.focusNode,
                            hint: search.hint,
                            onChanged: search.onChanged,
                            onSubmitted: search.onSubmitted,
                            onClear: search.onClear,
                          ),
                        ),
                        IconButton(
                          tooltip: 'Close search',
                          onPressed: _closeSearch,
                          icon: const Icon(Icons.check),
                        ),
                      ]
                    : [
                        Expanded(
                          child: widget.count == null
                              ? const SizedBox()
                              : Text(
                                  widget.count!,
                                  key: widget.countKey,
                                  semanticsLabel: widget.countLabel,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: Theme.of(context)
                                      .textTheme
                                      .labelMedium,
                                ),
                        ),
                        if (search != null)
                          IconButton(
                            key: const ValueKey('open-search'),
                            tooltip: search.hint,
                            onPressed: openSearch,
                            icon: const Icon(Icons.search),
                          ),
                        ...widget.tools,
                      ],
              ),
            ),
          ),
          if (chips.isNotEmpty)
            Wrap(
              spacing: 8,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: chips,
            ),
        ],
      ),
    );
  }
}

/// A page of [tools] over [body]. On a phone the page's action floats at the bottom, in reach of
/// a thumb, and a table in [body] draws the tools in its own row when [table] says there is one.
class OoToolPage extends StatelessWidget {
  const OoToolPage({
    required this.tools,
    required this.body,
    this.notes = const [],
    this.table = false,
    super.key,
  });

  final OoPageTools tools;

  /// What must be said above the list, such as what could not be read.
  final List<Widget> notes;
  final Widget body;

  /// Whether [body] holds an `OoDataTable`, which has a row for the tools.
  final bool table;

  /// The tools a table in this page draws in its row on a phone.
  static OoPageTools? toolsOf(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<_ToolsScope>()?.tools;

  @override
  Widget build(BuildContext context) {
    final phone = onPhone(context);
    final page = Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (!phone || !table) tools,
        ...notes,
        Expanded(
          child: phone && table ? _ToolsScope(tools: tools, child: body) : body,
        ),
      ],
    );
    return OoThumbAction(action: phone ? tools.action : null, child: page);
  }
}

class _ToolsScope extends InheritedWidget {
  const _ToolsScope({required this.tools, required super.child});

  final OoPageTools tools;

  @override
  bool updateShouldNotify(_ToolsScope old) => !identical(old.tools, tools);
}

/// [child] with [action] over its bottom corner.
class OoThumbAction extends StatelessWidget {
  const OoThumbAction({required this.action, required this.child, super.key});

  final Widget? action;
  final Widget child;

  @override
  Widget build(BuildContext context) => Stack(
    fit: StackFit.expand,
    children: [
      child,
      if (action case final action?)
        PositionedDirectional(
          end: 16,
          bottom: 16,
          child: DecoratedBox(
            decoration: BoxDecoration(
              borderRadius: BorderRadius.circular(
                OoTokens.of(context).look.controlRadius,
              ),
              boxShadow: kElevationToShadow[6],
            ),
            child: ConstrainedBox(
              constraints: const BoxConstraints(minHeight: 48),
              child: action,
            ),
          ),
        ),
    ],
  );
}

/// What a row of a list is on a phone: its name, what is wrong or wanted, and one line of the
/// rest.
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

/// A row of badges: all of them, or on a phone the first and "+6", which shows the rest.
class OoBadgeLine extends StatefulWidget {
  const OoBadgeLine({
    required this.children,
    this.first = 1,
    this.spacing = 4,
    this.runSpacing = 2,
    super.key,
  });

  final List<Widget> children;

  /// How many a phone shows before "+6".
  final int first;
  final double spacing;
  final double runSpacing;

  @override
  State<OoBadgeLine> createState() => _OoBadgeLineState();
}

class _OoBadgeLineState extends State<OoBadgeLine> {
  bool _all = false;

  @override
  Widget build(BuildContext context) {
    final all = widget.children;
    final more = all.length - widget.first;
    // One left over takes no more room than the button that would show it.
    final fold = onPhone(context) && !_all && more > 1;
    return Wrap(
      spacing: widget.spacing,
      runSpacing: widget.runSpacing,
      crossAxisAlignment: WrapCrossAlignment.center,
      children: [
        ...fold ? all.take(widget.first) : all,
        if (fold)
          TextButton(
            style: TextButton.styleFrom(
              minimumSize: const Size.square(ooTouch),
              padding: const EdgeInsets.symmetric(horizontal: 8),
            ),
            onPressed: () => setState(() => _all = true),
            child: Text('+$more', semanticsLabel: 'Show $more more'),
          ),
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

/// The room around a page's list: a phone gives the width to the rows, and leaves the page's
/// action its place under them.
EdgeInsets ooListPadding(BuildContext context, {double wide = 24}) =>
    onPhone(context)
    ? const EdgeInsets.fromLTRB(8, 4, 8, ooUnderAction)
    : EdgeInsets.fromLTRB(wide, 8, wide, wide);

/// A card of a list, whole on a wide window. On a phone it is [brief]; a press opens it
/// ([onOpen]), or unfolds [child] where it opens nothing, and the arrow always unfolds it.
class OoBriefCard extends StatefulWidget {
  const OoBriefCard({
    required this.brief,
    required this.child,
    this.onOpen,
    this.wide,
    this.open = false,
    super.key,
  });

  final OoBrief brief;

  /// What unfolds under the brief lines.
  final Widget child;

  /// The card of a wide window; [child] in a padded card when null.
  final Widget? wide;
  final VoidCallback? onOpen;

  /// Whether it is unfolded at first, as the only one a link asks for.
  final bool open;

  @override
  State<OoBriefCard> createState() => _OoBriefCardState();
}

class _OoBriefCardState extends State<OoBriefCard> {
  late bool _open = widget.open;

  void _toggle() => setState(() => _open = !_open);

  @override
  Widget build(BuildContext context) {
    if (!onPhone(context)) {
      return widget.wide ??
          Card(
            child: Padding(
              padding: const EdgeInsets.all(12),
              child: widget.child,
            ),
          );
    }
    return Card(
      margin: const EdgeInsets.symmetric(vertical: 3),
      clipBehavior: Clip.antiAlias,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        mainAxisSize: MainAxisSize.min,
        children: [
          InkWell(
            onTap: widget.onOpen ?? _toggle,
            child: Padding(
              padding: const EdgeInsets.fromLTRB(12, 4, 4, 4),
              child: OoBriefLines(
                widget.brief,
                trailing: OoUnfold(
                  open: _open,
                  name: widget.brief.name,
                  onPressed: _toggle,
                ),
              ),
            ),
          ),
          if (_open)
            Padding(
              padding: const EdgeInsets.fromLTRB(12, 0, 12, 12),
              child: widget.child,
            ),
        ],
      ),
    );
  }
}

/// The arrow of a brief row, which shows what the row leaves out.
class OoUnfold extends StatelessWidget {
  const OoUnfold({
    required this.open,
    required this.name,
    required this.onPressed,
    super.key,
  });

  final bool open;
  final String name;
  final VoidCallback onPressed;

  @override
  Widget build(BuildContext context) => Semantics(
    expanded: open,
    child: IconButton(
      tooltip: '${open ? 'Less' : 'More'} about $name',
      constraints: const BoxConstraints.tightFor(
        width: ooTouch,
        height: ooTouch,
      ),
      padding: EdgeInsets.zero,
      icon: Icon(open ? Icons.expand_less : Icons.expand_more),
      onPressed: onPressed,
    ),
  );
}
