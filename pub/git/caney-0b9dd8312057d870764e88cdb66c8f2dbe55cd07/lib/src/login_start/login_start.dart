import 'platform_stub.dart' if (dart.library.io) 'platform_io.dart' as platform;

/// Stands in for the system in a test.
LoginStartSystem? loginStartForTesting;

/// What the system says of the app's start at sign-in.
enum LoginStartState {
  /// The app starts as the person signs in.
  on,

  /// It does not.
  off,

  /// The app asked for it and the person turned it off in the system's own settings, or macOS waits for their word there. Only they turn it on
  /// again.
  offByPerson,

  /// Another program starts in the app's name: an older copy of it, or one in another place. `set(true)` makes it this one.
  another,

  /// There is no such thing: a page, a phone, a package or a sandbox whose own settings say it.
  notHere,
}

/// The app's entry in a system.
abstract interface class LoginStartSystem {
  Future<LoginStartState> state();

  /// Tries it; what holds after is [state]'s to say.
  Future<void> set({required bool on});

  /// Whether the system started the app at sign-in, where [word] does not say it.
  Future<bool> begun();
}

/// Whether the app starts as this person signs in to the computer. Off until the app turns it on, at the person's word.
final class LoginStart {
  /// [app] names the entry: the app's id, as `dev.example.notes`. [name] is what a Linux desktop shows for it; Windows and macOS show the
  /// program's own. [word] is given to the start as its only argument. [app] and [word] are the same in every version of the app.
  LoginStart({
    required this._app,
    required this._name,
    this.word = '--background',
  }) {
    if (!RegExp(r'^[A-Za-z0-9][A-Za-z0-9._-]*$').hasMatch(_app)) {
      throw ArgumentError.value(_app, 'app', 'not an app id');
    }
    if (!RegExp(r'^[A-Za-z0-9._=-]+$').hasMatch(word)) {
      throw ArgumentError.value(word, 'word', 'not one plain word');
    }
  }

  final String _app, _name;
  final String word;

  late final LoginStartSystem? _ofSystem = platform.createLoginStart(
    app: _app,
    name: _name,
    word: word,
  );
  LoginStartSystem? get _system => loginStartForTesting ?? _ofSystem;

  /// What the system says now. Ask as the setting is shown, for the person may have changed it elsewhere.
  Future<LoginStartState> state() async =>
      await _system?.state() ?? LoginStartState.notHere;

  /// Turns it on or off, and answers what holds after: another state than was asked for is what the system or the person said. What the person
  /// turned off in the system's settings stays off.
  Future<LoginStartState> set(bool on) async {
    final system = _system;
    if (system == null) return LoginStartState.notHere;
    if (await system.state() != LoginStartState.offByPerson) {
      await system.set(on: on);
    }
    return system.state();
  }

  /// Whether the start with these [arguments] of `main` is the one at sign-in, for an app that begins with no window then. Flutter's binding is
  /// there before (`WidgetsFlutterBinding.ensureInitialized`).
  Future<bool> begun(List<String> arguments) async =>
      arguments.contains(word) || (await _system?.begun() ?? false);
}
