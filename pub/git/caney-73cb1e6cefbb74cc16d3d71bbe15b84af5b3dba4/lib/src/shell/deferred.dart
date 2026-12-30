import 'dart:async';

import 'package:clock/clock.dart';
import 'package:material_ui/material_ui.dart';

import '../web/reload_page.dart';
import 'empty_state.dart';
import 'shell_words.dart';

/// After this a load that has not answered may be asked for again.
const _patience = Duration(seconds: 20);

/// A part of the app that is loaded when it is first asked for: the `loadLibrary` of a `deferred as` import, or any load
/// done once. All who ask share one load; one that failed is started again by the next, and so is one that has not
/// answered in 20 seconds, whose answer still counts if it comes first.
///
/// Its listeners are told as a load ends, and as another is started. Keep one for each part, in a `final` beside the
/// import.
class DeferredPart extends ChangeNotifier {
  DeferredPart(this._load);

  final Future<void> Function() _load;

  /// What all who wait are answered by; null before a load and after one that failed.
  Completer<void>? _done;

  /// How long the newest try has run.
  Stopwatch? _age;
  int _tries = 0;
  bool _ready = false, _disposed = false;
  Object? _error;

  bool get isReady => _ready;

  /// What the last load threw; null while one runs and once one has succeeded.
  Object? get error => _error;

  bool get _late => !_ready && _done != null && _age!.elapsed >= _patience;

  /// Loads it, or answers the load that runs or has succeeded. Throws what that load threw, which is also given to
  /// `FlutterError.reportError`.
  Future<void> load() {
    final running = _done;
    if (running != null && !_late) return running.future;
    final done = _done ??= Completer<void>();
    _error = null;
    _age = clock.stopwatch()..start();
    // A try beside one that hangs: those who showed the button for it take it away.
    if (++_tries > 1 && running != null) scheduleMicrotask(_tell);
    unawaited(_try(_tries));
    return done.future;
  }

  Future<void> _try(int number) async {
    try {
      // In a task of its own, so that nothing is told of it while the one who asked is still being built.
      await Future<void>.microtask(_load);
    } catch (error, stack) {
      FlutterError.reportError(
        FlutterErrorDetails(
          exception: error,
          stack: stack,
          library: 'caney',
          context: ErrorDescription('while loading a deferred part'),
        ),
      );
      // Of an older try the newer one is still asked.
      if (_ready || number != _tries) return;
      final done = _done!;
      _done = null;
      _error = error;
      done.completeError(error, stack);
      return _tell();
    }
    if (_ready) return;
    _ready = true;
    _error = null;
    // None where a newer try has failed.
    (_done ??= Completer<void>()).complete();
    _tell();
  }

  void _tell() {
    if (!_disposed) notifyListeners();
  }

  @override
  void dispose() {
    _disposed = true;
    super.dispose();
  }
}

/// What a [DeferredPart] draws: nothing for a quarter of a second, then that it is loading, then [builder]'s; where the
/// load failed, that it did, with a button to try again and, in a browser, one that loads the page again. The same two
/// buttons stand under the sign of loading once a load has run for 20 seconds.
///
/// It fills the room it is given, so it goes where a page or a pane goes.
class DeferredView extends StatefulWidget {
  const DeferredView({super.key, required this.part, required this.builder});

  final DeferredPart part;

  /// Called once the part is here: what it names of the deferred library is safe to use.
  final WidgetBuilder builder;

  @override
  State<DeferredView> createState() => _DeferredViewState();
}

class _DeferredViewState extends State<DeferredView> {
  static const _quiet = Duration(milliseconds: 250);

  bool _slow = false;
  Timer? _timer, _wait;

  @override
  void initState() {
    super.initState();
    widget.part.addListener(_changed);
    _ask();
  }

  @override
  void didUpdateWidget(DeferredView old) {
    super.didUpdateWidget(old);
    if (old.part == widget.part) return;
    old.part.removeListener(_changed);
    widget.part.addListener(_changed);
    _ask();
  }

  @override
  void dispose() {
    widget.part.removeListener(_changed);
    _timer?.cancel();
    _wait?.cancel();
    super.dispose();
  }

  void _changed() {
    setState(() {});
    _watch();
  }

  /// Builds again when the load that runs has run too long.
  void _watch() {
    _wait?.cancel();
    final part = widget.part;
    if (part.isReady || part._done == null || part._late) return;
    _wait = Timer(_patience - part._age!.elapsed, () => setState(() {}));
  }

  void _ask() {
    _timer?.cancel();
    _slow = widget.part._done != null && widget.part._late;
    if (widget.part.isReady) return;
    if (!_slow) _timer = Timer(_quiet, () => setState(() => _slow = true));
    // Its failure is read from the part.
    widget.part.load().ignore();
    _watch();
  }

  @override
  Widget build(BuildContext context) {
    final part = widget.part;
    if (part.isReady) {
      _timer?.cancel();
      return widget.builder(context);
    }
    final words = ShellWords.of(context);
    if (part.error != null) {
      final reload = pageReload;
      return EmptyState(
        icon: Icons.cloud_off,
        title: words.partFailed,
        body: reload == null ? null : words.partUpdated,
        problem: true,
        actions: [
          FilledButton(
            onPressed: () => setState(_ask),
            child: Text(words.tryAgain),
          ),
          if (reload != null)
            TextButton(onPressed: reload, child: Text(words.reloadPage)),
        ],
      );
    }
    if (!_slow) return const SizedBox.shrink();
    final turning = SizedBox.square(
      dimension: 24,
      child: CircularProgressIndicator(
        strokeWidth: 2,
        semanticsLabel: words.partLoading,
      ),
    );
    if (!part._late) return Center(child: turning);
    final reload = pageReload;
    return Center(
      child: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          spacing: 8,
          children: [
            turning,
            TextButton(
              onPressed: () => setState(_ask),
              child: Text(words.tryAgain),
            ),
            if (reload != null)
              TextButton(onPressed: reload, child: Text(words.reloadPage)),
          ],
        ),
      ),
    );
  }
}
