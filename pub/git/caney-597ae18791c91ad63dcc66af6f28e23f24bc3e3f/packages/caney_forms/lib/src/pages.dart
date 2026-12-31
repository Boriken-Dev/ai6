part of 'form.dart';

// A list, a map or a group whose form hints say `widget: pages`: a row in the
// form, and pages of its own drawn in the form's place, over one model.

/// Whether [slot] is put on pages of its own.
bool _onPages(FormFieldSlot slot) {
  if (slot.widget != 'pages') return false;
  final schema = slot.schema;
  return schema.isList ||
      schema.isOpenMap ||
      schema.hasMembers ||
      schema.oneOrManyArm != null ||
      _isPart(slot);
}

/// Whether [slot] holds the settings of a part, whose members are not its own.
bool _isPart(FormFieldSlot slot) =>
    !slot.schema.hasMembers &&
    !slot.schema.isList &&
    slot.model.fields().any((field) => field.path.startsWith('${slot.path}.'));

/// Whether each entry of the list or map [slot] describes has a page.
bool _entriesOnPages(FormFieldSlot slot) =>
    switch (slot.schema.items ?? slot.schema.values) {
      final entry? => entry.hasMembers || entry.variantTag != null,
      null => false,
    };

/// The first thing in [node], top to bottom, that takes the focus.
FocusNode? _firstIn(FocusNode node) {
  FocusNode? first;
  for (final each in node.traversalDescendants) {
    if (first == null || each.rect.top < first.rect.top) first = each;
  }
  return first;
}

/// How many entries a list or a map holds by its default.
int _defaultCount(FieldSchema schema) => switch (schema.defaultValue) {
  final List<Object?> list => list.length,
  final Map<Object?, Object?> map => map.length,
  _ => 0,
};

/// One page: the form's first, or that of a list, a map, a group or an entry.
class _FormPage {
  _FormPage(
    this.path, {
    this.entry = false,
    this.place = '',
    FormFocusController? focus,
  }) : focus = focus ?? FormFocusController();

  final String path;

  /// Whether [path] is an entry of a list or a map.
  final bool entry;

  /// `FormModel.placeOf` as it opened: another entry come to the path is
  /// another page.
  final String place;

  final FormFocusController focus;
  final node = FocusNode(
    debugLabel: 'form page',
    canRequestFocus: false,
    skipTraversal: true,
  );

  /// The rows drawn on it, by the path each opens.
  final rows = <String, FocusNode>{};

  /// The list or map it is the page of, as drawn.
  final lists = <String, FormFieldSlot>{};

  /// The lists it draws an entry a line.
  final lines = <String>{};
}

mixin _Pages on State<CaneyForm> {
  FormFocusController get _focus;
  Map<String, String> get _problems;
  bool get _held;
  HostedWords get _words;
  void _turned();

  late final _pages = [_FormPage('', focus: _focus)];

  /// Whether a page is over the first.
  bool get _deep => _pages.length > 1;

  bool get _byArrows => ShellReach.of(context).steering == Steering.arrows;

  /// Whether the focus is on something of the form, which keys then moved or
  /// a box holds: a page turned is given it.
  bool get _hasFocus {
    final focused = FocusManager.instance.primaryFocus;
    return focused is! FocusScopeNode &&
        focused?.context?.findAncestorStateOfType<_CaneyFormState>() == this;
  }

  // The model's fields by path, until it changes: a list asks of each entry.
  Map<String, FormFieldSlot>? _slotsNow;

  Map<String, FormFieldSlot> _slots() => _slotsNow ??= {
    for (final slot in widget.model.fields(words: _words)) slot.path: slot,
  };

  /// The entries of the list or map at [path], by what stays theirs as they
  /// move: the path of each.
  Map<Object, String> _entries(FormFieldSlot list) {
    final model = widget.model;
    final path = list.path;
    if (list.schema.isList) {
      final ids = model.entryIds(path);
      return {for (var i = 0; i < ids.length; i++) ids[i]: entryPath(path, i)};
    }
    return {for (final key in model.mapKeys(path)) key: keyedPath(path, key)};
  }

  _FormPage _pageOf(String path, {required bool entry}) =>
      _FormPage(path, entry: entry, place: widget.model.placeOf(path));

  /// Takes off the pages from [keep] on, which the next frame no longer draws.
  void _drop(int keep) {
    if (keep >= _pages.length) return;
    final gone = _pages.sublist(keep);
    _pages.removeRange(keep, _pages.length);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      for (final page in gone) {
        page.node.dispose();
      }
    });
  }

  void _disposePages() {
    for (final page in _pages) {
      page.node.dispose();
    }
  }

  void _open(String path, {required bool entry}) {
    final arrows = _byArrows;
    final hadFocus = _hasFocus;
    // Clear the route's focus history before hiding the old page. Otherwise
    // Flutter can restore Save and FirstFocus leaves that control alone.
    if (arrows && hadFocus) FocusManager.instance.primaryFocus?.unfocus();
    final page = _pageOf(path, entry: entry);
    setState(() => _pages.add(page));
    _turned();
    unawaited(_opened(page, focus: hadFocus && !arrows));
  }

  Future<void> _opened(_FormPage page, {required bool focus}) async {
    await WidgetsBinding.instance.endOfFrame;
    final at = page.node.context;
    if (!mounted || _pages.last != page || at == null || !at.mounted) return;
    unawaited(
      Scrollable.ensureVisible(
        at,
        alignmentPolicy: ScrollPositionAlignmentPolicy.keepVisibleAtStart,
      ),
    );
    if (focus) _firstIn(page.node)?.requestFocus();
  }

  /// A level up, to the row that was come from.
  void _up() {
    if (!_deep) return;
    final focus =
        _hasFocus || _byArrows || MediaQuery.accessibleNavigationOf(context);
    final left = _pages.last.path;
    setState(() => _drop(_pages.length - 1));
    _turned();
    unawaited(_returned(left, focus: focus));
  }

  Future<void> _returned(String left, {required bool focus}) async {
    await WidgetsBinding.instance.endOfFrame;
    if (!mounted) return;
    final row = _pages.last.rows[left];
    final at = row?.context;
    if (row == null || at == null || !at.mounted) return;
    if (focus) _firstIn(row)?.requestFocus();
    for (final policy in [
      ScrollPositionAlignmentPolicy.keepVisibleAtEnd,
      ScrollPositionAlignmentPolicy.keepVisibleAtStart,
    ]) {
      unawaited(Scrollable.ensureVisible(at, alignmentPolicy: policy));
    }
  }

  /// Leaves the pages whose list, group or entry is gone or hidden.
  void _prune() {
    if (!_deep) return;
    final slots = _slots();
    bool stands(_FormPage page) {
      if (!page.entry) {
        final slot = slots[page.path];
        return slot != null && _onPages(slot);
      }
      final list = slots[ownerPath(page.path)];
      return list != null &&
          _onPages(list) &&
          _entries(list).containsValue(page.path) &&
          widget.model.placeOf(page.path) == page.place;
    }

    var keep = 1;
    while (keep < _pages.length && stands(_pages[keep])) {
      keep++;
    }
    if (keep == _pages.length) return;
    _drop(keep);
    _turned();
  }

  /// The pages on the way to [path], and whether each is an entry's. With
  /// [box] the way is to the add box at [path].
  List<(String, bool)> _way(String path, {required bool box}) {
    final List<({String path, bool isEntry})> places;
    try {
      places = widget.model.placesTo(path);
    } on FormatException {
      return const [];
    }
    final slots = _slots();
    bool shown(({String path, bool isEntry}) place) {
      if (place.isEntry) {
        final list = slots[ownerPath(place.path)];
        return list != null && _onPages(list) && _entriesOnPages(list);
      }
      final here = slots[place.path];
      // What is said of a whole list or group is said at its row.
      return here != null && _onPages(here) && (place.path != path || box);
    }

    return [
      for (final place in places)
        if (shown(place)) (place.path, place.isEntry),
    ];
  }

  /// Turns to the pages of [way]; false where they are shown already.
  bool _turnTo(List<(String, bool)> way) {
    var keep = 1;
    while (keep < _pages.length &&
        keep <= way.length &&
        _pages[keep].path == way[keep - 1].$1) {
      keep++;
    }
    if (keep == _pages.length && keep == way.length + 1) return false;
    setState(() {
      _drop(keep);
      for (final (path, entry) in way.skip(keep - 1)) {
        _pages.add(_pageOf(path, entry: entry));
      }
    });
    _turned();
    return true;
  }

  /// Opens the page of an entry the person added, where entries have one. A
  /// name left in a map's box is added too, and opens none: they went elsewhere.
  void _added(_FormPage page, String path) {
    final list = page.lists[page.path];
    if (list == null ||
        ownerPath(path) != page.path ||
        !_entriesOnPages(list)) {
      return;
    }
    _open(path, entry: true);
  }

  /// The value of the member [name] of the entry at [path] as a row says it;
  /// null for none, and for a secret or what holds one.
  String? _said(FieldSchema entry, String path, String name) {
    final model = widget.model;
    if (entry.variantTag case final tag?) {
      // An entry of variants says its choice by the tag, and the chosen arm's members.
      final arm = entry.variantArm(model.variantName(path, entry));
      if (arm == null) return null;
      if (name != tag) return _said(arm.schema, path, name);
      return _words.armOf(path, model.fieldPath(path), entry, arm.name) ??
          arm.label;
    }
    final member = entry.member(name);
    if (member == null || model.holdsSecret(path, name, member, entry)) {
      return null;
    }
    final full = memberPath(path, name);
    final labels = widget.choicesFor == null
        ? null
        : switch (_slots()[full]) {
            final slot? => widget.choicesFor!(slot)?.labels,
            null => null,
          };
    String? one(FieldSchema schema, Object? value) => switch (value) {
      String() when labels?[value] != null => labels![value],
      // Only what is a value: nothing there, or held, reads as neither.
      String() || num() || BigInt() || bool() when schema.choices != null =>
        _words.choiceOf(full, model.fieldPath(full), schema, value)?.label ??
            schema.labelOf(value),
      bool() => value ? _words.switchedOn : _words.switchedOff,
      String() || num() || BigInt() => '$value',
      _ => null,
    };
    // What is left unset is what its schema says it is.
    final value = model.holds(full) ? model.read(full) : member.defaultValue;
    final said = value is List
        ? [
            for (final each in value)
              ?one(member.items ?? FieldSchema(const {}), each),
          ].join(', ')
        : one(member, value);
    return said == null || said.trim().isEmpty ? null : said;
  }

  /// What the members [names] say of the entry at [path], one name or a list
  /// of them, joined by commas; null where none says anything. With [written],
  /// a member left to its default says nothing.
  String? _saidOf(
    FieldSchema entry,
    String path,
    Object? names, {
    bool written = false,
  }) {
    final said = [
      for (final name in names is List ? names : [names])
        if (name is String &&
            (!written || widget.model.holds(memberPath(path, name))))
          ?_said(entry, path, name),
    ];
    return said.isEmpty ? null : said.join(', ');
  }

  /// The `rowTitle` of the entry at [path], of a list or a map on pages.
  String? _rowTitle(String path, FieldSchema entry) {
    if (!mounted) return null;
    final list = _slots()[ownerPath(path)];
    if (list == null || !_onPages(list)) return null;
    // Entries that all take a default would all be called by it.
    return _saidOf(entry, path, list.hints.node['rowTitle'], written: true);
  }

  /// What the entry at [path] of [list] is called, as the view calls it.
  String _entryName(FormFieldSlot list, String path) {
    final schema = list.schema.items ?? list.schema.values;
    final fieldPath = widget.model.fieldPath(path);
    if (schema != null) {
      if (_words.entryOf(path, fieldPath, schema) case final named?) {
        return named;
      }
    }
    final entries = _entries(list).entries.toList();
    final at = entries.indexWhere((each) => each.value == path);
    if (at < 0) return list.title;
    if (list.schema.isList) return _words.entry(list.title, at + 1);
    final key = entries[at].key as String;
    final names = list.schema.propertyNames;
    if (names == null) return key;
    final listPath = widget.model.fieldPath(list.path);
    return _words.choiceOf(list.path, listPath, list.schema, key)?.label ??
        names.labelOf(key);
  }

  /// What the pages over the first are called, the highest first.
  List<String> _names() {
    if (!_deep) return const [];
    final slots = _slots();
    return [
      for (final page in _pages.skip(1))
        if (!page.entry)
          slots[page.path]?.title ?? page.path
        else if (slots[ownerPath(page.path)] case final list?)
          _entryName(list, page.path)
        else
          page.path,
    ];
  }

  /// Whether an app bar over the form draws a Back, which goes up a page too.
  bool _barGoesBack(BuildContext context) {
    final scaffold = Scaffold.maybeOf(context);
    final bar = scaffold?.widget.appBar;
    if (scaffold == null ||
        bar is! AppBar ||
        bar.leading != null ||
        !bar.automaticallyImplyLeading ||
        scaffold.hasDrawer) {
      return false;
    }
    final route = ModalRoute.of(scaffold.context);
    // A full screen dialog's bar draws a Close instead.
    return route != null &&
        route == ModalRoute.of(context) &&
        route.impliesAppBarDismissal &&
        !(route is PageRoute && route.fullscreenDialog);
  }

  /// Where one is, over a page: the page's name, and the way back where no app
  /// bar gives one.
  Widget _head(BuildContext context, List<String> names) {
    final look = LookTokens.of(context);
    final text = Theme.of(context).textTheme;
    final words = formWords(context);
    return Padding(
      key: const Key('form-page-head'),
      padding: const EdgeInsets.only(bottom: 12),
      child: Semantics(
        container: true,
        explicitChildNodes: true,
        // A screen reader is told the page as it turns.
        scopesRoute: true,
        namesRoute: true,
        label: names.join(' › '),
        child: Row(
          children: [
            if (!_barGoesBack(context)) ...[
              IconButton(
                onPressed: _up,
                tooltip: words('form.back'),
                icon: const Icon(Icons.arrow_back),
              ),
              SizedBox(width: look.gap),
            ],
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  if (names.length > 1)
                    Text(
                      names.sublist(0, names.length - 1).join(' › '),
                      style: text.bodySmall?.copyWith(color: look.muted),
                    ),
                  Semantics(
                    header: true,
                    child: Text(
                      names.last,
                      style: text.titleMedium?.copyWith(color: look.text),
                    ),
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }

  /// The mark of a problem inside, and the arrow of what opens.
  Widget _opens(BuildContext context, String path, [String? says]) {
    final marked = widget.model.problemsIn(path, _problems).isNotEmpty;
    return Row(
      mainAxisSize: MainAxisSize.min,
      mainAxisAlignment: MainAxisAlignment.end,
      children: [
        if (marked) ...[
          Icon(
            Icons.error_outline,
            color: LookTokens.of(context).danger,
            semanticLabel: formWords(context)('form.hasProblem'),
          ),
          const SizedBox(width: 8),
        ],
        if (says != null) Flexible(child: Text(says)),
        const Icon(Icons.chevron_right),
      ],
    );
  }

  /// A row of [page] that opens the page of [path].
  Widget _row(_FormPage page, String path, Widget row) => _PageRow(
    key: _RowKey('form-page-$path', widget.model.placeOf(path)),
    rows: page.rows,
    path: path,
    child: Padding(
      padding: const EdgeInsets.only(bottom: 8),
      // Held, it looks as the fields do; the form takes the press.
      child: Opacity(
        opacity: _held ? 0.55 : 1,
        child: SettingsGroup(children: [row]),
      ),
    ),
  );

  /// The one row the list, map or group [slot] describes is.
  Widget _fieldRow(BuildContext context, _FormPage page, FormFieldSlot slot) {
    final look = LookTokens.of(context);
    final small = Theme.of(context).textTheme.bodySmall;
    final words = formWords(context);
    final path = slot.path;
    final value = widget.model.read(path);
    final count = switch (value) {
      List() => value.length,
      Map() => value.length,
      // One of a one-or-many, written alone.
      _ when slot.schema.oneOrManyArm != null && widget.model.holds(path) => 1,
      _ => null,
    };
    // A group has no entries to count; a list a host holds is only set.
    final says = slot.schema.hasMembers || _isPart(slot)
        ? null
        : switch (count) {
            null when widget.model.holds(path) => words('form.held'),
            null when _defaultCount(slot.schema) > 0 => _words.defaultIs(
              words.count('form.entries', _defaultCount(slot.schema), {
                'count': _defaultCount(slot.schema),
              }),
            ),
            null || 0 => words('form.none'),
            _ => words.count('form.entries', count, {'count': count}),
          };
    Widget prose(String said) =>
        widget.prose?.call(context, said, small?.copyWith(color: look.muted)) ??
        FormProse(said, style: small?.copyWith(color: look.muted));
    final under = [
      if (slot.help.isNotEmpty) prose(slot.help),
      if (slot.problem case final problem?)
        Text(problem, style: small?.copyWith(color: look.danger)),
      if (slot.note case final note?) prose(note),
      if (widget.unavailable[path] case final reason?) prose(reason),
    ];
    return _row(
      page,
      path,
      SettingsRow(
        title: slot.required ? _words.requiredTitle(slot.title) : slot.title,
        content: under.isEmpty
            ? null
            : Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: under,
              ),
        value: _opens(context, path, says),
        onTap: () => _open(path, entry: false),
      ),
    );
  }

  /// An entry of the page's list or map as a row, with what can be done to it.
  Widget _entryRow(
    BuildContext context,
    _FormPage page,
    FormEntrySlot entry,
    Widget standard,
  ) {
    final list = page.lists[entry.ownerPath];
    if (list == null) return standard;
    final say = formWords(context);
    final path = entry.path;
    final name = entry.title;
    final position = entry.position;
    final moves =
        position != null && widget.model.lengthOf(entry.ownerPath) > 1;
    final locked = switch (entry.lock) {
      final lock? => FormProse.plain(lock),
      null => null,
    };
    final description =
        entry.reason ??
        _saidOf(entry.schema, path, list.hints.node['rowDetail']);
    return _row(
      page,
      path,
      // Three buttons leave a narrow row no room for its title.
      LayoutBuilder(
        builder: (context, room) => SettingsRow(
          title: name,
          description: description,
          value: _opens(context, path),
          onTap: () => _open(path, entry: true),
          after: [
            if (moves && room.maxWidth < _roomForButtons)
              ToolMenu(
                // It keeps its focus as its entry moves.
                key: _RowKey(
                  'form-more-${entry.ownerPath}-$position',
                  'more ${widget.model.placeOf(path)}',
                ),
                icon: Icons.more_vert,
                tooltip: say('form.entry.actions', {'what': name}),
                items: () => [
                  ShellMenuItem(
                    label: say('form.entry.up'),
                    icon: Icons.arrow_upward,
                    onPressed: entry.moveUp,
                  ),
                  ShellMenuItem(
                    label: say('form.entry.down'),
                    icon: Icons.arrow_downward,
                    onPressed: entry.moveDown,
                  ),
                  ShellMenuItem(
                    label: locked ?? say('form.entry.remove'),
                    icon: Icons.delete_outline,
                    onPressed: entry.remove,
                  ),
                ],
              )
            else
              ...entry.buttons,
          ],
        ),
      ),
    );
  }
}

/// The width of a row from which each thing an entry can do has its button.
const _roomForButtons = 480.0;

/// Keeps the focus node of a row, to come back to.
class _PageRow extends StatefulWidget {
  const _PageRow({
    super.key,
    required this.rows,
    required this.path,
    required this.child,
  });

  final Map<String, FocusNode> rows;
  final String path;
  final Widget child;

  @override
  State<_PageRow> createState() => _PageRowState();
}

class _PageRowState extends State<_PageRow> {
  final _node = FocusNode(canRequestFocus: false, skipTraversal: true);

  @override
  void initState() {
    super.initState();
    widget.rows[widget.path] = _node;
  }

  @override
  void didUpdateWidget(_PageRow old) {
    super.didUpdateWidget(old);
    if (old.path != widget.path && old.rows[old.path] == _node) {
      old.rows.remove(old.path);
    }
    widget.rows[widget.path] = _node;
  }

  @override
  void dispose() {
    if (widget.rows[widget.path] == _node) widget.rows.remove(widget.path);
    _node.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) =>
      Focus(focusNode: _node, includeSemantics: false, child: widget.child);
}

/// Found by [name], which says the path, and matched from one build to the
/// next by [place], which stays with an entry as it moves.
final class _RowKey extends LocalKey {
  const _RowKey(this.name, this.place);

  final String name;
  final String place;

  @override
  bool operator ==(Object other) => other is _RowKey
      ? other.place == place
      : other is ValueKey<String> && other.value == name;

  @override
  int get hashCode => place.hashCode;

  @override
  String toString() => "[<'$name'>]";
}
