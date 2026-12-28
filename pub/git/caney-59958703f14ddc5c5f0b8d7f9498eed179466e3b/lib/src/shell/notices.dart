import 'dart:async';
import 'dart:collection';

import 'package:flutter/semantics.dart' show OrdinalSortKey;
import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import 'focus_ring.dart';
import 'line_end.dart';
import 'selectable_text_area.dart';
import 'shell_words.dart';

/// [LineEnd], with its words to select. It goes inside the card: a region around that would draw its shadow otherwise.
Widget _line({
  required Widget start,
  required Widget main,
  Widget? rest,
  Widget? end,
  required Widget close,
}) => PartText(
  child: LineEnd(
    start: start,
    main: main,
    rest: rest,
    // What is pressed is not text.
    end: end == null ? null : SelectionContainer.disabled(child: end),
    close: close,
  ),
);

/// What a notice is about: it sets the icon and its colour, and what a screen reader hears first.
enum NoticeKind { info, success, warning, error }

/// A button inside a notice: [onPressed] runs, and the notice goes.
@immutable
class NoticeAction {
  const NoticeAction({required this.label, required this.onPressed});

  final String label;
  final VoidCallback onPressed;
}

/// A short message for the person.
@immutable
class ShellNotice {
  const ShellNotice(
    this.text, {
    this.kind = NoticeKind.info,
    this.action,
    this.duration,
  });

  final String text;
  final NoticeKind kind;
  final NoticeAction? action;

  /// How long it stays, [ShellNotices.stays] until it is dismissed; null: as its [kind] does.
  final Duration? duration;

  bool _same(ShellNotice other) =>
      other.text == text &&
      other.kind == kind &&
      other.action?.label == action?.label;
}

/// One queue of short notices, shown one at a time by a [NoticeView].
///
/// A notice stays as long as [durations] gives its kind, and at least [actionDuration] when it
/// has an action; a kind given null, or left out, stays until it is dismissed (an error, by
/// default). It is held while [held] is true, the time starting again when it is let go. The
/// next notice waits behind one that stays, and the [NoticeView] shows how many wait. The same
/// notice shown again right behind itself is not queued twice.
class ShellNotices extends ChangeNotifier {
  ShellNotices({
    this.durations = defaultDurations,
    this.actionDuration = const Duration(seconds: 10),
  });

  /// Five seconds for information, success and a warning; an error stays.
  static const Map<NoticeKind, Duration?> defaultDurations = {
    NoticeKind.info: Duration(seconds: 5),
    NoticeKind.success: Duration(seconds: 5),
    NoticeKind.warning: Duration(seconds: 5),
    NoticeKind.error: null,
  };

  /// The [ShellNotice.duration] of a notice that stays until it is dismissed.
  static const Duration stays = Duration(microseconds: -1);

  /// How long a notice of each kind stays; null, or a kind left out, until it is dismissed.
  final Map<NoticeKind, Duration?> durations;

  /// The least a notice with an action stays, when its kind does not stay.
  final Duration actionDuration;

  /// How long [notice] stays, or null when it stays until it is dismissed.
  Duration? durationOf(ShellNotice notice) {
    if (notice.duration case final own?) return own == stays ? null : own;
    final kind = durations[notice.kind];
    if (kind == null || notice.action == null) return kind;
    return kind > actionDuration ? kind : actionDuration;
  }

  /// The queue of the window [context] is in: the [ShellNoticesScope] above it. Asserts there is
  /// one.
  static ShellNotices of(BuildContext context) {
    final notices = maybeOf(context);
    assert(notices != null, 'no ShellNoticesScope above this widget');
    return notices!;
  }

  /// The queue of the window [context] is in, or null when there is no [ShellNoticesScope].
  static ShellNotices? maybeOf(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<ShellNoticesScope>()?.notices;

  // The NoticeViews that show this queue: one at the end of a frame, so that a notice is drawn and
  // read out once. A view that takes another's place may come before the other goes.
  final _views = <Object>{};
  bool _checking = false;

  final _waiting = Queue<ShellNotice>();
  ShellNotice? _current;
  Timer? _timer;
  bool _held = false, _disposed = false;

  /// The notice being shown, or null.
  ShellNotice? get current => _current;

  /// How many notices wait behind [current].
  int get waiting => _waiting.length;

  /// Shows [text] now, or after the ones before it, for [duration] ([stays]: until it is dismissed;
  /// null: as long as its [kind] does).
  void show(
    String text, {
    NoticeKind kind = NoticeKind.info,
    NoticeAction? action,
    Duration? duration,
  }) {
    if (_disposed) return;
    final notice = ShellNotice(
      text,
      kind: kind,
      action: action,
      duration: duration,
    );
    final last = _waiting.isNotEmpty ? _waiting.last : _current;
    if (last != null && last._same(notice)) return;
    if (_current == null) {
      _current = notice;
      notifyListeners();
      _arm();
    } else {
      _waiting.add(notice);
      notifyListeners();
    }
  }

  /// Ends the notice being shown and starts the next one, if any.
  void dismiss() {
    if (_disposed || _current == null) return;
    _timer?.cancel();
    _held = false;
    _current = _waiting.isEmpty ? null : _waiting.removeFirst();
    notifyListeners();
    _arm();
  }

  /// Whether the person has the pointer or the keyboard focus on the notice; a [NoticeView] sets
  /// it. A held notice does not time out.
  bool get held => _held;
  set held(bool value) {
    if (_disposed || _held == value) return;
    _held = value;
    if (_current == null) return;
    if (value) {
      _timer?.cancel();
    } else {
      _arm();
    }
  }

  void _arm() {
    _timer?.cancel();
    final notice = _current;
    if (notice == null || _held) return;
    final duration = durationOf(notice);
    if (duration != null) _timer = Timer(duration, dismiss);
  }

  @override
  void dispose() {
    _disposed = true;
    _timer?.cancel();
    super.dispose();
  }
}

/// Gives the widgets of one window its queue of notices, which [ShellNotices.of] finds.
class ShellNoticesScope extends InheritedTheme {
  const ShellNoticesScope({
    super.key,
    required this.notices,
    required super.child,
  });

  final ShellNotices notices;

  // An InheritedTheme, so that dialogs, sheets and menus of the app's navigator have it too.
  @override
  Widget wrap(BuildContext context, Widget child) =>
      ShellNoticesScope(notices: notices, child: child);

  @override
  bool updateShouldNotify(ShellNoticesScope oldWidget) =>
      notices != oldWidget.notices;
}

/// Draws the current notice of [notices], if any, as a card at most 480 wide. The frame puts it
/// above the phone bar or the status bar.
///
/// The text is a live region, so a screen reader announces it with its kind. The pointer or the
/// focus on the card holds it. One queue has one view at a time: a second is an assertion.
class NoticeView extends StatefulWidget {
  const NoticeView({super.key, required this.notices});

  final ShellNotices notices;

  @override
  State<NoticeView> createState() => _NoticeViewState();
}

class _NoticeViewState extends State<NoticeView> {
  bool _hover = false, _focus = false;
  ShellNotice? _shown;

  @override
  void initState() {
    super.initState();
    _attach(widget.notices);
    widget.notices.addListener(_changed);
    _shown = widget.notices.current;
  }

  void _attach(ShellNotices notices) {
    notices._views.add(this);
    assert(() {
      if (!notices._checking) {
        notices._checking = true;
        WidgetsBinding.instance.addPostFrameCallback((_) {
          notices._checking = false;
          assert(
            notices._views.length <= 1,
            'two NoticeViews show one ShellNotices; a notice would be drawn and read out twice',
          );
        });
      }
      return true;
    }());
  }

  void _detach(ShellNotices notices) => notices._views.remove(this);

  @override
  void didUpdateWidget(NoticeView old) {
    super.didUpdateWidget(old);
    if (old.notices != widget.notices) {
      _detach(old.notices);
      _attach(widget.notices);
      old.notices.removeListener(_changed);
      widget.notices.addListener(_changed);
    }
  }

  @override
  void activate() {
    super.activate();
    _attach(widget.notices);
  }

  @override
  void deactivate() {
    _detach(widget.notices);
    super.deactivate();
  }

  @override
  void dispose() {
    _detach(widget.notices);
    widget.notices.removeListener(_changed);
    // A view that goes tells nobody that the pointer left it.
    if (_hover || _focus) widget.notices.held = false;
    super.dispose();
  }

  void _changed() {
    if (!mounted) return;
    final current = widget.notices.current;
    if (!identical(_shown, current)) {
      _shown = current;
      // A card that goes tells nobody that the pointer left it. The next notice takes its place under
      // the same pointer and focus, and is held by them.
      if (current == null) _hover = _focus = false;
      _hold();
    }
    setState(() {});
  }

  void _hold() => widget.notices.held = _hover || _focus;

  static IconData _icon(NoticeKind kind) => switch (kind) {
    NoticeKind.info => Icons.info_outline,
    NoticeKind.success => Icons.check_circle_outline,
    NoticeKind.warning => Icons.warning_amber,
    NoticeKind.error => Icons.error_outline,
  };

  /// [child] at [place] for a screen reader and for Tab, wherever it is drawn.
  static Widget _in(double place, Widget child) => Semantics(
    container: true,
    sortKey: OrdinalSortKey(place),
    child: FocusTraversalOrder(order: NumericFocusOrder(place), child: child),
  );

  @override
  Widget build(BuildContext context) {
    final notice = widget.notices.current;
    if (notice == null) return const SizedBox.shrink();
    final tokens = LookTokens.of(context);
    final words = ShellWords.of(context);
    final text = Theme.of(context).textTheme;
    final accent = switch (notice.kind) {
      NoticeKind.info => tokens.accent,
      NoticeKind.success => tokens.success,
      NoticeKind.warning => tokens.warning,
      NoticeKind.error => tokens.danger,
    };
    final prefix = words.noticeKind(notice.kind);
    final action = notice.action;
    return Padding(
      padding: const EdgeInsets.all(8),
      child: Align(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 480),
          child: MouseRegion(
            onEnter: (_) {
              _hover = true;
              _hold();
            },
            onExit: (_) {
              _hover = false;
              _hold();
            },
            child: Focus(
              canRequestFocus: false,
              skipTraversal: true,
              onFocusChange: (focused) {
                _focus = focused;
                _hold();
              },
              child: Material(
                color: tokens.raised,
                elevation: 3,
                shape: RoundedRectangleBorder(
                  borderRadius: BorderRadius.circular(tokens.controlRadius),
                  side: BorderSide(color: tokens.border),
                ),
                child: Padding(
                  padding: const EdgeInsetsDirectional.fromSTEB(12, 4, 4, 4),
                  child: Semantics(
                    container: true,
                    child: FocusTraversalGroup(
                      policy: OrderedTraversalPolicy(),
                      child: _line(
                        start: Padding(
                          padding: const EdgeInsetsDirectional.only(end: 12),
                          child: Icon(
                            _icon(notice.kind),
                            color: accent,
                            size: 20,
                          ),
                        ),
                        main: Padding(
                          padding: const EdgeInsets.symmetric(vertical: 8),
                          child: Semantics(
                            container: true,
                            sortKey: const OrdinalSortKey(0),
                            liveRegion: true,
                            label: prefix.isEmpty
                                ? notice.text
                                : '$prefix: ${notice.text}',
                            excludeSemantics: true,
                            child: Text(
                              notice.text,
                              maxLines: 4,
                              overflow: TextOverflow.ellipsis,
                              style: text.bodyMedium?.copyWith(
                                color: tokens.text,
                              ),
                            ),
                          ),
                        ),
                        rest: widget.notices.waiting > 0
                            ? Padding(
                                padding: const EdgeInsets.only(bottom: 4),
                                child: Semantics(
                                  container: true,
                                  sortKey: const OrdinalSortKey(1),
                                  liveRegion: true,
                                  child: Text(
                                    words.noticesWaiting(
                                      widget.notices.waiting,
                                    ),
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                    style: text.bodySmall?.copyWith(
                                      color: tokens.muted,
                                    ),
                                  ),
                                ),
                              )
                            : null,
                        end: action == null
                            ? null
                            : _in(
                                2,
                                TextButton(
                                  style: ButtonStyle(
                                    side: ringSide(
                                      context,
                                      themed: Theme.of(context)
                                          .textButtonTheme
                                          .style,
                                    ),
                                  ),
                                  onPressed: () {
                                    action.onPressed();
                                    if (identical(
                                      widget.notices.current,
                                      notice,
                                    )) {
                                      widget.notices.dismiss();
                                    }
                                  },
                                  child: Text(
                                    action.label,
                                    style: TextStyle(color: tokens.accent),
                                  ),
                                ),
                              ),
                        close: _in(
                          3,
                          IconButton(
                            style: ButtonStyle(
                              side: ringSide(
                                context,
                                themed: Theme.of(context).iconButtonTheme.style,
                              ),
                            ),
                            icon: Icon(
                              Icons.close,
                              size: 18,
                              semanticLabel: words.dismissNotice,
                            ),
                            color: tokens.muted,
                            tooltip: words.dismissNotice,
                            onPressed: widget.notices.dismiss,
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
