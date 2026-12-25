import 'dart:collection' show HashMap;

import 'package:coqui_acp_chat/coqui_acp_chat.dart'
    show Compaction, MessageRole, ToolCall;
import 'package:coqui_acp_chat_ui/coqui_acp_chat_ui.dart'
    show ChatEntryData, VersionedEntry;
import 'package:flutter/foundation.dart' show immutable;

import '../held/held_briefs_page.dart' show revealInvisible;
import 'assistant_controller.dart';
import 'turns.dart';

/// What an entry of the chat looks like, compared by value, so that the shared transcript tells an
/// entry it drew from one that changed whatever object the entry is made into at a build.
///
/// It holds every part of the entry its renderers read: the entry's own words, the time, its role
/// and the tree of its data (a proposal's status and result, a request's answer, a view). Maps and
/// lists are compared by what they hold. What a renderer reads beside the entry (the controller's
/// runner, the app's callbacks, the theme) is not in it: the renderers object changes when that
/// does (`ChatRenderers`), and the theme reaches a drawn entry through the widgets that read it.
@immutable
final class OoVersion {
  const OoVersion(this.parts);

  final List<Object?> parts;

  @override
  bool operator ==(Object other) =>
      other is OoVersion && _same(parts, other.parts);

  @override
  int get hashCode => Object.hash(
    parts.length,
    parts.isEmpty ? 0 : parts.first,
    parts.length < 2 ? 0 : parts[1],
  );

  /// Whether [a] and [b] hold the same: maps and lists by their members, anything else by `==`.
  static bool _same(Object? a, Object? b) {
    if (identical(a, b)) return true;
    if (a is Map && b is Map) {
      if (a.length != b.length) return false;
      for (final MapEntry(:key, :value) in a.entries) {
        if (!b.containsKey(key) || !_same(value, b[key])) return false;
      }
      return true;
    }
    if (a is List && b is List) {
      if (a.length != b.length) return false;
      for (var i = 0; i < a.length; i++) {
        if (!_same(a[i], b[i])) return false;
      }
      return true;
    }
    return a == b;
  }
}

/// An entry of Outer Office's conversation as the shared chat widgets read it.
///
/// The shared roles are the person's words, the other side's, and a quiet line; every other kind
/// (a proposal, a view, a card, a failure) is a quiet line here and is drawn by a renderer that
/// knows [entry]'s own role. Text a person did not write goes through [revealInvisible], so a
/// character that draws as nothing shows as `<U+XXXX>`.
///
/// Given a [key], it is a [VersionedEntry] whose [version] is everything of [entry] the
/// renderers read, so an entry made again at each build with an entry that did not change is
/// drawn once.
final class OoEntry implements ChatEntryData, VersionedEntry {
  OoEntry(this.entry, {this.key});

  /// The entry as the gateway sent it.
  final AssistantEntry entry;

  /// Which entry of the conversation this is: its role and ID where it has one, else its place.
  @override
  final Object? key;

  @override
  late final OoVersion? version = key == null
      ? null
      : OoVersion([entry.role, entry.text, entry.at, entry.data]);

  /// Read only where the entry is drawn or copied, so an entry that is kept is not read again.
  @override
  late final String text = revealInvisible(entry.text);

  @override
  late final DateTime at = DateTime.fromMillisecondsSinceEpoch(
    (entry.at * 1000).round(),
    isUtc: true,
  );

  @override
  MessageRole get role => switch (entry.role) {
    'person' => MessageRole.user,
    'moneypenny' || 'agent' => MessageRole.agent,
    _ => MessageRole.notice,
  };

  @override
  ToolCall? get tool => null;

  @override
  Compaction? get compaction => null;
}

/// The tools one turn used, in one row ("Sources checked (3)").
///
/// Its [key] is the row's place among the conversation's rows of sources, and its [version] the
/// tools or reads the row lists and whether the turn is still being answered. The time it
/// carries, the conversation's latest, is read by nothing the chat draws at the density Outer
/// Office uses, so it is not part of the version.
final class OoSources implements ChatEntryData, VersionedEntry {
  const OoSources(this.item, this.at, {this.key});

  final SourcesItem item;

  @override
  final DateTime at;

  @override
  final Object? key;

  @override
  OoVersion? get version => key == null
      ? null
      : OoVersion([
          item.live,
          item.reads == null,
          item.tools,
          for (final read in item.reads ?? const <SourceRead>[]) ...[
            read.source,
            read.scope,
            read.ok,
            read.at,
            read.reason,
          ],
        ]);

  @override
  MessageRole get role => MessageRole.notice;

  @override
  String get text => 'Sources checked (${item.count})';

  @override
  ToolCall? get tool => null;

  @override
  Compaction? get compaction => null;
}

/// A line the chat says about itself, such as how many older entries are not shown.
final class OoNote implements ChatEntryData, VersionedEntry {
  const OoNote(this.text, this.at);

  @override
  final String text;

  @override
  final DateTime at;

  @override
  Object? get key => 'earlier';

  @override
  Object? get version => (text, at);

  @override
  MessageRole get role => MessageRole.notice;

  @override
  ToolCall? get tool => null;

  @override
  Compaction? get compaction => null;
}

/// [entries] laid out as the chat draws them, oldest first: the tool names of each turn
/// folded into one row ([turnsOf]), and [earlier] older entries noted first.
///
/// Each entry carries a key and a version (see [OoEntry]), so calling this at every build
/// with the same entries, or with entries that read the same, gives the transcript the same
/// entries to keep what it drew.
List<ChatEntryData> ooChatEntries(
  List<AssistantEntry> entries, {
  required bool busy,
  int earlier = 0,
  bool byReads = true,
}) {
  final first = entries.isEmpty ? 0.0 : entries.first.at;
  final last = entries.isEmpty ? 0.0 : entries.last.at;
  final placed = HashMap<AssistantEntry, int>.identity();
  for (var i = 0; i < entries.length; i++) {
    placed[entries[i]] = earlier + i;
  }
  var rows = 0;
  return [
    if (earlier > 0)
      OoNote(
        '$earlier earlier entries are not shown.',
        DateTime.fromMillisecondsSinceEpoch(
          (first * 1000).round(),
          isUtc: true,
        ),
      ),
    for (final item in turnsOf(entries, busy: busy, byReads: byReads))
      switch (item) {
        EntryItem(:final entry) => OoEntry(
          entry,
          key: switch (entry.id) {
            final id? => (entry.role, id),
            null => placed[entry],
          },
        ),
        SourcesItem() => OoSources(
          item,
          DateTime.fromMillisecondsSinceEpoch(
            (last * 1000).round(),
            isUtc: true,
          ),
          key: ('sources', rows++),
        ),
      },
  ];
}

/// Whether [entry] is a view, which takes the whole width: a table, a chart.
bool isWideEntry(ChatEntryData entry) =>
    entry is OoEntry && entry.entry.role == 'view';
