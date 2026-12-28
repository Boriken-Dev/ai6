import 'login_start.dart';

/// Stands in for the system's sign-in entries in a widget test, from when it is made until [dispose]; one at a time. Without it `flutter test` has
/// none, and nothing is changed for whoever runs the test.
final class TestLoginStart {
  TestLoginStart({
    this.state = LoginStartState.off,
    this.begun = false,
    this.refuses = false,
  }) {
    if (loginStartForTesting != null) {
      throw StateError('A TestLoginStart is in place already.');
    }
    loginStartForTesting = _TestSystem(this);
  }

  /// What the system says: also what the person did in its settings.
  LoginStartState state;

  /// Whether macOS says that this start is the one at sign-in; elsewhere the word among the arguments does.
  bool begun;

  /// Whether the system takes nothing from the app.
  bool refuses;

  void dispose() => loginStartForTesting = null;
}

final class _TestSystem implements LoginStartSystem {
  _TestSystem(this._test);

  final TestLoginStart _test;

  @override
  Future<LoginStartState> state() async => _test.state;

  @override
  Future<void> set({required bool on}) async {
    if (_test.refuses || _test.state == LoginStartState.notHere) return;
    _test.state = on ? LoginStartState.on : LoginStartState.off;
  }

  @override
  Future<bool> begun() async => _test.begun;
}
