// FileView, the kinds it can show a file as, and the bar over them.
import 'package:caney_core/measures.dart';
import 'package:caney_core/text.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../appearance/words.dart';
import '../code/syntax.dart';
import '../look/look_tokens.dart';
import '../shell/empty_state.dart';
import '../shell/segmented_choice.dart';
import '../shell/shell_words.dart';
import '../shell/tool_button.dart';
import 'diff_kind.dart';
import 'file.dart';
import 'find.dart';
import 'find_bar.dart';
import 'markdown_view.dart';
import 'parts.dart';
import 'picture_kind.dart';
import 'table_kind.dart';
import 'text_view.dart';
import 'tree_kind.dart';

/// One way to show a file.
///
/// caney's own are [standard]. An app's are given to [FileView.kinds].
@immutable
final class FileKind {
  const FileKind({
    required this.id,
    required this.label,
    required this.shows,
    required this.build,
    this.opens = _always,
  });

  /// What it is known by, and what the person's choice is kept as. An app's kind with the id of one of caney's takes
  /// its place.
  final String id;

  /// Its name in the switch.
  final String Function(BuildContext context) label;

  /// Whether it can show the file at all.
  final bool Function(ViewedFile file) shows;

  /// Whether a file is opened with it when nothing else says so. False: it is offered in the switch only.
  final bool Function(ViewedFile file) opens;

  /// The file shown, in the room it is given; it scrolls itself.
  final Widget Function(
    BuildContext context,
    ViewedFile file,
    FileViewing viewing,
  )
  build;

  static bool _always(ViewedFile file) => true;

  /// Markdown drawn, with its headings to jump by.
  static const markdown = FileKind(
    id: 'markdown',
    label: _previewLabel,
    shows: _isMarkdown,
    build: _buildMarkdown,
  );

  /// A unified diff drawn as its changes.
  static const diff = FileKind(
    id: 'diff',
    label: _changesLabel,
    shows: isDiff,
    build: _buildDiff,
  );

  /// A picture, fitted or at its own size, zoomed and moved.
  static const picture = FileKind(
    id: 'picture',
    label: _pictureLabel,
    shows: isPicture,
    build: _buildPicture,
  );

  /// CSV and TSV as a table.
  static const table = FileKind(
    id: 'table',
    label: _tableLabel,
    shows: isTable,
    build: _buildTable,
  );

  /// JSON, YAML and TOML as a tree.
  static const tree = FileKind(
    id: 'tree',
    label: _treeLabel,
    shows: isTree,
    opens: opensAsTree,
    build: _buildTree,
  );

  /// The text as it is, with line numbers; code in colours.
  static const text = FileKind(
    id: 'text',
    label: _sourceLabel,
    shows: _isText,
    build: _buildText,
  );

  /// What is known of a file that nothing else shows.
  static const details = FileKind(
    id: 'details',
    label: _detailsLabel,
    shows: _isNotText,
    build: _buildDetails,
  );

  /// caney's kinds, in the order they are tried.
  static const List<FileKind> standard = [
    markdown,
    diff,
    picture,
    table,
    tree,
    text,
    details,
  ];

  /// caney's kinds that show no lines of the source.
  static const _noLines = [markdown, diff, picture, table, tree];
}

bool _isText(ViewedFile file) => file.text != null;
bool _isNotText(ViewedFile file) => file.text == null;
bool _isMarkdown(ViewedFile file) =>
    file.type == 'text/markdown' && (file.text?.isNotEmpty ?? false);

String _sourceLabel(BuildContext context) => ShellWords.of(context).viewSource;
String _detailsLabel(BuildContext context) =>
    ShellWords.of(context).viewDetails;

String _previewLabel(BuildContext context) =>
    ShellWords.of(context).viewPreview;

Widget _buildMarkdown(
  BuildContext context,
  ViewedFile file,
  FileViewing viewing,
) => file.text!.length > mostMarkdown
    ? NotShown(
        why: ShellWords.of(context).viewTooLarge('Markdown'),
        onSource: () => viewing.show('text'),
      )
    : MarkdownPreview(
        text: file.text!,
        find: viewing.find,
        tools: viewing.tools,
        section: viewing.section,
      );

String _changesLabel(BuildContext context) =>
    ShellWords.of(context).viewChanges;

Widget _buildDiff(BuildContext context, ViewedFile file, FileViewing viewing) =>
    DiffKindView(text: file.text!, find: viewing.find, tools: viewing.tools);

String _pictureLabel(BuildContext context) =>
    ShellWords.of(context).viewPicture;

Widget _buildPicture(
  BuildContext context,
  ViewedFile file,
  FileViewing viewing,
) =>
    PictureKindView(file: file, tools: viewing.tools, actions: viewing.actions);

String _tableLabel(BuildContext context) => ShellWords.of(context).viewTable;

Widget _buildTable(
  BuildContext context,
  ViewedFile file,
  FileViewing viewing,
) => TableKindView(
  file: file,
  find: viewing.find,
  tools: viewing.tools,
  onSource: () => viewing.show('text'),
);

String _treeLabel(BuildContext context) => ShellWords.of(context).viewTree;

Widget _buildTree(BuildContext context, ViewedFile file, FileViewing viewing) =>
    TreeKindView(
      file: file,
      find: viewing.find,
      tools: viewing.tools,
      onSource: () => viewing.show('text'),
    );

Widget _buildText(BuildContext context, ViewedFile file, FileViewing viewing) =>
    _Text(file: file, viewing: viewing);

Widget _buildDetails(
  BuildContext context,
  ViewedFile file,
  FileViewing viewing,
) => _Details(file: file, actions: viewing.actions);

/// What a [FileKind] is given to show a file in.
final class FileViewing {
  FileViewing._({
    required this.find,
    required this.tools,
    required this.show,
    required this._text,
    required this.line,
    required this.section,
    required this.follow,
    required this.actions,
  });

  /// The view's find bar: attach what can be searched, and the bar is offered.
  final FindController find;

  /// The kind's own buttons in the view's bar. Set them after a frame, not while building.
  final ValueNotifier<List<Widget>> tools;

  /// Shows the file as another kind, by its id. It is not told to `onChoose`: the person chose nothing.
  final void Function(String kind) show;

  /// The line to open at, from 1.
  final int? line;

  /// The heading to open at, by its anchor or its title.
  final String? section;

  /// Whether to stay at the end of a text that grows.
  final bool follow;

  /// The app's own actions on the file.
  final List<ShellMenuItem> actions;

  final TextViewController _text;
}

/// A file, shown the best way there is for what it is. It fills its room and scrolls itself, so it needs a bounded
/// height.
///
/// Give it the [name] and the [bytes] or the [text] the app read; nothing is opened or fetched by it. A switch offers
/// the other ways that fit.
class FileView extends StatefulWidget {
  const FileView({
    super.key,
    required this.name,
    this.bytes,
    this.text,
    this.size,
    this.mimeType,
    this.cut = false,
    this.onRest,
    this.line,
    this.section,
    this.follow = false,
    this.kinds = const [],
    this.chosen,
    this.onChoose,
    this.actions = const [],
  }) : assert(bytes != null || text != null, 'a file has bytes or text');

  /// Its name, or a path. Two files of one name are told apart by a `key`.
  final String name;

  final Uint8List? bytes;
  final String? text;

  /// The size of the whole file in bytes, where only a part was read.
  final int? size;

  /// What the app knows the file as; the bytes are believed first.
  final String? mimeType;

  /// Only a part of the file is here.
  final bool cut;

  /// Reads the rest of a file that is here in part.
  final VoidCallback? onRest;

  /// A line to open at, from 1. Another value goes there in a file already shown.
  final int? line;

  /// A heading to open at, by its anchor or its title.
  final String? section;

  /// Stays at the end of a text that grows, until the person scrolls up.
  final bool follow;

  /// The app's own kinds, tried before caney's; one with the id of caney's takes its place.
  final List<FileKind> kinds;

  /// The kind the person chose for files of a MIME type, as the app kept it; null for none.
  final String? Function(String type)? chosen;

  /// The person chose a kind for files of a MIME type.
  final void Function(String type, String kind)? onChoose;

  /// What the app can do with the file: "Open", "Save". Each runs in the click itself.
  final List<ShellMenuItem> actions;

  @override
  State<FileView> createState() => _FileViewState();
}

class _FileViewState extends State<FileView> {
  late ViewedFile _file = _read();
  final _find = FindController();
  final _tools = ValueNotifier<List<Widget>>(const []);
  final _text = TextViewController();
  final _findNode = FocusNode(debugLabel: 'find in a file');
  var _finding = false;

  /// The kind chosen here, and the one that is shown.
  String? _picked, _shown;
  FileKind? _kind;

  /// Whether that one is the app's: its kind with the id of caney's is another view.
  var _own = false;

  ViewedFile _read() => ViewedFile(
    widget.name,
    bytes: widget.bytes,
    text: widget.text,
    size: widget.size,
    mimeType: widget.mimeType,
    cut: widget.cut,
  );

  @override
  void didUpdateWidget(FileView old) {
    super.didUpdateWidget(old);
    if (old.name != widget.name) {
      _picked = _shown = null;
      _kind = null;
      _finding = false;
      _later(() => _tools.value = const []);
    }
    if (old.name != widget.name ||
        !identical(old.bytes, widget.bytes) ||
        !identical(old.text, widget.text) ||
        old.size != widget.size ||
        old.mimeType != widget.mimeType ||
        old.cut != widget.cut) {
      _file = _read();
    }
    // A line is of the source, a heading of the preview; an app's own kind is told, and stays.
    if (old.line != widget.line &&
        widget.line != null &&
        FileKind._noLines.contains(_kind)) {
      _picked = FileKind.text.id;
    }
    if (old.section != widget.section &&
        widget.section != null &&
        identical(_kind, FileKind.text)) {
      _picked = FileKind.markdown.id;
    }
  }

  @override
  void dispose() {
    _find.dispose();
    _tools.dispose();
    _text.dispose();
    _findNode.dispose();
    super.dispose();
  }

  void _later(VoidCallback then) {
    WidgetsBinding.instance
      ..addPostFrameCallback((_) {
        if (mounted) then();
      })
      ..ensureVisualUpdate();
  }

  /// The kinds that can show the file, in the order they are tried.
  List<FileKind> _fitting() {
    final own = {for (final kind in widget.kinds) kind.id};
    return [
      for (final kind in [
        ...widget.kinds,
        for (final kind in FileKind.standard)
          if (!own.contains(kind.id)) kind,
      ])
        if (kind.shows(_file)) kind,
    ];
  }

  FileKind? _choose(List<FileKind> fitting) {
    FileKind? of(String? id) =>
        fitting.where((kind) => kind.id == id).firstOrNull;
    final picked = of(_picked);
    if (picked != null) return picked;
    final usual =
        of(widget.chosen?.call(_file.type)) ??
        // Details are for want of a kind, and give way to one.
        of(_shown == FileKind.details.id ? null : _shown) ??
        fitting.where((kind) => kind.opens(_file)).firstOrNull ??
        fitting.firstOrNull;
    if (_shown != null) return usual;
    // As the file is opened: a line is of the source, a heading of the preview.
    if (widget.line != null && FileKind._noLines.contains(usual)) {
      return of(FileKind.text.id) ?? usual;
    }
    if (widget.section != null && identical(usual, FileKind.text)) {
      return of(FileKind.markdown.id) ?? usual;
    }
    return usual;
  }

  void _pick(String kind) {
    setState(() => _picked = kind);
    widget.onChoose?.call(_file.type, kind);
  }

  void _show(String kind) => setState(() => _picked = kind);

  void _search() {
    if (_finding) {
      _findNode.requestFocus();
    } else {
      setState(() => _finding = true);
    }
  }

  void _step(int by) {
    if (!_finding) return _search();
    if (_find.count == 0) return;
    _find.show(((_find.current ?? -by) + by) % _find.count);
  }

  Widget _bar(BuildContext context, List<FileKind> fitting, FileKind? kind) {
    final words = ShellWords.of(context);
    final look = LookTokens.of(context);
    return ListenableBuilder(
      listenable: Listenable.merge([_find, _tools]),
      builder: (context, _) {
        final buttons = [
          ..._tools.value,
          if (_find.attached)
            ToolButton(
              icon: Icons.search,
              tooltip: words.findHint,
              keys: 'Ctrl+F',
              selected: _finding,
              onPressed: () =>
                  _finding ? setState(() => _finding = false) : _search(),
            ),
          for (final action in widget.actions)
            if (action.icon case final icon?)
              ToolButton(
                icon: icon,
                tooltip: action.label,
                onPressed: action.onPressed,
              )
            else
              TextButton(
                onPressed: action.onPressed,
                child: Text(action.label),
              ),
        ];
        if (fitting.length < 2 && buttons.isEmpty) {
          return const SizedBox.shrink();
        }
        return SelectionContainer.disabled(
          child: Material(
            color: look.raised,
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 4),
              child: Wrap(
                alignment: WrapAlignment.spaceBetween,
                crossAxisAlignment: WrapCrossAlignment.center,
                spacing: 8,
                runSpacing: 4,
                children: [
                  if (fitting.length > 1)
                    SegmentedChoice<String>(
                      label: words.viewAs,
                      compact: true,
                      options: [
                        for (final each in fitting)
                          SegmentOption(
                            value: each.id,
                            label: each.label(context),
                          ),
                      ],
                      selected: kind?.id,
                      onChanged: _pick,
                    )
                  else
                    const SizedBox.shrink(),
                  Wrap(
                    crossAxisAlignment: WrapCrossAlignment.center,
                    children: buttons,
                  ),
                ],
              ),
            ),
          ),
        );
      },
    );
  }

  Widget _partly(BuildContext context) {
    final words = ShellWords.of(context);
    final look = LookTokens.of(context);
    final size = AppWords.of(context).byteSize;
    return Material(
      color: look.raised,
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
        child: Wrap(
          spacing: 12,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            Semantics(
              liveRegion: true,
              child: Text(
                widget.size != null && widget.size! > _file.read
                    ? words.viewPartly(size(_file.read), size(widget.size!))
                    : words.viewCut,
                style: TextStyle(color: look.muted),
              ),
            ),
            if (widget.onRest != null)
              TextButton(
                onPressed: widget.onRest,
                child: Text(words.viewReadRest),
              ),
          ],
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final fitting = _fitting();
    final kind = _choose(fitting);
    final own = widget.kinds.any((each) => each.id == kind?.id);
    if (kind?.id != _shown || own != _own) {
      // Before the new kind offers its own.
      _later(() => _tools.value = const []);
      _shown = kind?.id;
      _own = own;
    }
    _kind = kind;
    final look = LookTokens.of(context);
    final viewing = FileViewing._(
      find: _find,
      tools: _tools,
      show: _show,
      text: _text,
      line: widget.line,
      section: widget.section,
      follow: widget.follow,
      actions: widget.actions,
    );
    return ListenableBuilder(
      listenable: _find,
      builder: (context, child) => CallbackShortcuts(
        bindings: {
          if (_find.attached) ...{
            const SingleActivator(LogicalKeyboardKey.keyF, control: true):
                _search,
            const SingleActivator(LogicalKeyboardKey.keyF, meta: true): _search,
            const SingleActivator(LogicalKeyboardKey.f3): () => _step(1),
            const SingleActivator(LogicalKeyboardKey.f3, shift: true): () =>
                _step(-1),
          },
          if (_finding)
            const SingleActivator(LogicalKeyboardKey.escape): () =>
                setState(() => _finding = false),
        },
        child: child!,
      ),
      child: Material(
        color: look.surface,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            _bar(context, fitting, kind),
            ListenableBuilder(
              listenable: _find,
              builder: (context, _) => _finding && _find.attached
                  ? FindBar(
                      find: _find,
                      focusNode: _findNode,
                      onClose: () => setState(() => _finding = false),
                    )
                  : const SizedBox.shrink(),
            ),
            // The details show nothing of the content, so none of it is missing there.
            if (_file.cut && !identical(kind, FileKind.details))
              _partly(context),
            Expanded(
              child: kind == null
                  ? const SizedBox()
                  : KeyedSubtree(
                      key: ValueKey((widget.name, kind.id, own)),
                      child: Builder(
                        builder: (context) =>
                            kind.build(context, _file, viewing),
                      ),
                    ),
            ),
          ],
        ),
      ),
    );
  }
}

/// The text kind: [TextView] and its buttons.
class _Text extends StatefulWidget {
  const _Text({required this.file, required this.viewing});

  final ViewedFile file;
  final FileViewing viewing;

  @override
  State<_Text> createState() => _TextState();
}

class _TextState extends State<_Text> {
  late CodeLanguage? _language = _languageOf(widget.file);

  static CodeLanguage? _languageOf(ViewedFile file) {
    final text = file.text!;
    return languageForPath(file.name) ??
        languageForInfo(file.type.split('/').last) ??
        sniffLanguage(text.length > 4000 ? text.substring(0, 4000) : text);
  }

  @override
  void initState() {
    super.initState();
    _offer();
  }

  @override
  void didUpdateWidget(_Text old) {
    super.didUpdateWidget(old);
    if (old.file.name != widget.file.name) _language = _languageOf(widget.file);
    if (old.viewing.follow != widget.viewing.follow) _offer();
  }

  void _offer() {
    final controller = widget.viewing._text;
    final follow = widget.viewing.follow;
    Widget button(
      ({IconData icon, String tooltip, bool? selected, VoidCallback press})
      Function(ShellWords words)
      of,
    ) => ListenableBuilder(
      listenable: controller,
      builder: (context, _) {
        final it = of(ShellWords.of(context));
        return ToolButton(
          icon: it.icon,
          tooltip: it.tooltip,
          selected: it.selected,
          onPressed: it.press,
        );
      },
    );
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      widget.viewing.tools.value = [
        button(
          (words) => (
            icon: Icons.wrap_text,
            tooltip: words.viewWrap,
            selected: controller.wrap,
            press: () => controller.wrap = !controller.wrap,
          ),
        ),
        button(
          (words) => (
            icon: Icons.copy,
            tooltip: controller.hasSelection
                ? words.viewCopySelection
                : words.viewCopyAll,
            selected: null,
            press: controller.copy,
          ),
        ),
        if (follow)
          button(
            (words) => (
              icon: Icons.vertical_align_bottom,
              tooltip: words.viewFollow,
              selected: controller.following,
              press: controller.toEnd,
            ),
          ),
      ];
    });
  }

  @override
  Widget build(BuildContext context) => TextView(
    text: widget.file.text!,
    language: _language,
    controller: widget.viewing._text,
    find: widget.viewing.find,
    line: widget.viewing.line,
    follow: widget.viewing.follow,
  );
}

class _Details extends StatelessWidget {
  const _Details({required this.file, required this.actions});

  final ViewedFile file;
  final List<ShellMenuItem> actions;

  @override
  Widget build(BuildContext context) {
    final size = AppWords.of(context).byteSize(file.size ?? file.read);
    return EmptyState(
      icon: Icons.insert_drive_file_outlined,
      title: oneLine(file.name, keepEnd: true),
      body: '${file.type}  ·  $size',
      actions: [
        for (final (i, action) in actions.indexed)
          i == 0
              ? FilledButton.icon(
                  onPressed: action.onPressed,
                  icon: action.icon == null ? null : Icon(action.icon),
                  label: Text(action.label),
                )
              : OutlinedButton.icon(
                  onPressed: action.onPressed,
                  icon: action.icon == null ? null : Icon(action.icon),
                  label: Text(action.label),
                ),
      ],
    );
  }
}
