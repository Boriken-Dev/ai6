import 'package:flutter/foundation.dart';
import 'package:guatiao_flutter/guatiao_flutter.dart';

import 'paths.dart';

/// The path the app proposes for the field at [path], from the draft as it is
/// now, without its secrets; null for none.
typedef ProposePath = String? Function(String path, Map<String, Object?> draft);

/// Which path fields of a draft follow the app's proposals. Whether one may is
/// decided when it is first seen. Kept with the model, so a form built again
/// knows.
class Proposals {
  Proposals._(this.model) {
    look(null, const {});
  }

  factory Proposals.of(FormModel model) => _kept[model] ??= Proposals._(model);

  /// The proposals of [model], null where none were ever asked for.
  static Proposals? maybe(FormModel model) => _kept[model];

  static final _kept = Expando<Proposals>();

  final FormModel model;

  // All by `FormModel.placeOf`, which stays with a field as list entries before
  // it come and go.

  // What a following field was last given, and whether the person has written it
  // before; null for one that does not follow.
  final _follows = <String, ({String value, bool own})?>{};
  // The path each was last seen at.
  final _seenAt = <String, String>{};
  final _drawn = <String>{};

  // By path.
  final _choices = <String>{};

  /// The field at [path] is drawn with the app's choices: it takes no path.
  void offersChoices(String path) => _choices.add(path);

  /// The person chose what [path] holds: it follows no more.
  void chosen(String path) => _follows[model.placeOf(path)] = null;

  /// The person took the proposal [value] for [path]: followed again, and
  /// theirs all the same.
  void taken(String path, String value) =>
      _follows[model.placeOf(path)] = (value: value, own: true);

  /// What was saved follows nothing more.
  void saved() {
    look(null, const {});
    _follows.updateAll((_, _) => null);
  }

  /// Writes what [propose] answers into the fields that follow it, drawn or
  /// not, and returns the proposals for those in [drawn]: the paths of the
  /// fields on the screen, and whether the focus is in each. With no [propose]
  /// it only takes note of what is there. With [choosing], where the app gives
  /// choices, a field never drawn is not known to take a path. Nothing is
  /// written at or under a path of [unavailable].
  Map<String, String> look(
    ProposePath? propose,
    Map<String, bool> drawn, {
    bool choosing = false,
    Iterable<String> unavailable = const [],
  }) {
    _forget();
    _drawn.addAll(drawn.keys.map(model.placeOf));
    final offered = <String, String>{};
    Map<String, Object?>? draft;
    for (final slot in model.fields()) {
      final path = slot.path;
      if (slot.sensitive ||
          !takesPath(slot.widget, slot.schema) ||
          _choices.contains(path)) {
        continue;
      }
      final place = slot.place;
      final now = model.text(path) ?? '';
      _seenAt[place] = path;
      _follows.putIfAbsent(
        place,
        () =>
            slot.required &&
                !slot.schema.types.contains('null') &&
                !model.holds(path)
            ? (value: now, own: false)
            : null,
      );
      // Written by somebody else: theirs from now on.
      if (_follows[place] case final follow? when follow.value != now) {
        _follows[place] = null;
      }
      if (propose == null || choosing && !_drawn.contains(place)) continue;
      final String? proposal;
      try {
        proposal = propose(path, draft ??= model.openValue());
      } catch (error, stack) {
        FlutterError.reportError(
          FlutterErrorDetails(
            exception: error,
            stack: stack,
            library: 'caney_forms',
            context: ErrorDescription('while asking for a proposed path'),
          ),
        );
        continue;
      }
      if (proposal == null || proposal.isEmpty) continue;
      final focused = drawn[path];
      if (focused != null) offered[path] = proposal;
      final follow = _follows[place];
      // Never under the person's hands.
      if (follow == null || proposal == now || focused == true) continue;
      // Not one that would bring about what it lies in.
      if (focused == null && !model.holds(path)) {
        final owner = slot.ownerPath;
        if (owner.isNotEmpty && !model.holds(owner)) continue;
      }
      if (unavailable.any((at) => isUnder(path, at))) continue;
      _follows[place] = (value: proposal, own: follow.own);
      model.setValue(path, proposal);
      // The app's writing, unless the person wrote there before.
      if (!follow.own) model.settle(path);
      draft = null;
    }
    return offered;
  }

  /// A map entry added again under its key is a new one, at the same place.
  void _forget() {
    bool gone(String path) {
      for (var at = path; at.isNotEmpty; at = ownerPath(at)) {
        if (at.endsWith(']') && !model.holds(at)) return true;
      }
      return false;
    }

    _seenAt.removeWhere((place, path) {
      if (!gone(path)) return false;
      _follows.remove(place);
      return true;
    });
  }
}
