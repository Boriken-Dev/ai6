// A JSON, YAML or TOML file as a FileView shows it: a tree, with the chosen value whole below it.
import 'dart:async';
import 'dart:convert';

import 'package:material_ui/material_ui.dart';

import '../code/colours.dart' show codeStyle;
import '../code/syntax.dart' show CodeKind;
import '../look/look_tokens.dart';
import '../shell/copy.dart';
import '../shell/item_tree.dart';
import '../shell/shell_words.dart';
import '../shell/tool_button.dart';
import 'file.dart';
import 'find.dart';
import 'find_marks.dart';
import 'parts.dart';
import 'text_view.dart' show viewerCode;
import 'tree_data.dart';
import 'tree_toml.dart' deferred as toml;
import 'tree_yaml.dart' deferred as yaml;

/// The most code units that are read as a tree: all is read before any is shown.
const _mostJson = 8 * 1024 * 1024, _mostOther = 1024 * 1024;

const _formats = {
  'application/json': 'JSON',
  'application/yaml': 'YAML',
  'application/toml': 'TOML',
};

/// A file cut off is no tree: it is read as text.
bool isTree(ViewedFile file) =>
    !file.cut &&
    _formats.containsKey(file.type) &&
    (file.text?.trim().isNotEmpty ?? false);

/// What JSON files read as, so that it is read once.
final _read = Expando<({Object? value})>();

/// Whether a file is opened as a tree: a JSON that does not read as one, with comments say, opens as its source.
bool opensAsTree(ViewedFile file) {
  if (file.type != 'application/json' || file.text!.length > _mostJson) {
    return true;
  }
  try {
    _read[file] = (value: jsonDecode(file.text!));
    return true;
  } on FormatException {
    return false;
  }
}

/// The values of [file] as a tree; [onSource] shows the text instead.
class TreeKindView extends StatefulWidget {
  const TreeKindView({
    super.key,
    required this.file,
    required this.find,
    required this.tools,
    required this.onSource,
  });

  final ViewedFile file;
  final FindController find;
  final ValueNotifier<List<Widget>> tools;
  final VoidCallback onSource;

  @override
  State<TreeKindView> createState() => _TreeKindViewState();
}

class _TreeKindViewState extends State<TreeKindView> {
  final _tree = TreeController();

  TreeNode? _root;

  /// Why the file was not read, as the parser said; empty for a file too large.
  String? _failed;
  var _beyond = false;
  var _asked = 0;

  /// The chosen row's id, and which match in it was gone to.
  String? _selected;
  TreeNode? _chosen;
  var _nth = -1;

  /// All rows there can be, for search, made as it is first asked.
  List<TreeNode>? _all;

  late final _search = ListFind(
    length: () => _rows.length,
    text: (i) => _words(_rows[i]),
    reveal: _reveal,
  );

  @override
  void initState() {
    super.initState();
    _load();
    _search.addListener(_drawAgain);
    widget.find.attach(_search);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _offer();
    });
  }

  @override
  void didUpdateWidget(TreeKindView old) {
    super.didUpdateWidget(old);
    if (old.file.text != widget.file.text ||
        old.file.type != widget.file.type) {
      _load();
    }
  }

  @override
  void dispose() {
    _search.removeListener(_drawAgain);
    widget.find.detach(_search);
    _search.dispose();
    _tree.dispose();
    super.dispose();
  }

  void _drawAgain() {
    if (mounted) setState(() {});
  }

  void _offer() {
    widget.tools.value = [
      Builder(
        builder: (context) => ToolButton(
          icon: Icons.copy,
          tooltip: ShellWords.of(context).viewCopyAll,
          onPressed: () => unawaited(copyAndSay(context, widget.file.text!)),
        ),
      ),
    ];
  }

  Future<void> _load() async {
    final file = widget.file;
    final asked = ++_asked;
    final text = file.text!;
    final json = file.type == 'application/json';
    Object? value;
    String? failed;
    try {
      if (text.length > (json ? _mostJson : _mostOther)) {
        failed = '';
      } else if (json) {
        value = (_read[file] ?? (value: jsonDecode(text))).value;
      } else if (file.type == 'application/yaml') {
        await yaml.loadLibrary();
        value = yaml.readYaml(text);
        if (tooManyValues(value)) failed = '';
      } else {
        await toml.loadLibrary();
        value = toml.readToml(text);
      }
    } on Object catch (error) {
      // What a parser throws for a text that is not its own, or that is nested too deep for it.
      final said = error is FormatException ? error.message : '$error';
      final line = said.split('\n').first;
      failed = line.length > 160 ? '${line.substring(0, 160)}…' : line;
      if (error is StackOverflowError) failed = '';
    }
    if (!mounted || asked != _asked) return;
    final beyond = failed == null && beyondTree(value);
    setState(() {
      _root = failed == null ? TreeNode.root(value) : null;
      _failed = failed;
      _beyond = beyond;
      _all = null;
      // The row at the same place stays chosen, with what it holds now.
      _chosen = _selected == null ? null : _find(_selected!);
      _nth = -1;
    });
    _search.changed();
  }

  List<TreeNode> get _roots {
    final root = _root!;
    return root.children.isEmpty ? [root] : root.children;
  }

  TreeNode? _find(String id) {
    for (final node in _rows) {
      if (node.id == id) return node;
    }
    return null;
  }

  /// Every row, open or not, in the order they are drawn.
  List<TreeNode> get _rows {
    if (_all case final all?) return all;
    if (_root == null) return const [];
    final all = <TreeNode>[];
    final left = _roots.reversed.toList();
    while (left.isNotEmpty && all.length < 100000) {
      final node = left.removeLast();
      all.add(node);
      left.addAll(node.children.reversed);
    }
    return _all = all;
  }

  String _words(TreeNode node) {
    if (node.left > 0) return '';
    final name = node.name;
    return name == null ? node.shown : '$name: ${node.shown}';
  }

  void _reveal(int row, int nth) {
    final node = _rows[row];
    setState(() {
      _selected = node.id;
      _chosen = node;
      _nth = nth;
    });
    _tree.show(node.id, within: node.within);
  }

  void _select(TreeNode node) {
    if (node.left > 0) return;
    setState(() {
      _selected = node.id;
      _chosen = node;
      _nth = -1;
    });
  }

  List<ShellMenuItem> _menu(TreeNode node) {
    final words = ShellWords.of(context);
    if (node.left > 0) return const [];
    return [
      ShellMenuItem(
        label: words.viewCopyValue,
        icon: Icons.copy,
        onPressed: () => unawaited(copyAndSay(context, node.text)),
      ),
      ShellMenuItem(
        label: words.viewCopyPath,
        onPressed: () => unawaited(copyAndSay(context, node.path)),
      ),
    ];
  }

  CodeKind _kind(Object? value) => switch (value) {
    String() => CodeKind.string,
    num() => CodeKind.number,
    bool() || null => CodeKind.literal,
    Map() || List() => CodeKind.comment,
    _ => CodeKind.plain,
  };

  TreeRow _row(BuildContext context, TreeNode node) {
    final look = LookTokens.of(context);
    final style = viewerCode(context);
    if (node.left > 0) {
      return TreeRow(
        title: Text(
          ShellWords.of(context).viewTreeMore(node.left),
          style: style.copyWith(color: look.muted),
        ),
      );
    }
    Widget title = Text.rich(
      TextSpan(
        style: style,
        children: [
          if (node.name case final name?) ...[
            TextSpan(text: name, style: codeStyle(CodeKind.keyword, look)),
            const TextSpan(text: ': '),
          ],
          TextSpan(text: node.shown, style: codeStyle(_kind(node.value), look)),
        ],
      ),
      textDirection: TextDirection.ltr,
      maxLines: 1,
      overflow: TextOverflow.ellipsis,
    );
    if (!_search.query.isEmpty) {
      title = FindMarked(
        query: _search.query,
        current: node.id == _selected && _search.current != null && _nth >= 0
            ? _nth
            : null,
        reveal: _search.shows,
        child: title,
      );
    }
    return TreeRow(title: title);
  }

  /// The chosen value whole, with its place.
  Widget _whole(BuildContext context, TreeNode node) {
    final look = LookTokens.of(context);
    final words = ShellWords.of(context);
    return ColoredBox(
      color: look.raised,
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxHeight: 96),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Expanded(
              child: SingleChildScrollView(
                padding: const EdgeInsets.symmetric(
                  horizontal: 12,
                  vertical: 6,
                ),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      node.path,
                      textDirection: TextDirection.ltr,
                      style: TextStyle(color: look.muted, fontSize: 12),
                    ),
                    Text(node.preview, style: viewerCode(context)),
                  ],
                ),
              ),
            ),
            ToolButton(
              icon: Icons.copy,
              tooltip: words.viewCopyValue,
              onPressed: () => unawaited(copyAndSay(context, node.text)),
            ),
          ],
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final words = ShellWords.of(context);
    final format = _formats[widget.file.type]!;
    if (_failed case final why?) {
      return NotShown(
        why: why.isEmpty
            ? words.viewTooLarge(format)
            : words.viewUnreadable(format, why),
        onSource: widget.onSource,
      );
    }
    if (_root == null) return const SizedBox.expand();
    final chosen = _chosen;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (_beyond)
          CutNote(what: words.viewTreeCut, onSource: widget.onSource),
        Expanded(
          child: ItemTree<TreeNode>(
            roots: _roots,
            children: (node) => node.children,
            itemId: (node) => node.id,
            name: (node) =>
                node.left > 0 ? words.viewTreeMore(node.left) : _words(node),
            row: _row,
            controller: _tree,
            selected: _selected,
            onSelect: _select,
            menu: _menu,
          ),
        ),
        if (chosen != null) _whole(context, chosen),
      ],
    );
  }
}
