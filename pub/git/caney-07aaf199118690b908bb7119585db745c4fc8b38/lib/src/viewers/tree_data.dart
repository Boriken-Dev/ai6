// What was read from a JSON, YAML or TOML file as the nodes of a tree, to a bound of each list and of depth.
import 'dart:convert';

import 'package:caney_core/text.dart';

/// The most values of one list or map that are rows, and the most levels.
const mostTreeChildren = 1000, mostTreeDepth = 100;

/// The most values of a file in which one place may stand for another.
const mostTreeValues = 1000000;

/// A value of the file, or where [left] is not 0 the row that says how many are not rows.
final class TreeNode {
  TreeNode._(this.id, this.parent, this.key, this.value, this.depth) : left = 0;

  TreeNode._left(this.id, this.parent, this.left, this.depth)
    : key = null,
      value = null;

  /// [value], the whole file.
  TreeNode.root(this.value)
    : id = '',
      parent = null,
      key = null,
      depth = 0,
      left = 0;

  /// Its place, by number: no two nodes of a file have the same.
  final String id;
  final TreeNode? parent;

  /// The name in a map or the place in a list, or null for the whole.
  final Object? key;
  final Object? value;
  final int depth, left;

  /// How many values it holds, or null for one that holds none.
  int? get count => switch (value) {
    final Map<Object?, Object?> map => map.length,
    final List<Object?> list => list.length,
    _ => null,
  };

  late final List<TreeNode> children = () {
    final held = count;
    if (held == null || held == 0) return const <TreeNode>[];
    if (depth >= mostTreeDepth) {
      return [TreeNode._left('$id/0', this, held, depth + 1)];
    }
    final entries = switch (value) {
      final Map<Object?, Object?> map =>
        map.entries
            .take(mostTreeChildren)
            .map((entry) => (entry.key, entry.value)),
      final List<Object?> list =>
        list.take(mostTreeChildren).indexed.map((e) => (e.$1 as Object?, e.$2)),
      _ => const <(Object?, Object?)>[],
    };
    return [
      for (final (i, (key, value)) in entries.indexed)
        TreeNode._('$id/$i', this, key, value, depth + 1),
      if (held > mostTreeChildren)
        TreeNode._left(
          '$id/$mostTreeChildren',
          this,
          held - mostTreeChildren,
          depth + 1,
        ),
    ];
  }();

  /// The ids of what it is in, the outermost first, without the whole.
  List<String> get within => [
    for (var node = parent; node != null && node.depth > 0; node = node.parent)
      node.id,
  ].reversed.toList();

  /// Its key as it is drawn, or null for the whole.
  String? get name => switch (key) {
    null => null,
    final int place when parent?.value is List => '$place',
    final key => _line('$key'),
  };

  /// Its value as it is drawn.
  String get shown => switch (value) {
    Map() => '{ $count }',
    List() => '[ $count ]',
    final String text => '"${_line(text)}"',
    final value => _line('$value'),
  };

  /// Where it is, as `$.hosts[0].name`.
  String get path {
    final above = parent;
    if (above == null) return r'$';
    if (left > 0) return above.path;
    if (above.value is List) return '${above.path}[$key]';
    final name = '$key';
    return RegExp(r'^[A-Za-z_]\w*$').hasMatch(name)
        ? '${above.path}.$name'
        : '${above.path}[${jsonEncode(name)}]';
  }

  /// Its value as text to copy: a string as it is, what holds others as JSON.
  String get text => switch (value) {
    final String text => text,
    Map() || List() => _json(value),
    final value => '$value',
  };

  /// The beginning of [text], for the page.
  late final String preview = () {
    final value = this.value;
    final all = value is Map || value is List
        ? _json(value, _Left(2000))
        : text;
    return all.length > 20000 ? '${all.substring(0, 20000)}…' : all;
  }();
}

/// How many more values are written.
class _Left {
  _Left(this.count);

  int count;
}

String _json(Object? value, [_Left? left]) =>
    const JsonEncoder.withIndent('  ').convert(_plain(value, 0, left));

/// [value] as `jsonEncode` takes it, to as many values as are [left].
Object? _plain(Object? value, int depth, _Left? left) {
  if (depth > mostTreeDepth || left != null && left.count-- <= 0) return '…';
  bool more(Object? _) => left == null || left.count >= 0;
  return switch (value) {
    final Map<Object?, Object?> map => {
      for (final MapEntry(:key, :value) in map.entries.takeWhile(more))
        '$key': _plain(value, depth + 1, left),
    },
    final List<Object?> list => [
      for (final value in list.takeWhile(more)) _plain(value, depth + 1, left),
    ],
    null || bool() || String() => value,
    final num number when number.isFinite => number,
    final value => '$value',
  };
}

/// [text] on one line, what hides in it shown, to 200 code units.
String _line(String text) {
  var end = text.length;
  if (end > 200) {
    end = text.codeUnitAt(199) & 0xfc00 == 0xd800 ? 199 : 200;
  }
  final line = showHidden(
    text
        .substring(0, end)
        .replaceAll('\r\n', '\n')
        .replaceAll('\n', ' ⏎ ')
        .replaceAll('\t', ' ⇥ '),
  );
  return end < text.length ? '$line…' : line;
}

/// Whether [value] holds more than [mostTreeValues], each counted at every place it stands: a small YAML whose lists
/// name each other stands for as many as it likes.
bool tooManyValues(Object? value) {
  final left = [value];
  var count = 0;
  while (left.isNotEmpty) {
    final held = switch (left.removeLast()) {
      final Map<Object?, Object?> map => map.values,
      final List<Object?> list => list,
      _ => const <Object?>[],
    };
    count += held.length;
    if (count > mostTreeValues) return true;
    left.addAll(held.where((each) => each is Map || each is List));
  }
  return false;
}

/// Whether some list, map or level of [value] is past what becomes rows.
bool beyondTree(Object? value) {
  final left = [(value, 0)];
  while (left.isNotEmpty) {
    final (value, depth) = left.removeLast();
    final held = switch (value) {
      final Map<Object?, Object?> map => map.values,
      final List<Object?> list => list,
      _ => null,
    };
    if (held == null || held.isEmpty) continue;
    if (held.length > mostTreeChildren || depth >= mostTreeDepth) return true;
    for (final each in held) {
      if (each is Map || each is List) left.add((each, depth + 1));
    }
  }
  return false;
}
