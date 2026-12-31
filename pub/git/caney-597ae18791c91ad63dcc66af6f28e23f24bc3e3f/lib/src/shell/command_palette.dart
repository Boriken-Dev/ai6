import 'dart:async';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import 'reach.dart';
import 'reveal.dart';
import 'shell_look.dart';
import 'shell_words.dart';
import 'table_filters.dart' show foldForSearch;
import 'tool_button.dart' show compactnessOf;

/// Something the palette can do.
@immutable
class CommandItem {
  const CommandItem({
    this.id,
    required this.label,
    this.detail,
    this.icon,
    this.symbol,
    this.keywords = const [],
    this.group,
    required this.run,
  });

  /// What the palette knows it by when the list is asked again; without one, its label and group.
  final String? id;

  /// What it is called; the palette filters on it and shows it.
  final String label;

  /// A second line, also filtered on.
  final String? detail;

  final IconData? icon;

  /// A widget drawn in place of [icon], about 18 logical pixels, in the row's colour.
  final Widget? symbol;

  /// Words the filter also matches, after the label and the detail; never shown.
  final List<String> keywords;

  /// The heading the row is listed under. Rows with none come first, then each group in the order
  /// its first row comes.
  final String? group;

  /// What choosing it does. The palette has been closed when this runs.
  final VoidCallback run;
}

/// Answers a query with the commands to show, now or later. The palette shows exactly what it
/// returns, in its order.
typedef CommandSource = FutureOr<List<CommandItem>> Function(String query);

/// A field and a list of commands under it: type to narrow the list, Up and Down to choose, Enter
/// to run the chosen one, Escape to close.
///
/// Give [items] to have the palette filter them (every word typed must be in a label or detail;
/// a label equal to the text comes first, then labels that begin with it), or a [source] to
/// have it asked for each query; one of the two. An answer from a [source] that comes after a
/// newer query was typed is dropped. Only the first [limit] that match are drawn, under their headings, and
/// the count over them says how many there are. [onClose] is called when
/// the palette should go, before a command runs.
///
/// When [refresh] tells, the items are filtered again, or the source asked again, for the text as
/// typed; the chosen row stays chosen while it is there ([CommandItem.id], else its label and
/// group), else the first is, and the rows stay on screen until the source answers.
class CommandPalette extends StatefulWidget {
  const CommandPalette({
    super.key,
    this.items,
    this.source,
    this.refresh,
    this.onClose,
    this.limit = 100,
  }) : assert(
         (items == null) != (source == null),
         'give items or a source, not both and not neither',
       );

  /// The key of the row at [index] in the list as drawn.
  static Key rowKey(int index) => ValueKey('command $index');

  final List<CommandItem>? items;
  final CommandSource? source;

  /// Tells when the items or what the source answers have changed.
  final Listenable? refresh;

  final VoidCallback? onClose;
  final int limit;

  @override
  State<CommandPalette> createState() => _CommandPaletteState();
}

class _CommandPaletteState extends State<CommandPalette> {
  final _controller = TextEditingController();
  final _scroll = ScrollController();
  late final FocusNode _node = FocusNode(
    debugLabel: 'command palette',
    onKeyEvent: _key,
  );

  List<CommandItem> _results = const [];
  bool _pending = false, _failed = false, _used = false;
  int _chosen = 0, _asked = 0;
  var _rows = <GlobalKey>[];

  @override
  void initState() {
    super.initState();
    widget.refresh?.addListener(_again);
    _refresh('');
  }

  @override
  void didUpdateWidget(CommandPalette old) {
    super.didUpdateWidget(old);
    if (old.refresh != widget.refresh) {
      old.refresh?.removeListener(_again);
      widget.refresh?.addListener(_again);
    }
    if (old.items != widget.items || old.source != widget.source) {
      _refresh(_controller.text, again: true);
    }
  }

  @override
  void dispose() {
    widget.refresh?.removeListener(_again);
    _asked++;
    _node.dispose();
    _scroll.dispose();
    _controller.dispose();
    super.dispose();
  }

  /// The list asked again for the text as typed, keeping the chosen row and the rows on screen.
  void _again() {
    if (!mounted) return;
    setState(() => _refresh(_controller.text, again: true));
  }

  Object? get _chosenRow {
    final visible = _visible;
    return _chosen < visible.length ? _same(visible[_chosen]) : null;
  }

  static Object _same(CommandItem item) => item.id ?? (item.label, item.group);

  void _choose(Object? kept) {
    final at = kept == null
        ? -1
        : _visible.indexWhere((item) => _same(item) == kept);
    _chosen = at < 0 ? 0 : at;
  }

  /// Filters the items for [query], or asks the source; [again] keeps the rows shown until the
  /// answer, and the row chosen by then.
  void _refresh(String query, {bool again = false}) {
    final source = widget.source;
    if (source == null) {
      final keep = again ? _chosenRow : null;
      _results = _filter(widget.items!, query);
      _choose(keep);
      return;
    }
    final asked = ++_asked;
    if (!again) {
      _results = const [];
      _pending = true;
      _failed = false;
      _chosen = 0;
    }
    void answer(List<CommandItem>? items) {
      if (!mounted || asked != _asked) return;
      setState(() {
        final keep = _chosenRow;
        _pending = false;
        _failed = items == null;
        _results = items ?? const [];
        _choose(keep);
      });
    }

    Future<List<CommandItem>>.sync(() => source(query))
        .then(answer, onError: (Object _) => answer(null));
  }

  static List<CommandItem> _filter(List<CommandItem> items, String query) {
    final text = foldForSearch(query).trim();
    // A copy: the app may change its list before it tells.
    if (text.isEmpty) return List.of(items);
    final words = text.split(RegExp(r'\s+'));
    final ranked =
        <(int, int, CommandItem)>[
          for (final (index, item) in items.indexed)
            if (words.every(
              foldForSearch(
                '${item.label} ${item.detail ?? ''} ${item.keywords.join(' ')}',
              ).contains,
            ))
              (_rank(foldForSearch(item.label), text), index, item),
        ]..sort(
          (a, b) => a.$1 != b.$1 ? a.$1.compareTo(b.$1) : a.$2.compareTo(b.$2),
        );
    return [for (final (_, _, item) in ranked) item];
  }

  static int _rank(String label, String text) => label == text
      ? 0
      : label.startsWith(text)
      ? 1
      : 2;

  List<CommandItem> get _visible =>
      _grouped(_results.take(widget.limit).toList());

  /// [items] with the ungrouped first, then each group where its first row comes, the order kept
  /// within each.
  static List<CommandItem> _grouped(List<CommandItem> items) {
    if (items.every((item) => item.group == null)) return items;
    final groups = <String?, List<CommandItem>>{null: []};
    for (final item in items) {
      groups.putIfAbsent(item.group, () => []).add(item);
    }
    return [for (final rows in groups.values) ...rows];
  }

  KeyEventResult _key(FocusNode node, KeyEvent event) {
    if (event is KeyUpEvent) return KeyEventResult.ignored;
    // An input method's own Enter, arrows and Escape while it composes a word.
    if (_controller.value.isComposingRangeValid) return KeyEventResult.ignored;
    final key = event.logicalKey;
    if (key == LogicalKeyboardKey.arrowDown) {
      _move(1);
    } else if (key == LogicalKeyboardKey.arrowUp) {
      _move(-1);
    } else if (key == LogicalKeyboardKey.escape) {
      widget.onClose?.call();
    } else if (isOk(key)) {
      _runChosen();
    } else {
      return KeyEventResult.ignored;
    }
    return KeyEventResult.handled;
  }

  void _move(int step) {
    final count = _visible.length;
    if (count == 0) return;
    setState(() => _chosen = (_chosen + step) % count);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted || _chosen >= _rows.length) return;
      revealRow(
        _scroll,
        _rows[_chosen].currentContext,
        first: _chosen == 0,
        last: _chosen == _rows.length - 1,
      );
    });
  }

  void _runChosen() {
    final visible = _visible;
    if (_chosen < visible.length) _run(visible[_chosen]);
  }

  void _run(CommandItem item) {
    if (_used) return;
    _used = true;
    scheduleMicrotask(() => _used = false);
    widget.onClose?.call();
    item.run();
  }

  @override
  Widget build(BuildContext context) =>
      SelectionContainer.disabled(child: _built(context));

  Widget _built(BuildContext context) {
    final words = ShellWords.of(context);
    final tokens = LookTokens.of(context);
    final look = ShellLook.of(context);
    final theme = Theme.of(context);
    final dense = compactnessOf(context) > .5;
    final visible = _visible;
    if (_rows.length != visible.length) {
      _rows = [for (var i = 0; i < visible.length; i++) GlobalKey()];
    }
    final message = _pending
        ? words.paletteSearching
        : _failed
        ? words.paletteFailed
        : _results.isEmpty
        ? words.paletteNothing
        : visible.length < _results.length
        ? words.paletteFirst(visible.length, _results.length)
        : words.paletteResults(_results.length);
    return ConstrainedBox(
      constraints: const BoxConstraints(maxWidth: 560, maxHeight: 480),
      child: Material(
        color: tokens.raised,
        clipBehavior: Clip.antiAlias,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(tokens.radius),
          side: BorderSide(color: tokens.border),
        ),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Padding(
              padding: const EdgeInsets.all(12),
              child: Semantics(
                label: words.paletteLabel,
                child: TextField(
                  controller: _controller,
                  focusNode: _node,
                  autofocus: true,
                  textInputAction: TextInputAction.done,
                  style: dense ? theme.textTheme.bodyMedium : null,
                  decoration: InputDecoration(
                    hintText: words.paletteHint,
                    isDense: dense,
                    // Even above and below, so that the text is at the height of the icon.
                    contentPadding: EdgeInsets.symmetric(
                      vertical: dense ? 8 : 12,
                    ),
                    border: dense ? const OutlineInputBorder() : null,
                    prefixIcon: Icon(Icons.search, size: dense ? 18 : null),
                    prefixIconConstraints: dense
                        ? const BoxConstraints(minWidth: 38, minHeight: 36)
                        : null,
                  ),
                  onChanged: (query) => setState(() => _refresh(query)),
                  onSubmitted: (_) => _runChosen(),
                ),
              ),
            ),
            Padding(
              padding: const EdgeInsetsDirectional.fromSTEB(16, 0, 16, 8),
              child: Semantics(
                liveRegion: true,
                child: Text(
                  message,
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis,
                  style: theme.textTheme.bodySmall?.copyWith(
                    color: tokens.muted,
                  ),
                ),
              ),
            ),
            Flexible(
              child: SingleChildScrollView(
                controller: _scroll,
                primary: false,
                padding: const EdgeInsets.only(bottom: 6),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    for (final (index, item) in visible.indexed) ...[
                      if (item.group != null &&
                          (index == 0 ||
                              visible[index - 1].group != item.group))
                        _Heading(item.group!),
                      Semantics(
                        key: CommandPalette.rowKey(index),
                        button: true,
                        selected: index == _chosen,
                        child: Material(
                          color: index == _chosen
                              ? look.selected
                              : Colors.transparent,
                          child: InkWell(
                            canRequestFocus: false,
                            onTap: () => _run(item),
                            child: Padding(
                              key: _rows[index],
                              padding: EdgeInsetsDirectional.symmetric(
                                horizontal: 16,
                                vertical: 8 - 2 * compactnessOf(context),
                              ),
                              child: _Row(item: item, chosen: index == _chosen),
                            ),
                          ),
                        ),
                      ),
                    ],
                  ],
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _Row extends StatelessWidget {
  const _Row({required this.item, required this.chosen});

  final CommandItem item;
  final bool chosen;

  @override
  Widget build(BuildContext context) {
    final look = ShellLook.of(context);
    final tokens = LookTokens.of(context);
    final text = Theme.of(context).textTheme;
    final main = chosen ? look.onSelected : tokens.text;
    final quiet = chosen ? look.onSelected : tokens.muted;
    // For a pointer the detail is beside the label, and a row is one line.
    final dense = compactnessOf(context) > .5;
    final label = Text(
      item.label,
      maxLines: 1,
      overflow: TextOverflow.ellipsis,
      style: (dense ? text.bodyMedium : text.bodyLarge)?.copyWith(color: main),
    );
    final detail = item.detail == null
        ? null
        : Text(
            item.detail!,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: text.bodySmall?.copyWith(color: quiet),
          );
    return Row(
      children: [
        if (item.symbol != null || item.icon != null) ...[
          IconTheme.merge(
            data: IconThemeData(color: quiet, size: 18),
            child: item.symbol ?? Icon(item.icon),
          ),
          const SizedBox(width: 12),
        ],
        Expanded(
          child: dense
              ? LayoutBuilder(
                  builder: (context, room) => Row(
                    crossAxisAlignment: CrossAxisAlignment.baseline,
                    textBaseline: TextBaseline.alphabetic,
                    children: [
                      Flexible(child: label),
                      if (detail != null) ...[
                        const SizedBox(width: 10),
                        ConstrainedBox(
                          constraints: BoxConstraints(
                            maxWidth: room.maxWidth * .45,
                          ),
                          child: detail,
                        ),
                      ],
                    ],
                  ),
                )
              : Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [label, ?detail],
                ),
        ),
      ],
    );
  }
}

/// A group's heading over its rows.
class _Heading extends StatelessWidget {
  const _Heading(this.text);

  final String text;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsetsDirectional.fromSTEB(16, 10, 16, 4),
    child: Semantics(
      header: true,
      child: Text(
        text,
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
        style: Theme.of(context).textTheme.labelMedium
            ?.copyWith(color: LookTokens.of(context).muted),
      ),
    ),
  );
}

/// Shows a [CommandPalette] in a dialog near the top of the window, closed by Escape, by a
/// click outside it and by choosing a command.
Future<void> showCommandPalette(
  BuildContext context, {
  List<CommandItem>? items,
  CommandSource? source,
  Listenable? refresh,
  int limit = 100,
}) => showDialog<void>(
  context: context,
  builder: (dialog) => Dialog(
    alignment: Alignment.topCenter,
    insetPadding: const EdgeInsets.fromLTRB(16, 64, 16, 16),
    backgroundColor: Colors.transparent,
    elevation: 0,
    child: CommandPalette(
      items: items,
      source: source,
      refresh: refresh,
      limit: limit,
      onClose: () => Navigator.of(dialog).pop(),
    ),
  ),
);
