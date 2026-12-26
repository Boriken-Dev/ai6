import 'package:caney/shell.dart';
import 'package:material_ui/material_ui.dart';

import '../widgets/oo_inline.dart';

/// Every window of the app shows its own notices (caney's [ShellNotices]); this finds the queue of
/// the window a message begins in and keeps it findable until the message is shown.
///
/// A message shown after an `await` goes to the queue the call began with, and, when that window
/// has gone meanwhile, to the main window's, so it is never lost.
class OoNotice {
  OoNotice._(this._queue);

  /// The notices of the window of [context], taken now: ask before an `await`, show after it.
  factory OoNotice.of(BuildContext context) =>
      OoNotice._(ShellNotices.maybeOf(context));

  final ShellNotices? _queue;

  static final _live = <ShellNotices>{};
  static ShellNotices? _main;

  /// Tells that [queue] is drawn by a window that is open; [main] marks the main window's.
  static void register(ShellNotices queue, {bool main = false}) {
    _live.add(queue);
    if (main) _main = queue;
  }

  /// Tells that the window of [queue] has closed.
  static void unregister(ShellNotices queue) {
    _live.remove(queue);
    if (identical(_main, queue)) _main = null;
  }

  ShellNotices? get _target {
    final queue = _queue;
    if (queue != null && _live.contains(queue)) return queue;
    return _main;
  }

  /// A plain message; it goes away by itself. caney draws a notice's text as it is, so the
  /// backticks that mark code in a message another program wrote are left out ([withoutBackticks]).
  void show(
    String text, {
    NoticeKind kind = NoticeKind.info,
    NoticeAction? action,
  }) => _target?.show(withoutBackticks(text), kind: kind, action: action);

  /// A fault: it stays until the person dismisses it.
  void error(String text, {NoticeAction? action}) =>
      show(text, kind: NoticeKind.error, action: action);

  /// Takes the fault [text] away when it is the one shown: what it says has passed.
  void passed(String text) {
    final queue = _target;
    if (queue?.current?.text == withoutBackticks(text)) queue?.dismiss();
  }
}

/// Gives one window its notices and draws them over the window's content. A window that already
/// has a [ShellFrame] draws its own queue too: the nearest one is the one [OoNotice.of] finds.
class OoNoticeHost extends StatefulWidget {
  const OoNoticeHost({required this.child, this.main = false, super.key});

  final Widget child;

  /// Whether this is the main window, which takes the messages of a window that has closed.
  final bool main;

  @override
  State<OoNoticeHost> createState() => _OoNoticeHostState();
}

class _OoNoticeHostState extends State<OoNoticeHost> {
  final _notices = ShellNotices();

  @override
  void initState() {
    super.initState();
    OoNotice.register(_notices, main: widget.main);
  }

  @override
  void dispose() {
    OoNotice.unregister(_notices);
    _notices.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final drawn = ShellNoticesScope(
      notices: _notices,
      child: Stack(
        fit: StackFit.expand,
        children: [
          widget.child,
          Positioned(
            left: 0,
            right: 0,
            bottom: 0,
            child: NoticeView(notices: _notices),
          ),
        ],
      ),
    );
    // The notice's buttons have tooltips, which need an overlay.
    return Overlay.maybeOf(context) == null
        ? Overlay.wrap(child: drawn)
        : drawn;
  }
}

/// Owns the queue a [ShellFrame] draws, and tells [OoNotice] while it lives.
class OoFrameNotices {
  OoFrameNotices() {
    OoNotice.register(queue);
  }

  final queue = ShellNotices();

  void dispose() {
    OoNotice.unregister(queue);
    queue.dispose();
  }
}
