import 'package:shared_preferences/shared_preferences.dart';

import 'negotiator.dart';

/// `[unex] negotiate`: when the app signs in by itself with the computer's ticket.
enum SignInByTicket {
  /// Once when the sign-in page opens.
  auto('auto'),

  /// As [auto], but only where the button has worked before.
  afterSuccess('after_success'),

  /// Never, and no button for it.
  off('off');

  const SignInByTicket(this.word);

  final String word;

  static SignInByTicket? of(String word) =>
      values.where((when) => when.word == word).firstOrNull;
}

/// When a ticket is tried without the person asking, and what the last tries came to.
///
/// It is tried once in the life of the page or window at most, and never after a sign-out until
/// the person presses the button. Where a refused try may show the browser's own password prompt,
/// the refusal is remembered and nothing is tried again until the button has worked.
class SingleSignOn {
  SingleSignOn({
    required this.negotiator,
    this.when = SignInByTicket.auto,
    SignOutMark? mark,
    this._preferences = SharedPreferences.getInstance,
  }) : _mark = mark ?? platformSignOutMark();

  final Negotiator negotiator;
  final SignInByTicket when;
  final SignOutMark _mark;
  final Future<SharedPreferences> Function() _preferences;
  var _tried = false;

  static const _worked = 'worked';
  static const _refused = 'refused';

  static String _key(Uri api) => 'oo.single_sign_on.${api.origin}';

  /// Whether the page has a button for the ticket.
  bool usable(Uri api) => when != SignInByTicket.off && negotiator.usable(api);

  /// Whether to try now without being asked. A yes is given once.
  Future<bool> triesItself(Uri api) async {
    if (_tried || _mark.isSet || !usable(api)) return false;
    _tried = true;
    String? last;
    try {
      last = (await _preferences()).getString(_key(api));
    } on Object {
      // No storage: nothing is known of earlier tries.
    }
    return switch (when) {
      SignInByTicket.auto => !negotiator.mayPrompt || last != _refused,
      SignInByTicket.afterSuccess => last == _worked,
      SignInByTicket.off => false,
    };
  }

  /// The person pressed the button.
  void pressed() => _mark.clear();

  /// The person signed out, or was signed out.
  void signedOut() => _mark.put();

  /// The gateway at [api] took a ticket.
  Future<void> worked(Uri api) => _remember(api, _worked);

  /// The gateway at [api] refused a ticket, or got none.
  Future<void> refused(Uri api) async {
    if (negotiator.mayPrompt) await _remember(api, _refused);
  }

  Future<void> _remember(Uri api, String what) async {
    try {
      await (await _preferences()).setString(_key(api), what);
    } on Object {
      // No storage: the next load begins as the first did.
    }
  }
}
