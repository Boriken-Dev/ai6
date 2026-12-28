import '../shell/anywhere_key.dart';
import '../shell/chord_id.dart';
import '../shell/shortcuts.dart';
import 'anywhere_keys.dart';
import 'anywhere_system.dart';

/// Stands in for the system's keys in a widget test, from when it is made until [dispose]; one at a time. Make it before the app calls
/// `AnywhereKeys.follow`. Without it `flutter test` has none, and no key is ever taken from whoever runs the test.
final class TestAnywhereKeys {
  TestAnywhereKeys() {
    if (anywhereSystemForTesting != null) {
      throw StateError('A TestAnywhereKeys is in place already.');
    }
    anywhereSystemForTesting = _TestSystem(this);
  }

  /// What the system answers for chord text (`Ctrl+Alt+K`): every other keys are had.
  final answers = <String, AnywhereKey>{};

  AnywhereHost? _host;
  List<AnywhereWish> _wishes = const [];

  /// The ids of the shortcuts asked for now.
  List<String> get asked => [for (final wish in _wishes) wish.id];

  AnywhereHost get _there =>
      _host ?? (throw StateError('The app asked for no keys.'));

  static Object _chord(String text) => chordId(
    ShortcutTable.parse(text) ??
        (throw ArgumentError.value(text, 'keys', 'not chord text')),
  );

  AnywhereKey _answer(AnywhereWish wish) => answers.entries
      .firstWhere(
        (each) => _chord(each.key) == chordId(wish.keys),
        orElse: () => const MapEntry('', AnywhereKey(AnywhereKeyState.on)),
      )
      .value;

  /// The person presses [keys] in another program; nothing happens where the app does not have them.
  void press(String keys, {String? token}) {
    for (final wish in _wishes) {
      if (chordId(wish.keys) == _chord(keys) &&
          _answer(wish).state == AnywhereKeyState.on) {
        _there.pressed(wish.id, token: token);
      }
    }
  }

  /// The system says something else of [id], as after the person was asked.
  void change(String id, AnywhereKey key) => _there.changed(id, key);

  void dispose() {
    anywhereSystemForTesting = null;
    // This is a test's.
    // ignore: invalid_use_of_visible_for_testing_member
    AnywhereKeys.forgetForTesting();
  }
}

final class _TestSystem implements AnywhereSystem {
  _TestSystem(this._test);

  final TestAnywhereKeys _test;

  @override
  Future<Map<String, AnywhereKey>> set(
    List<AnywhereWish> wishes,
    AnywhereHost host,
  ) async {
    _test
      .._host = host
      .._wishes = wishes;
    return {for (final wish in wishes) wish.id: _test._answer(wish)};
  }

  @override
  Future<void> stop() async => _test._wishes = const [];
}
