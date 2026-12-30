import 'dart:async';
import 'dart:convert';
import 'dart:typed_data';

import 'package:coqui_aos/coqui_aos.dart'
    as aos
    show Settings, Split, readFrontMatter, splitFrontMatter;
import 'package:caney/markdown.dart' show MarkdownWords;
import 'package:caney/shell.dart' show SelectableTextArea, openAddressText;
import 'package:coqui_acp_chat_ui/coqui_acp_chat_ui.dart' show AgentMarkdown;
import 'package:flutter/foundation.dart' show mapEquals;
import 'package:material_ui/material_ui.dart';

import '../assistant/chat_look.dart';
import '../held/held_briefs_page.dart' show revealInvisible;
import '../routes/oo_route.dart';
import '../theme/oo_code.dart';
import '../theme/oo_theme.dart';

/// A web page a reference leads to: a linked issue or a tracker's board.
class DocLink {
  const DocLink({required this.label, required this.url});

  factory DocLink.fromJson(Map<String, dynamic> json) => DocLink(
    label: json['label'] as String,
    url: Uri.parse(json['url'] as String),
  );

  final String label;
  final Uri url;
}

/// Text in a document that Universal Exports resolved for the reader: an issue key, or a
/// Mission, Operation or Run ID the reader may open.
class DocReference {
  const DocReference({
    required this.text,
    this.route,
    this.url,
    this.issues = const [],
    this.boards = const [],
  });

  factory DocReference.fromJson(Map<String, dynamic> json) => DocReference(
    text: json['text'] as String,
    route: json['route'] as String?,
    url: switch (json['url']) {
      final String url => Uri.tryParse(url),
      _ => null,
    },
    issues: [
      for (final issue in (json['issues'] as List<dynamic>? ?? const []))
        DocLink.fromJson(issue as Map<String, dynamic>),
    ],
    boards: [
      for (final board in (json['boards'] as List<dynamic>? ?? const []))
        DocLink.fromJson(board as Map<String, dynamic>),
    ],
  );

  /// The words as they appear in the body.
  final String text;

  /// Its page in the app (`app:/…`), when it has one.
  final String? route;

  /// Its page on a tracker, for an issue key.
  final Uri? url;

  /// A Mission's linked issues.
  final List<DocLink> issues;

  /// The boards of its Operation's Sources.
  final List<DocLink> boards;
}

/// A document as Universal Exports serves it: Markdown with frontmatter, the references it
/// resolved for this reader, and the hosts of the trackers it knows.
class OoDocument {
  const OoDocument({
    required this.markdown,
    this.references = const [],
    this.trackers = const {},
  });

  factory OoDocument.fromJson(Map<String, dynamic> json) => OoDocument(
    markdown: json['markdown'] as String,
    references: [
      for (final reference
          in (json['references'] as List<dynamic>? ?? const []))
        DocReference.fromJson(reference as Map<String, dynamic>),
    ],
    trackers: {
      for (final host in (json['trackers'] as List<dynamic>? ?? const []))
        (host as String).toLowerCase(),
    },
  );

  final String markdown;
  final List<DocReference> references;
  final Set<String> trackers;
}

/// A document's frontmatter and body, split.
class SplitDocument {
  const SplitDocument({this.frontmatter, this.unreadable, required this.body});

  /// The frontmatter, when the document has a readable one.
  final Map<String, Object?>? frontmatter;

  /// The frontmatter's text when it is there but is not a mapping the overlay specification reads.
  final String? unreadable;

  final String body;
}

/// Splits [markdown] into frontmatter and body by the Agent Overlay Specification's rule: a
/// first line of `---`, then everything to the next `---` or `...` line. The metadata is read as
/// the specification reads it, so a tag, an anchor, an alias or a merge key is refused and
/// nothing is expanded. A block that does not read is [SplitDocument.unreadable], kept as text;
/// text with no such block is all body.
SplitDocument splitFrontmatter(String markdown) {
  final data = Uint8List.fromList(
    utf8.encode(markdown.replaceAll('\r\n', '\n')),
  );
  final settings = aos.Settings();
  final aos.Split split;
  try {
    split = aos.splitFrontMatter(data, settings);
  } on Object {
    return SplitDocument(body: utf8.decode(data));
  }
  String body() => utf8.decode(split.body(data), allowMalformed: true);
  switch (split.splitCase) {
    case 'present':
      final metadata = utf8.decode(split.metadata!, allowMalformed: true);
      try {
        final read = aos.readFrontMatter(data, settings);
        if (read.frontMatterCase == 'mapping' && read.data != null) {
          return SplitDocument(
            frontmatter: _plain(read.data) as Map<String, Object?>,
            body: body(),
          );
        }
      } on Object {
        // Shown as written below.
      }
      return SplitDocument(unreadable: metadata, body: body());
    case 'empty':
      return SplitDocument(body: body());
    default:
      return SplitDocument(body: utf8.decode(data, allowMalformed: true));
  }
}

Object? _plain(Object? value) => switch (value) {
  final Map<Object?, Object?> map => <String, Object?>{
    for (final entry in map.entries) '${entry.key}': _plain(entry.value),
  },
  final List<Object?> list => [for (final item in list) _plain(item)],
  _ => value,
};

/// Whether [address] is a page of this app that it can read: the only thing besides a web or mail
/// address that a document's link is followed to.
bool _isAppPage(String address) {
  if (!address.startsWith('app:/')) return false;
  try {
    OoRoute.parseUri(address);
    return true;
  } on FormatException {
    return false;
  }
}

/// A Markdown document for a person to read: its frontmatter as a panel of fields, then the
/// body drawn by the shared chat's [AgentMarkdown], which is caney's reader.
///
/// The text is untrusted. Nothing is fetched, HTML is the text it is, and what does not show is
/// written out. `app:/…` links and [references] open in the app through [onOpen]. A web link
/// opens at once when it is `https` on one of [trackers], and otherwise only from the dialog that
/// shows its whole address. A link to a file is another computer's and only shows its address.
class OoMarkdown extends StatefulWidget {
  const OoMarkdown(
    this.markdown, {
    this.references = const [],
    this.trackers = const {},
    this.onOpen,
    this.webLinks = true,
    super.key,
  });

  /// [document] with its references and trackers.
  OoMarkdown.document(
    OoDocument document, {
    this.onOpen,
    this.webLinks = true,
    super.key,
  }) : markdown = document.markdown,
       references = document.references,
       trackers = document.trackers;

  final String markdown;
  final List<DocReference> references;
  final Set<String> trackers;
  final void Function(String link)? onOpen;

  /// Whether an address outside the app may be opened at all. False where the writer may have read
  /// a stranger's page: such an address is shown and copied, by every way of pressing it.
  final bool webLinks;

  @override
  State<OoMarkdown> createState() => _OoMarkdownState();
}

class _OoMarkdownState extends State<OoMarkdown> {
  late SplitDocument _split = splitFrontmatter(widget.markdown);

  /// Where each reference's words lead. The reader compares [_words] as objects and builds every
  /// block again for others, so they are made anew only when this changes.
  late Map<String, String> _targets = _targetsNow();
  late List<MarkdownWords> _words = _wordsNow();

  @override
  void didUpdateWidget(OoMarkdown old) {
    super.didUpdateWidget(old);
    if (old.markdown != widget.markdown) {
      _split = splitFrontmatter(widget.markdown);
    }
    final targets = _targetsNow();
    if (!mapEquals(targets, _targets)) {
      _targets = targets;
      _words = _wordsNow();
    }
  }

  /// The address a reference stands for, which the reader shows beside it: its page in the app,
  /// else its page on a tracker, else the first address its menu offers. Null where nothing of
  /// it may be opened, so that its words are no link.
  String? _addressOf(DocReference reference) {
    if (reference.route case final route? when widget.onOpen != null) {
      return route;
    }
    if (!widget.webLinks) return null;
    final url =
        reference.url ??
        reference.issues.firstOrNull?.url ??
        reference.boards.firstOrNull?.url;
    return url?.toString();
  }

  Map<String, String> _targetsNow() {
    final targets = <String, String>{};
    for (final reference in widget.references) {
      if (reference.text.isEmpty) continue;
      if (_addressOf(reference) case final address?) {
        targets.putIfAbsent(reference.text, () => address);
      }
    }
    return targets;
  }

  /// The references at word edges, the longer of two that start alike first.
  List<MarkdownWords> _wordsNow() {
    final targets = _targets;
    if (targets.isEmpty) return const [];
    final names = targets.keys.toList()
      ..sort((a, b) => b.length.compareTo(a.length));
    return [
      MarkdownWords(
        pattern: RegExp(
          '(?<![\\w/#-])(?:${names.map(RegExp.escape).join('|')})(?![\\w-])',
        ),
        address: (match) => targets[match[0]],
      ),
    ];
  }

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    return SelectableTextArea(
      child: OoChatTheme(
        look: ooChatLook(tokens),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          spacing: 8,
          children: [
            if (_split.frontmatter case final fields? when fields.isNotEmpty)
              _Frontmatter(fields: fields, value: _reader),
            if (_split.unreadable case final yaml?) ...[
              Text(
                'Frontmatter not readable',
                style: Theme.of(context).textTheme.labelMedium,
              ),
              _code(tokens, yaml),
            ],
            _reader(_split.body, soft: true),
          ],
        ),
      ),
    );
  }

  /// [text] as Markdown, with this document's references and links.
  Widget _reader(String text, {bool soft = false}) => AgentMarkdown(
    text: revealInvisible(text),
    words: _words,
    followsAlso: widget.onOpen == null ? null : _isAppPage,
    opensLinks: widget.webLinks,
    onTapLink: _pressed,
    softLineBreak: soft,
  );

  Widget _code(OoTokens tokens, String text) => Container(
    width: double.infinity,
    padding: const EdgeInsets.all(10),
    decoration: BoxDecoration(
      color: tokens.bg,
      border: Border.all(color: tokens.border),
      borderRadius: BorderRadius.circular(6),
    ),
    child: SingleChildScrollView(
      scrollDirection: Axis.horizontal,
      child: Text(
        revealInvisible(text),
        style: ooCode.copyWith(color: tokens.text),
      ),
    ),
  );

  void _pressed(BuildContext context, String address, String label) {
    if (_targets[label] == address) {
      final reference = widget.references.firstWhere((r) => r.text == label);
      if (widget.webLinks &&
          (reference.issues.isNotEmpty || reference.boards.isNotEmpty)) {
        unawaited(_referenceMenu(context, reference));
        return;
      }
    }
    _follow(context, address);
  }

  void _follow(BuildContext context, String address) {
    if (_isAppPage(address)) {
      widget.onOpen?.call(address);
    } else if (widget.webLinks) {
      unawaited(
        openAddressText(context, address, trusted: widget.trackers, mail: true),
      );
    }
  }

  Future<void> _referenceMenu(
    BuildContext context,
    DocReference reference,
  ) async {
    final route = widget.onOpen == null ? null : reference.route;
    final choice = await showDialog<String>(
      context: context,
      builder: (context) => SimpleDialog(
        title: Text(revealInvisible(reference.text)),
        children: [
          if (route != null)
            SimpleDialogOption(
              onPressed: () => Navigator.pop(context, route),
              child: const Text('Open in Outer Office'),
            ),
          for (final (heading, links) in [
            ('Linked issues', reference.issues),
            ('Boards', reference.boards),
          ])
            if (links.isNotEmpty) ...[
              Padding(
                padding: const EdgeInsets.fromLTRB(24, 12, 24, 4),
                child: Text(heading, style: ooSectionLabel(context)),
              ),
              for (final link in links)
                SimpleDialogOption(
                  onPressed: () => Navigator.pop(context, '${link.url}'),
                  child: Row(
                    spacing: 8,
                    children: [
                      Flexible(child: Text(revealInvisible(link.label))),
                      const Icon(Icons.open_in_new, size: 16),
                    ],
                  ),
                ),
            ],
        ],
      ),
    );
    if (choice != null && context.mounted) _follow(context, choice);
  }
}

/// The frontmatter's fields, one row each; a list is its items and a mapping is indented.
class _Frontmatter extends StatelessWidget {
  const _Frontmatter({required this.fields, required this.value});

  final Map<String, Object?> fields;

  /// A value as the document draws text: links and references work in it.
  final Widget Function(String text) value;

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    return Container(
      width: double.infinity,
      padding: const EdgeInsets.all(12),
      decoration: BoxDecoration(
        border: Border.all(color: tokens.border),
        borderRadius: BorderRadius.circular(8),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: 4,
        children: _rows(context, fields, 0),
      ),
    );
  }

  List<Widget> _rows(
    BuildContext context,
    Map<String, Object?> map,
    int depth,
  ) {
    final label = Theme.of(context).textTheme.labelMedium
        ?.copyWith(color: OoTokens.of(context).muted);
    return [
      for (final MapEntry(:key, value: field) in map.entries)
        if (field is Map<String, Object?>) ...[
          Padding(
            padding: EdgeInsets.only(left: depth * 16.0),
            child: Text(revealInvisible(key), style: label),
          ),
          ..._rows(context, field, depth + 1),
        ] else
          Padding(
            padding: EdgeInsets.only(left: depth * 16.0),
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                SizedBox(
                  width: 150,
                  child: Text(revealInvisible(key), style: label),
                ),
                Expanded(child: _value(field)),
              ],
            ),
          ),
    ];
  }

  Widget _value(Object? field) => switch (field) {
    final List<Object?> items => Wrap(
      spacing: 6,
      runSpacing: 4,
      children: [for (final item in items) value(_scalar(item))]
          .separatedBy(const Text('·')),
    ),
    _ => value(_scalar(field)),
  };

  static String _scalar(Object? value) => switch (value) {
    null => '—',
    final Map<String, Object?> map =>
      map.entries.map((e) => '${e.key}: ${_scalar(e.value)}').join(', '),
    final List<Object?> list => list.map(_scalar).join(', '),
    _ => '$value',
  };
}

extension on List<Widget> {
  List<Widget> separatedBy(Widget separator) => [
    for (final (index, widget) in indexed) ...[
      if (index > 0) separator,
      widget,
    ],
  ];
}
