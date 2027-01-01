import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'backend.dart';
import 'background.dart';
import 'chrome.dart';
import 'model.dart';

enum _Mode { asking, failed, done }

/// A sign-out that has to go through: the screen that stands while the host is told, and stays where it could not be.
///
/// It calls [signOut] once the build that made it is done. While that runs it says so; where it threw, or took longer
/// than [timeLimit], it says that the person may still be signed in and offers to try again. It never tries again by
/// itself. It is shown in place of the app until [onSignedOut], so nobody is asked who they are while a session still
/// stands. Pushed as a route, Back does not take it away before that.
class SignOutFlow extends StatefulWidget {
  const SignOutFlow({
    required this.signOut,
    required this.brand,
    required this.onSignedOut,
    this.session,
    this.strings = const SignInStrings(),
    this.background,
    this.reasonText,
    this.timeLimit = const Duration(seconds: 30),
    this.frame,
    super.key,
  });

  /// Ends the session at the host: returns once it has ended (a host that knows of none counts), and throws when it may
  /// not have. [givenUp] completes when the screen stops waiting: the request is to be ended then, and nothing the call
  /// does after that is read.
  final Future<void> Function(Future<void> givenUp) signOut;
  final SignInBrand brand;

  /// Called once, when [signOut] returned: the one the screen had as that call was made. What the app keeps of the session
  /// is forgotten here, not before. It comes after the frame that shows the sign-out done, so a pushed route can be popped
  /// with `maybePop` in it.
  final VoidCallback onSignedOut;

  /// Names the session that is to end, compared by `==`: another one gives the call up and begins again. Given where one
  /// place shows the sign-out of one session and then of another, which else would never be asked. Keep the value: one
  /// made in `build`, or cleared to null while the screen shows, asks again.
  final Object? session;
  final SignInStrings strings;
  final SignInBackground? background;

  /// Words for the reason of a [SignInDenied] or [SignInHeld] that [signOut] threw, shown after
  /// [SignInStrings.signOutFailed]; the method is always null. The same function as [SignInFlow]'s may be given.
  final String Function(String reason, SignInMethodKind? method)? reasonText;

  /// How long one call of [signOut] is waited for.
  final Duration timeLimit;

  /// Wraps every panel, so an app's own way elsewhere is always there.
  final Widget Function(BuildContext context, Widget panel)? frame;

  @override
  State<SignOutFlow> createState() => _SignOutFlowState();
}

class _SignOutFlowState extends State<SignOutFlow> {
  var _mode = _Mode.asking;

  /// The reason of the refusal the last call threw.
  String? _reason;

  /// The call that is waited for: completing it gives that call up.
  Completer<void>? _waited;
  Timer? _limit;

  /// Goes up as the sign-out of a session begins.
  var _begun = 0;

  @override
  void initState() {
    super.initState();
    _begin();
  }

  @override
  void didUpdateWidget(SignOutFlow old) {
    super.didUpdateWidget(old);
    if (old.session == widget.session) return;
    _stopWaiting()?.complete();
    _mode = _Mode.asking;
    _begin();
  }

  /// Asks once this build is done: what the call tells the app at once may draw above this screen.
  void _begin() {
    final begun = ++_begun;
    scheduleMicrotask(() {
      if (mounted && begun == _begun) unawaited(_ask());
    });
  }

  @override
  void dispose() {
    _stopWaiting()?.complete();
    super.dispose();
  }

  /// No call is waited for any more; answers the one that was.
  Completer<void>? _stopWaiting() {
    _limit?.cancel();
    final waited = _waited;
    _waited = null;
    return waited;
  }

  Future<void> _ask() async {
    final signedOut = widget.onSignedOut;
    final call = _waited = Completer<void>();
    _limit = Timer(widget.timeLimit, () {
      _stopWaiting()?.complete();
      _failed(null);
    });
    try {
      await widget.signOut(call.future);
    } on SignInDenied catch (refusal) {
      if (_waited == call) _failed(refusal.reason);
      return;
    } on SignInHeld catch (wait) {
      if (_waited == call) _failed(wait.reason);
      return;
    } catch (_) {
      // Nothing of the error is shown or logged: it may hold what the app sent.
      if (_waited == call) _failed(null);
      return;
    }
    if (_waited != call) return;
    _stopWaiting();
    setState(() => _mode = _Mode.done);
    // A route is held until the frame that draws this. A hidden app draws none, so there it is told at once.
    final binding = WidgetsBinding.instance;
    binding.framesEnabled
        ? binding.addPostFrameCallback((_) => signedOut())
        : signedOut();
  }

  void _failed(String? reason) {
    _stopWaiting();
    setState(() {
      _mode = _Mode.failed;
      _reason = reason;
    });
  }

  void _again() {
    // A second press can come before the frame that takes the button away.
    if (_mode != _Mode.failed) return;
    setState(() => _mode = _Mode.asking);
    unawaited(_ask());
  }

  String get _message {
    final strings = widget.strings;
    switch (_mode) {
      case _Mode.asking:
        return strings.signingOut;
      case _Mode.done:
        return strings.signedOut;
      case _Mode.failed:
        final why = switch ((_reason, widget.reasonText)) {
          (final reason?, final words?) => words(reason, null),
          _ => '',
        };
        return why.isEmpty
            ? strings.signOutFailed
            : '${strings.signOutFailed} $why';
    }
  }

  @override
  Widget build(BuildContext context) {
    final panel = SignInMessagePanel(
      brand: widget.brand,
      background: widget.background,
      strings: widget.strings,
      heading: widget.strings.signOutHeading,
      message: _message,
      busy: _mode == _Mode.asking,
      retry: _mode == _Mode.failed ? _again : null,
    );
    return PopScope(
      // Back does not take a pushed screen off before it is done; the first route is left as ever.
      canPop: _mode == _Mode.done || (ModalRoute.of(context)?.isFirst ?? true),
      child: widget.frame?.call(context, panel) ?? panel,
    );
  }
}
