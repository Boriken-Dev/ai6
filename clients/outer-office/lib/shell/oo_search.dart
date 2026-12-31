import 'package:caney/shell.dart';
import 'package:material_ui/material_ui.dart';

import '../routes/oo_filters.dart' show routeChipWords;
import '../theme/oo_icon.dart';
import '../theme/oo_tokens.dart';
import '../widgets/in_terminal.dart';

enum OoSearchGroup {
  pages('Pages'),
  settings('Settings'),
  entities('Loaded entities'),
  actions('Actions');

  const OoSearchGroup(this.label);
  final String label;
}

/// A searchable destination or command supplied by the app.
class OoSearchEntry {
  const OoSearchEntry(
    this.group,
    this.icon,
    this.title,
    this.detail,
    this.open, {
    this.keywords = '',
  });

  final OoSearchGroup group;
  final OoIconName icon;
  final String title;
  final String detail;
  final VoidCallback open;
  final String keywords;

  int? match(String query, List<String> words) {
    final label = title.toLowerCase();
    final aliases = keywords.toLowerCase();
    final searchable = '$label ${detail.toLowerCase()} $aliases';
    if (!words.every(searchable.contains)) return null;
    if (label == query || aliases.split(' ').contains(query)) return 0;
    if (label.startsWith(query)) return 1;
    return 2;
  }
}

/// What the palette says about what it found, in this app's words: how many results of how many
/// there were, and which kind.
class OoSearchWords extends ShellWords {
  OoSearchWords._([this._rows, this._bareChips = false]);

  static final instance = OoSearchWords._();

  /// The words of a list's bar, which says how many there are as [rows] does. With
  /// [bareChips] a chip says its value alone, for a list with one field.
  static OoSearchWords counting(String rows, {bool bareChips = false}) =>
      OoSearchWords._(rows, bareChips);

  final String? _rows;
  final bool _bareChips;

  @override
  String filteredRows(int shown, int total) =>
      _rows ?? super.filteredRows(shown, total);

  // App-wide: the bar's own dialog reads the words above it.
  @override
  String filterValue(String facet, String value) =>
      _bareChips ? value : routeChipWords(facet, value);

  /// Set by the search each time it answers.
  bool actions = false;

  // The one panel of the frame is Moneypenny's: its bar's buttons say so.
  @override
  String get panelMenu => 'Moneypenny menu';

  @override
  String get panelFocus => 'Expand';

  @override
  String get panelRestore => 'Back to the side';

  @override
  String get panelClose => 'Hide Moneypenny';

  @override
  String get paletteHint => 'Search or type > for actions';

  @override
  String get paletteNothing =>
      actions ? 'No matching actions' : 'No matches in the loaded board';

  String get _what => actions ? 'actions' : 'results in the loaded board';

  @override
  String paletteResults(int count) =>
      actions ? 'Matching actions' : 'Results in the loaded board';

  @override
  String paletteFirst(int shown, int count) => 'First $shown of $count $_what';
}

/// Opens the palette from outside the search (the keyboard shortcut).
class OoSearchController {
  VoidCallback? _open;

  /// Opens the palette, if the search is on screen.
  void open() => _open?.call();
}

/// This app's keyboard shortcuts, the ones of the page; Moneypenny's chords are
/// `ChatShortcut`s, taken by one handler that can tell AltGr from a chord.
final ooShortcuts = ShortcutTable([
  const ShortcutSpec(
    id: 'palette',
    what: 'Open the command palette',
    keys: 'Mod+K',
  ),
  const ShortcutSpec.note(
    id: 'chat',
    what: 'Ask Moneypenny, or hide her',
    shown: 'Ctrl+Alt+I',
  ),
  const ShortcutSpec.note(
    id: 'chat-expand',
    what: 'Give Moneypenny the work area',
    shown: 'Ctrl+Alt+Shift+I',
  ),
  const ShortcutSpec.note(
    id: 'chat-window',
    what: 'Pop Moneypenny out',
    shown: 'Ctrl+Alt+O',
  ),
]);

/// Binds [ooShortcuts] around [child]: Ctrl+K (Cmd+K on macOS) opens the palette, except in a
/// text field or a terminal, which keep it for themselves.
class OoShortcuts extends StatelessWidget {
  const OoShortcuts({required this.search, required this.child, super.key});

  final OoSearchController search;
  final Widget child;

  @override
  Widget build(BuildContext context) => CallbackShortcuts(
    bindings: ooShortcuts.bindings(
      {'palette': search.open},
      leaveTo: (focused) =>
          focused.widget is EditableText ||
          focused.findAncestorWidgetOfExactType<EditableText>() != null ||
          inTerminal(focused),
    ),
    child: child,
  );
}

/// The top bar's search affordance and command palette (caney's [CommandPalette]). The app
/// supplies results and handles their activation.
class OoSearch extends StatefulWidget {
  const OoSearch({
    required this.entries,
    required this.changes,
    required this.limit,
    required this.expanded,
    this.controller,
    super.key,
  });

  final Iterable<OoSearchEntry> Function() entries;
  final Listenable changes;
  final int limit;
  final bool expanded;
  final OoSearchController? controller;

  static const hint = 'Search pages, settings and loaded items…';
  static const tooltip = 'Open command palette';

  @override
  State<OoSearch> createState() => _OoSearchState();
}

/// Whether [focused] is a terminal or a text input, which keep Ctrl+K for themselves (a shell
/// and an editor both use it to kill a line) and are never taken from by the palette.
bool focusTakesKeys(FocusNode? focused) {
  final context = focused?.context;
  if (context == null) return false;
  return context.widget is EditableText ||
      context.findAncestorWidgetOfExactType<EditableText>() != null ||
      inTerminal(context);
}

class _OoSearchState extends State<OoSearch> {
  bool _isOpen = false;

  @override
  void initState() {
    super.initState();
    widget.controller?._open = _open;
  }

  @override
  void didUpdateWidget(OoSearch old) {
    super.didUpdateWidget(old);
    if (old.controller != widget.controller) {
      old.controller?._open = null;
      widget.controller?._open = _open;
    }
  }

  @override
  void dispose() {
    widget.controller?._open = null;
    super.dispose();
  }

  Future<void> _open() async {
    if (_isOpen || !mounted) return;
    _isOpen = true;
    try {
      await showCommandPalette(
        context,
        source: _source,
        refresh: widget.changes,
        limit: widget.limit,
      );
    } finally {
      _isOpen = false;
    }
  }

  bool _actionsOnly(String input) => input.trimLeft().startsWith('>');

  /// The results for [input], in the order the search always had: exact title or alias first, then
  /// prefix, then the rest, each in the app's order; `>` asks for actions only, and with nothing
  /// typed only the pages are offered.
  List<CommandItem> _source(String input) {
    final actions = _actionsOnly(input);
    final text = input.trim().toLowerCase();
    final query = actions ? text.substring(1).trim() : text;
    final words = query.isEmpty
        ? const <String>[]
        : query.split(RegExp(r'\s+'));
    final ranked =
        <(int, int, OoSearchEntry)>[
          for (final (index, entry) in widget.entries().indexed)
            if ((entry.group == OoSearchGroup.actions) == actions &&
                (query.isNotEmpty ||
                    actions ||
                    entry.group == OoSearchGroup.pages))
              if (entry.match(query, words) case final rank?)
                (rank, index, entry),
        ]..sort(
          (a, b) => a.$1 == b.$1 ? a.$2.compareTo(b.$2) : a.$1.compareTo(b.$1),
        );
    OoSearchWords.instance.actions = actions;
    return [
      for (final (_, _, entry) in ranked)
        CommandItem(
          id: '${entry.group.name}/${entry.title}/${entry.detail}',
          label: entry.title,
          detail: entry.detail.isEmpty ? null : entry.detail,
          symbol: OoIcon(entry.icon),
          keywords: entry.keywords.isEmpty
              ? const []
              : entry.keywords.split(' '),
          group: entry.group.label,
          run: entry.open,
        ),
    ];
  }

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    return widget.expanded
        ? Semantics(
            // Its own entry for a screen reader: the bar's title would take it in as words.
            container: true,
            button: true,
            label: 'Search',
            child: Material(
              color: tokens.raised,
              shape: StadiumBorder(side: BorderSide(color: tokens.border)),
              clipBehavior: Clip.antiAlias,
              child: InkWell(
                onTap: _open,
                child: ExcludeSemantics(
                  child: SizedBox(
                    height: 44,
                    child: Row(
                      children: [
                        const SizedBox(width: 16),
                        IconTheme.merge(
                          data: IconThemeData(color: tokens.muted, size: 18),
                          child: const OoIcon(OoIconName.search),
                        ),
                        const SizedBox(width: 12),
                        Expanded(
                          child: Text(
                            OoSearch.hint,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(color: tokens.muted, fontSize: 14),
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            ),
          )
        : IconButton(
            tooltip: OoSearch.tooltip,
            onPressed: _open,
            icon: const OoIcon(OoIconName.search),
          );
  }
}
