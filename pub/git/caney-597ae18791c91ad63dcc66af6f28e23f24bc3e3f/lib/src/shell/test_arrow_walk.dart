// A walk over a screen as a remote goes over it, for a test: `testing.dart` gives it out.
import 'dart:math' as math;

import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

import 'arrow_keys.dart';
import 'arrow_scroll.dart';
import 'edges.dart';

/// What [walkWithArrows] found. Each place is told by its focus node's label, or by the widget and the words in it, as they
/// were when it was found.
final class ArrowWalk {
  const ArrowWalk._(this.reached, this.missed, this.traps, this.lost);

  /// The places an arrow comes to, in the order they were found.
  final List<String> reached;

  /// The places that take the focus and that no arrow comes to.
  final List<String> missed;

  /// The places arrows come to and do not get away from.
  final List<String> traps;

  /// The arrows that left the focus on nothing, each as the place and the key.
  final List<String> lost;

  @override
  String toString() =>
      'reached $reached, missed $missed, traps $traps, lost $lost';
}

/// Walks a screen as a remote does, from where the first arrow comes to, for a test that every control of it can be reached and left:
///
/// ```dart
/// final walk = await walkWithArrows((key) async {
///   await tester.sendKeyEvent(key);
///   await tester.pumpAndSettle();
/// });
/// expect(walk.missed, isEmpty);
/// expect(walk.traps, isEmpty);
/// expect(walk.lost, isEmpty);
/// ```
///
/// The screen stands below a `ShellReachScope` with `Steering.arrows`. OK is never pressed, and a field the walk goes back to
/// rests as one an arrow comes to.
///
/// An arrow is pressed again up to [within] times where the focus stays, as it does along the rows of a table, and each time what
/// lies to both sides is looked at too. That is what it costs: up to `12 * within` presses for one place, so a long table wants
/// a larger [within], and a screen of many places a larger [limit].
///
/// After [limit] presses in all it throws a [StateError] that names the places found last: on a screen that makes a new focus
/// node at each press it would not end.
Future<ArrowWalk> walkWithArrows(
  Future<void> Function(LogicalKeyboardKey key) press, {
  int within = 8,
  int limit = 5000,
}) async {
  const up = LogicalKeyboardKey.arrowUp, down = LogicalKeyboardKey.arrowDown;
  const left = LogicalKeyboardKey.arrowLeft;
  const right = LogicalKeyboardKey.arrowRight;
  // In the order they were found.
  final names = <FocusNode, String>{};
  final found = <FocusNode>[];
  // Where the arrows go from each place.
  final to = <FocusNode, Set<FocusNode>>{};
  final lost = <String>{};
  var presses = 0;

  Future<void> send(LogicalKeyboardKey key) async {
    if (++presses > limit) {
      final all = names.values.toList();
      throw StateError(
        'walkWithArrows is not done after $limit presses. Found last: '
        '${all.sublist(math.max(0, all.length - 8)).join(', ')}',
      );
    }
    await press(key);
  }

  FocusNode? now() {
    final node = FocusManager.instance.primaryFocus;
    if (node == null || node is FocusScopeNode) return null;
    // One around others that is passed over itself, as the frame's own, is no place.
    return node.skipTraversal && node.traversalDescendants.isNotEmpty
        ? null
        : node;
  }

  /// Whether the focus is on no place, nor on text that arrows scroll.
  bool isNowhere() {
    final node = FocusManager.instance.primaryFocus;
    if (node is! FocusScopeNode) return now() == null;
    final context = node.context;
    return context == null ||
        !context.mounted ||
        node.traversalDescendants.isNotEmpty ||
        !scrolls(context);
  }

  void note(FocusNode node) {
    if (names.containsKey(node)) return;
    names[node] = _nameOf(node);
    found.add(node);
  }

  /// Gives [node] the focus again, as an arrow would. False where it is gone.
  bool back(FocusNode node) {
    final context = node.context;
    if (context == null || !context.mounted) return false;
    if (now() != node) {
      final keys = ArrowKeys.of(context);
      keys == null ? node.requestFocus() : keys.rest(node);
      FocusManager.instance.applyFocusChangesIfNeeded();
    }
    return now() == node;
  }

  /// Whether [key] left [node] for another place.
  Future<bool> leaves(FocusNode node, LogicalKeyboardKey key) async {
    await send(key);
    final there = now();
    if (there == node) return false;
    if (there == null) {
      if (isNowhere()) lost.add('${names[node]}, ${key.keyLabel}');
      return false;
    }
    note(there);
    (to[node] ??= {}).add(there);
    return true;
  }

  if (now() == null) await send(down);
  final first = now();
  if (first == null) {
    return ArrowWalk._(const [], _missed(const {}), const [], const []);
  }
  note(first);
  // The places every arrow was pressed from.
  final explored = <FocusNode>{};

  for (var i = 0; i < found.length; i++) {
    final node = found[i];
    var whole = true;
    for (final key in const [up, down, left, right]) {
      final across = key == up || key == down
          ? const [left, right]
          : const [up, down];
      for (var step = 0; step < within; step++) {
        if (!back(node)) {
          whole = false;
          break;
        }
        if (await leaves(node, key)) break;
        for (final side in across) {
          if (!back(node)) break;
          await leaves(node, side);
        }
      }
    }
    if (whole) explored.add(node);
  }

  Set<FocusNode> beyond(FocusNode node) {
    final all = <FocusNode>{node};
    final ahead = [node];
    while (ahead.isNotEmpty) {
      for (final next in to[ahead.removeLast()] ?? const <FocusNode>{}) {
        if (all.add(next)) ahead.add(next);
      }
    }
    return all;
  }

  final reach = {for (final node in found) node: beyond(node)};
  return ArrowWalk._(
    [...names.values],
    _missed(names),
    [
      for (final node in found)
        // A place that went before all was tried from it is blamed for nothing.
        if (!reach[node]!.contains(first) &&
            reach[node]!.every(
              (each) => explored.contains(each) && reach[each]!.contains(node),
            ))
          names[node]!,
    ],
    [...lost],
  );
}

/// The places on the screen that take the focus and are not among [found].
List<String> _missed(Map<FocusNode, String> found) {
  // A list builds again what it scrolled away, on a new node: that is no place that was missed.
  final rebuilt = {
    for (final MapEntry(key: node, value: name) in found.entries)
      if (!(node.context?.mounted ?? false)) name,
  };
  return [
    for (final node in FocusManager.instance.rootScope.traversalDescendants)
      if (node is! FocusScopeNode && !found.containsKey(node) && _isSeen(node))
        if (_nameOf(node) case final name when !rebuilt.contains(name)) name,
  ];
}

bool _isSeen(FocusNode node) {
  final context = node.context;
  if (context == null || !context.mounted || placeOf(node).isEmpty) {
    return false;
  }
  final route = ModalRoute.of(context);
  final at = FocusManager.instance.primaryFocus?.context;
  final over = at == null ? null : ModalRoute.of(at);
  // Under a sheet, a menu or a dialog there is nothing to come to.
  return over is PopupRoute ? route == over : route?.isCurrent ?? true;
}

String _nameOf(FocusNode node) {
  final context = node.context;
  if (context == null || !context.mounted) return node.debugLabel ?? 'gone';
  final words = <String>[];
  void look(Element element) {
    if (element.widget case final Text text) {
      words.add(text.data ?? text.textSpan?.toPlainText() ?? '');
    } else {
      element.visitChildren(look);
    }
  }

  (context as Element).visitChildren(look);
  final label = node.debugLabel;
  if (words.isEmpty) return label ?? '${context.widget.runtimeType}';
  return label == null ? words.join(' ') : '$label: ${words.join(' ')}';
}
