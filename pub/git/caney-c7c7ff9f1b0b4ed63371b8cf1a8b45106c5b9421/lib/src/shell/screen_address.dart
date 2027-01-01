import 'dart:async';
import 'dart:convert';
import 'dart:math';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../windows/page_address.dart';
import 'back_handler.dart';
import 'key_claims.dart';
import 'open_menus.dart';

part 'page_stack.dart';

/// What a change of the address does to the browser's history.
enum AddressStep {
  /// A new entry.
  enter,

  /// The entry shown takes the new address.
  replace,

  /// An entry of its own that the next [pass] takes the place of, unless it
  /// was shown for [ScreenAddress.passing].
  pass,

  /// The nearest entry under that shows the address is gone back to; with
  /// none, the entry shown takes it. For a list its screens go back to.
  back,
}

/// How long the browser is given to answer a step.
const _answerWait = Duration(seconds: 2);

/// The most entries a trail holds, and as many as a browser keeps of a history.
const _most = 50;

/// An entry of ours that lies under another: its id, its address, and its key
/// in the Navigation API where the browser has one.
typedef _Under = ({String id, Uri at, String? key});

/// A page under the one an entry of a [PageStack] shows: its address, and the id
/// of the entry that showed it.
typedef _Beneath = ({Uri at, String? id});

/// What an entry's state holds: its id, the entries under it, the nearest last,
/// whether [AddressStep.pass] made it, whether the history had been full, and
/// the pages under its own, the foot first, null where not said.
typedef _Entry = ({
  String id,
  List<_Under> under,
  bool pass,
  bool full,
  List<_Beneath>? beneath,
});

/// What the history is to say next: an address; of a [PageStack] ([page]) the
/// id of the entry that showed its page, the pages under that, what a change to
/// it does, whether it is a page just pushed, and what is to be told as the entry
/// says it: the answer is whether there is more to write.
typedef _Target = ({
  Uri at,
  bool page,
  String? id,
  List<_Beneath>? beneath,
  AddressStep? step,
  bool pushed,
  bool Function(String entry) wrote,
});

bool _nothingMore(String entry) => false;

final _random = Random();

/// An id no other entry has, in this run of the app or another.
String _newId() =>
    [for (var i = 0; i < 2; i++) _random.nextInt(0x7fffffff).toRadixString(36)]
        .join('-');

/// Keeps a page's address and the screen saying the same: an address opened,
/// typed or come to by back and forward is shown, and what the screen shows is
/// written there.
///
/// Give [config] to `MaterialApp.router`, and dispose this with the app. Each
/// history entry has an id and lists the entries under it, so going to one of
/// them in the app goes back in the browser and forward still leads on.
class ScreenAddress extends RouterDelegate<RouteInformation>
    with ChangeNotifier, PopNavigatorRouterDelegateMixin<RouteInformation> {
  /// [home] is drawn at every address, under a navigator its dialogs open in.
  /// [changes] tells that what is shown may have changed, and [shown] gives its
  /// address, null while it is not known: nothing is written then. [show] is
  /// called with an address opened, typed, or come to by back and forward,
  /// whose parts are text: one with `%E9` in it names nothing. What these throw
  /// is reported to [FlutterError.reportError], and that address names nothing.
  ///
  /// [step] says what a change from one address to another does; without one
  /// another path enters, one above it (`/` or `/films` of `/films/7`) is gone
  /// back to, and another query replaces. [information] is
  /// `pageRouteInformationProvider()` when null. [follows] is whether the
  /// address is written: null, in a browser.
  ScreenAddress({
    required this._home,
    required Listenable changes,
    required this._shown,
    required this._show,
    this._step,
    Duration passing = const Duration(seconds: 5),
    PlatformRouteInformationProvider? information,
    bool? follows,
  }) : _changes = changes,
       _passingFor = passing,
       _information = information ?? pageRouteInformationProvider(),
       _follows = follows ?? kIsWeb {
    changes.addListener(_later);
  }

  final WidgetBuilder _home;
  final Listenable _changes;
  final Uri? Function() _shown;
  final void Function(Uri address) _show;
  final AddressStep Function(Uri from, Uri to)? _step;
  final Duration _passingFor;
  final PlatformRouteInformationProvider _information;
  final bool _follows;

  /// For `MaterialApp.router`.
  late final RouterConfig<RouteInformation> config = RouterConfig(
    routeInformationProvider: _information,
    routeInformationParser: const _AsItComes(),
    routerDelegate: this,
    backButtonDispatcher: RootBackButtonDispatcher(),
  );

  /// The history's entry shown: its address, its id, the entries under it and
  /// its key in the Navigation API.
  Uri get _at => _atNow;
  set _at(Uri to) {
    _atNow = to;
    WidgetsBinding.instance
      ..addPostFrameCallback((_) {
        _drawnAt = _atNow;
        _drawnId = _id;
      })
      ..ensureVisualUpdate();
  }

  Uri _atNow = Uri(path: '/');
  String _id = _newId();
  List<_Under> _trail = const [];
  String? _key;

  /// The pages the entry shown says are under its own.
  List<_Beneath>? _beneath;

  /// The history's length, null while what was written has not reached it.
  /// Nothing more is written meanwhile: [_skipped] says that something waits.
  int? _length;
  bool _writing = false;
  bool _skipped = false;

  /// Whether the entry shown was made by [AddressStep.pass].
  bool _byPass = false;

  /// Whether the history has been full: its limit may then have dropped any
  /// entry, and without the Navigation API no steps are counted in it again.
  bool _full = false;

  /// Running while such an entry has not been shown for long.
  Timer? _fresh;

  /// The next write is of the same place, said the one way the app writes it.
  bool _settling = false;

  /// The opening address is not yet taken: nothing is written.
  bool _opening = true;

  /// The entry the browser was asked to go to, until it answers.
  _Under? _expected;
  Timer? _answer;

  /// The routes open over the home as an address was come to, each with the
  /// addresses it was shown at, and what was shown then, until what is shown is
  /// known again.
  ({Map<Route<Object?>, Set<Uri>> open, Uri was})? _left;
  late final _routes = _Routes(_began);

  /// What is known of each route and each [BackStep] that opened over a screen.
  final _seen = Expando<_Seen>();
  final _steps = <BackStep>{};
  late final _watch = _Watch(this);

  /// The address and the entry as the last frame was drawn: what something
  /// opened over.
  Uri _drawnAt = Uri(path: '/');
  late String _drawnId = _id;

  /// From an address come to until [_shown] knows what is there: what opens
  /// meanwhile is that address's own.
  bool _coming = true;

  /// A Back nobody took, which the browser still has to do, and the entry it
  /// is let past to.
  ({_Under to, int steps})? _owed;
  String? _letPast;

  /// The address before the step a browser's Back is undoing.
  Uri? _returnsTo;

  bool _scheduled = false;
  bool _disposed = false;

  // What a PageStack changes: it knows its pages and the entry of each.
  late _Target? Function(String entry, Uri at) _target = (_, _) {
    final at = _shown();
    return at == null
        ? null
        : (
            at: at,
            page: false,
            id: null,
            beneath: null,
            step: null,
            pushed: false,
            wrote: _nothingMore,
          );
  };
  late void Function(
    Uri address, {
    String? id,
    List<_Under>? under,
    List<_Beneath>? beneath,
    required bool added,
  })
  _come = (address, {id, under, beneath, required added}) => _show(address);
  void Function(Uri address, List<_Beneath>? beneath)? _openNow;
  void Function()? _opened;

  /// Where no address is written.
  void Function()? _settled;
  Route<Object?>? Function()? _overUnder;

  /// Has the app show again what was there before a step replaced it.
  late void Function(Uri address) _restore = _show;
  Future<bool> Function()? _popUnder;
  bool Function()? _canPopUnder;
  bool Function()? _refusesUnder;

  @override
  final GlobalKey<NavigatorState> navigatorKey = GlobalKey();

  /// Nothing for the [Router] to report: the history is written here.
  @override
  RouteInformation? get currentConfiguration => null;

  @override
  Future<void> setInitialRoutePath(RouteInformation configuration) {
    final uri = _arrived(configuration.uri);
    _at = _written(uri);
    _length = _counted(historyLength(_information));
    _key = historyKeys(_information)?.lastOrNull;
    if (_entryIn(configuration.state) case final entry?) {
      _full = _full || entry.full;
      _id = entry.id;
      _trail = entry.under;
      _byPass = entry.pass;
      _beneath = entry.beneath;
    }
    // A browser keeps one entry for a page until it is told more.
    if (_follows) _report(replace: true);
    if (_openNow case final open? when _isText(uri)) {
      _guard(() => open(uri, _beneath));
    }
    // Not while the first frame is being built: what is shown may change what
    // is above the router.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      // Not where another address has been come to meanwhile.
      if (_disposed || !_opening) return;
      _opening = false;
      if (_opened case final opened?) {
        _settling = true;
        opened();
        _later();
      } else {
        _take(uri, added: true);
      }
    });
    WidgetsBinding.instance.ensureVisualUpdate();
    return SynchronousFuture(null);
  }

  /// A route from a browser's history is a path, whatever it looks like: only
  /// elsewhere is a link handed over, with a scheme.
  Uri _arrived(Uri uri) =>
      _follows && uri.hasScheme ? Uri.tryParse('/$uri') ?? Uri(path: '/') : uri;

  /// Back, forward, an address typed, or a link handed over by the system.
  @override
  Future<void> setNewRoutePath(RouteInformation configuration) {
    final uri = _arrived(configuration.uri);
    final expected = _expected;
    _stopWaiting();
    _stopPassing();
    _opening = false;
    final keys = historyKeys(_information);
    final length = _counted(historyLength(_information));
    var entry = _entryIn(configuration.state);
    _full = _full || (entry?.full ?? false);
    final answered = expected != null && entry?.id == expected.id;
    if (expected != null && !answered && entry != null) {
      // What was expected and is not there is never asked for again.
      entry = (
        id: entry.id,
        under: [
          for (final each in entry.under)
            if (each.id != expected.id) each,
        ],
        pass: entry.pass,
        full: entry.full,
        beneath: entry.beneath,
      );
    }
    if (!answered) _owed = null;
    if (entry != null && !answered && _refused(entry.id)) {
      return SynchronousFuture(null);
    }
    final from = (id: _id, at: _at, key: _key);
    final known = _trail;
    // Whether the browser put this entry over the one shown, or a system
    // handed a link over. One a browser adds holds no state: another script's
    // entry come back to is told from it by that.
    final added =
        entry == null &&
        (!_follows || historyBare(_information) && _added(keys, length));
    _at = _written(uri);
    _key = keys?.lastOrNull;
    _length = length;
    _byPass = entry?.pass ?? false;
    _beneath = entry?.beneath;
    if (entry == null) {
      // Nothing of ours: what lies under it is known only where it was just
      // put over the one shown.
      _trail = added ? _onto(known, from) : const [];
      _id = _newId();
      if (_follows) _report(replace: true);
      _take(uri, added: added);
      return SynchronousFuture(null);
    }
    final back = known.any((each) => each.id == entry!.id);
    final forward =
        !back &&
        (entry.under.any(
              (each) =>
                  each.id == from.id ||
                  from.key != null && each.key == from.key,
            ) ||
            known.isEmpty &&
                entry.under.isNotEmpty &&
                _same(entry.under.last.at, from.at));
    _id = entry.id;
    _trail = entry.under;
    if (answered) {
      // Our own step, not shown: what is shown is compared again.
      _shownAt(_at);
      _later();
      _goOn();
    } else {
      _take(
        uri,
        id: entry.id,
        under: forward ? entry.under : null,
        beneath: entry.beneath,
      );
    }
    return SynchronousFuture(null);
  }

  bool _added(List<String>? keys, int length) => keys == null
      ? _length != null && length == _length! + 1
      : keys.length > 1 && keys[keys.length - 2] == _key && keys.last != _key;

  /// The browser's own Back that the app takes as its own: from a screen that
  /// lets itself not be left, and, of one entry, over what was opened with none.
  /// The step is taken back and what it was counted for is asked; where nobody
  /// takes it, the browser goes after all.
  bool _refused(String id) {
    if (id == _letPast) {
      _letPast = null;
      return false;
    }
    final index = _trail.lastIndexWhere((each) => each.id == id);
    if (index < 0) return false;
    final here = (id: _id, at: _at, key: _key);
    final Future<bool> Function() ask;
    if (_guard(() => readHeld(_refuses)) == true) {
      ask = popRoute;
    } else {
      if (index != _trail.length - 1) return false;
      final undone = _guard(() => _undone(_trail[index].at));
      if (undone == null) return false;
      ask = () => _undo(undone, here.at);
    }
    final owed = (to: _trail[index], steps: _trail.length - index);
    _wait(here);
    stepHistory(_information, owed.steps, _key);
    unawaited(
      ask().then((taken) {
        if (taken || _disposed) return;
        _owed = owed;
        _goOn();
      }),
    );
    return true;
  }

  /// Does the Back nobody took, once the step back to here is answered.
  void _goOn() {
    final owed = _owed;
    if (owed == null || _expected != null) return;
    _owed = null;
    _letPast = owed.to.id;
    stepHistory(_information, -owed.steps, owed.to.key);
  }

  bool _refuses() {
    final top = topRoute(navigatorKey.currentState)?.popDisposition;
    return top == RoutePopDisposition.doNotPop ||
        top == RoutePopDisposition.bubble && (_refusesUnder?.call() ?? false);
  }

  /// What a Back to [to] undoes: what is innermost in front, where it was opened
  /// with no entry of its own and was not there at [to] either.
  _Undone? _undone(Uri to) {
    BackStep? step;
    for (final each in _steps) {
      if (each.route != null &&
          inFront(each.route) &&
          (step == null || each.depth > step.depth)) {
        step = each;
      }
    }
    final Route<Object?>? route = step?.route ?? _over() ?? _overUnder?.call();
    final navigator = route?.navigator;
    if (route == null || navigator == null) return null;
    final seen = _seen[step ?? route];
    // Not yet judged, it has one where another entry is shown than it opened at.
    final entered =
        step?.hasEntry ?? (seen != null && (seen.entered ?? _id != seen.entry));
    if (entered || (seen?.at.contains(to) ?? false)) return null;
    return (
      navigator: navigator,
      before: seen?.before,
      gone: step == null ? () => !route.isActive : () => step!.route == null,
    );
  }

  /// Asks [what] to go, and, where its address took the place of the one before,
  /// has the address be that one again. [pressed] is the address shown at the
  /// press. Answers whether anybody was asked.
  Future<bool> _undo(_Undone what, Uri pressed) async {
    final before = what.before;
    // Gone to by the app's own answer, it takes the entry's place too.
    _returnsTo = before;
    if (!await what.navigator.maybePop()) {
      _returnsTo = null;
      return false;
    }
    if (before == null) return true;
    // Until the app has closed it and said what it then shows.
    await WidgetsBinding.instance.endOfFrame;
    if (_disposed) return true;
    if (!what.gone()) {
      _returnsTo = null;
      return true;
    }
    // The app has gone somewhere itself: that stands.
    final shown = _guard(_shown);
    if (shown == null || !_same(_written(shown), pressed)) return true;
    _guard(() => _restore(before));
    final restored = _guard(_shown);
    // In the place of the entry, whatever a change of the app's own would do.
    if (restored != null && !_same(_written(restored), _at)) _settling = true;
    return true;
  }

  /// [thing] opened over a screen: whether it got an entry of its own is known
  /// once the frame is drawn and the history is written.
  void _began(Object thing) {
    final over = _coming ? null : (at: _drawnAt, entry: _drawnId);
    final seen = _seen[thing] = _Seen(over?.entry);
    WidgetsBinding.instance
      ..addPostFrameCallback((_) {
        if (_disposed) return;
        final shown = _guard(_shown);
        final at = shown == null ? null : _written(shown);
        seen.at.add(at ?? _at);
        if (over == null || at == null) {
          seen.entered = true;
          return;
        }
        if (!_same(at, over.at)) seen.before = over.at;
        if (_same(at, _at)) seen.entered = _id != over.entry;
      })
      ..ensureVisualUpdate();
  }

  /// Ends [_coming] after a frame in which what is shown is known.
  void _awaitShown() {
    WidgetsBinding.instance
      ..addPostFrameCallback((_) {
        if (!_disposed && _guard(_shown) != null) _coming = false;
      })
      ..ensureVisualUpdate();
  }

  /// Drops what is remembered of where each dialog and step open now was shown:
  /// it belongs to no address, and the next one come to closes it. Call it at a
  /// sign-out, or as another account is taken up; the app closes its own
  /// dialogs.
  void forget() {
    _returnsTo = null;
    for (final Object thing in [..._routes.open, ..._steps]) {
      _seen[thing]
        ?..at.clear()
        ..before = null;
    }
    for (final at in _left?.open.values ?? const <Set<Uri>>[]) {
      at.clear();
    }
  }

  /// What is open is now shown at [at] too.
  void _shownAt(Uri at) {
    for (final Object thing in [..._routes.open, ..._steps]) {
      _seen[thing]?.at.add(at);
    }
  }

  /// Shows an address come to: the entry of [id] where it is one of ours, come
  /// to forwards over [under] with the pages [beneath] its own, or [added] over
  /// the one shown.
  void _take(
    Uri uri, {
    String? id,
    List<_Under>? under,
    List<_Beneath>? beneath,
    bool added = false,
  }) {
    _settling = true;
    _returnsTo = null;
    // What is open over a screen that is left goes with it.
    final open = {
      for (final route in _routes.open)
        if (!route.isFirst) route: {...?_seen[route]?.at},
    };
    if (open.isNotEmpty && _left == null) {
      if (_guard(_shown) case final was?) _left = (open: open, was: was);
    }
    _coming = true;
    if (_isText(uri)) {
      _guard(
        () => _come(uri, id: id, under: under, beneath: beneath, added: added),
      );
    }
    // After what showing it left for after the frame.
    _awaitShown();
    _later();
    _closeLeft();
  }

  /// Closes what was open over a screen that is left, once what is shown is
  /// known.
  void _closeLeft() {
    final left = _left;
    if (left == null) return;
    final now = _guard(_shown);
    if (now == null) return;
    _left = null;
    if (_samePath(_written(left.was), _written(now))) return;
    // After the frame, so that an app that closes its own has done it.
    WidgetsBinding.instance
      ..addPostFrameCallback((_) => unawaited(_close(left.open, now)))
      ..ensureVisualUpdate();
  }

  /// The dialog, sheet or page on top of the home in [navigatorKey]'s navigator.
  Route<Object?>? _over() {
    final top = topRoute(navigatorKey.currentState);
    return top == null || top.isFirst ? null : top;
  }

  /// Closes those of [open] that are on top, as far as each lets itself, down
  /// to one that was shown at [now]: it belongs to what is shown.
  Future<void> _close(Map<Route<Object?>, Set<Uri>> open, Uri now) async {
    var route = _over();
    while (!_disposed &&
        route != null &&
        (open[route]?.every((at) => !_samePath(at, _written(now))) ?? false)) {
      // Kept by a step back alone, it goes whole.
      if (route.popDisposition == RoutePopDisposition.doNotPop &&
          !holdsBack(route)) {
        navigatorKey.currentState?.pop();
      } else {
        await navigatorKey.currentState?.maybePop();
      }
      if (route.isActive) return;
      route = _over();
    }
  }

  /// What the entry's [state] holds; null where it holds nothing of ours, or
  /// something of another form.
  _Entry? _entryIn(Object? state) {
    if (state case {
      'id': final String id,
      'under': final List<Object?> under,
    }) {
      final entries = <_Under>[
        for (final each in under)
          if (each case [final String id, final String at, final String? key])
            (id: id, at: Uri.tryParse(at) ?? Uri(path: '/'), key: key),
      ];
      List<_Beneath>? beneath;
      if (state['pages'] case final List<Object?> pages) {
        final read = <_Beneath>[
          for (final each in pages)
            if (each case [final String at, final String? id])
              if (Uri.tryParse(at) case final uri?) (at: uri, id: id),
        ];
        if (read.length == pages.length) beneath = read;
      }
      return (
        id: id,
        // Short of one, the steps to the others cannot be counted.
        under: entries.length == under.length ? entries : const [],
        pass: state['pass'] == true,
        full: state['full'] == true,
        beneath: beneath,
      );
    }
    return null;
  }

  void _report({required bool replace}) {
    _length = null;
    _writing = true;
    _information.routerReportsNewRouteInformation(
      RouteInformation(
        uri: _at,
        state: {
          'id': _id,
          'under': [
            for (final each in _trail) [each.id, '${each.at}', each.key],
          ],
          if (_byPass) 'pass': true,
          if (_full) 'full': true,
          if (_beneath case final beneath?)
            'pages': [
              for (final page in beneath) ['${page.at}', page.id],
            ],
        },
      ),
      type: replace
          ? RouteInformationReportingType.neglect
          : RouteInformationReportingType.navigate,
    );
    unawaited(
      writtenHistoryLength(_information).then((length) {
        if (_disposed) return;
        _writing = false;
        _length = _counted(length);
        _key = historyKeys(_information)?.lastOrNull;
        if (_skipped) {
          _skipped = false;
          _later();
        }
      }),
    );
  }

  int _counted(int length) {
    _full = _full || length >= _most;
    return length;
  }

  /// Once, after whatever is changing has changed.
  void _later() {
    if (_scheduled || _disposed) return;
    _scheduled = true;
    scheduleMicrotask(_follow);
  }

  void _follow() {
    _scheduled = false;
    if (_disposed) return;
    if (_coming && !_opening) _awaitShown();
    _closeLeft();
    if (_opening || _expected != null) return;
    if (_writing) {
      _skipped = true;
      return;
    }
    if (!_follows) {
      _settled?.call();
      return;
    }
    _guard(_write);
  }

  void _write() {
    final target = _target(_id, _at);
    if (target == null) return;
    final to = _written(target.at);
    final keys = historyKeys(_information);
    final ours = _entryIn(historyState(_information))?.id == _id;
    // Without the Navigation API a trail is believed only while the history has
    // never been full and no other script is seen to have added to it.
    final length = _counted(historyLength(_information));
    final trusted = keys != null || !_full && (ours || length == _length);
    // Never back for a page just pushed, nor for the one this entry shows.
    // Steps counted start at the entry shown, so it has to be ours.
    if (trusted &&
        (keys != null || ours) &&
        !target.pushed &&
        !_settling &&
        !(target.page && target.id == _id)) {
      if (_underShowing(target, to, keys) case (final entry, final steps)) {
        _returnsTo = null;
        _wait(entry);
        stepHistory(_information, -steps, entry.key);
        return;
      }
    }
    if (!target.pushed && _same(to, _at)) {
      _settling = false;
      // The pages under it can change with no change to its address.
      if (ours && !listEquals(target.beneath, _beneath)) {
        _beneath = target.beneath;
        _report(replace: true);
      }
    } else {
      final returns = _returnsTo;
      _returnsTo = null;
      final kind = target.pushed
          ? AddressStep.enter
          : _settling || returns != null && _same(to, returns)
          ? AddressStep.replace
          : target.step ?? _kind(to);
      final push =
          kind == AddressStep.enter ||
          kind == AddressStep.pass && _fresh == null;
      final from = (id: _id, at: _at, key: _key);
      if (push) {
        _trail = trusted ? _onto(_trail, from) : const [];
        _id = _newId();
      } else if (!ours) {
        // Another's entry, or ours with its state taken: an id of its own.
        if (keys == null) {
          _trail = const [];
        } else if (keys.last != _key) {
          _trail = _onto(_trail, from);
        }
        _id = _newId();
      }
      if (kind != AddressStep.replace) {
        _byPass = kind == AddressStep.pass;
        _stopPassing();
        if (_byPass) _fresh = Timer(_passingFor, () => _fresh = null);
      }
      _settling = false;
      _at = to;
      _beneath = target.beneath;
      _shownAt(to);
      _report(replace: !push);
    }
    if (target.wrote(_id)) _later();
  }

  AddressStep _kind(Uri to) =>
      _step?.call(_at, to) ??
      (_samePath(_at, to)
          ? AddressStep.replace
          : _above(to, _at)
          ? AddressStep.back
          : AddressStep.enter);

  /// The nearest entry under that shows what [target] is, and the steps to it:
  /// by the page's id, else by the address.
  (_Under, int)? _underShowing(_Target target, Uri to, List<String>? keys) {
    (_Under, int)? nearest(bool Function(_Under entry, int steps) shows) {
      for (var index = _trail.length - 1; index >= 0; index--) {
        final entry = _trail[index];
        // With the Navigation API only what is still there counts.
        final at = keys?.lastIndexOf(entry.key ?? '');
        final steps = at == null
            ? _trail.length - index
            : at < 0
            ? 0
            : keys!.length - 1 - at;
        if (steps > 0 && shows(entry, steps)) return (entry, steps);
      }
      return null;
    }

    if (target.id != null) {
      final page = nearest((entry, _) => entry.id == target.id);
      if (page != null) return page;
    }
    if (_same(to, _at)) return null;
    return nearest(
      (entry, steps) =>
          _same(to, entry.at) &&
          (target.page || _returns(to, directly: steps == 1)),
    );
  }

  /// Whether a change to [to], which an entry under shows, goes back to it.
  bool _returns(Uri to, {required bool directly}) {
    final kind = _kind(to);
    // What takes the entry's place goes back no further than the one under.
    if (!directly && kind == AddressStep.replace) return false;
    // An entry made by passing that was shown for long is a step of its own
    // against the next passed one.
    return !_byPass || _fresh != null || kind != AddressStep.pass;
  }

  void _wait(_Under entry) {
    _expected = entry;
    _stopPassing();
    _answer = Timer(_answerWait, () {
      // It never answered: what lies under is not known, and the entry the
      // browser is at takes what is shown.
      final here = _entryIn(historyState(_information));
      _id = here?.id ?? _newId();
      _beneath = here?.beneath;
      _at = _written(_information.value.uri);
      _expected = null;
      _trail = const [];
      _settling = true;
      _later();
    });
  }

  void _stopWaiting() {
    _answer?.cancel();
    _answer = null;
    _expected = null;
  }

  void _stopPassing() {
    _fresh?.cancel();
    _fresh = null;
  }

  @override
  Widget build(BuildContext context) => BackScope(
    watch: _watch,
    child: _BackKeys(
      onKey: _backKey,
      child: Builder(
        // The system is told of a Back that only what is under the home has.
        builder: (context) => NotificationListener<NavigationNotification>(
          onNotification: (notification) {
            if (notification.canHandlePop || !(_canPopUnder?.call() ?? false)) {
              return false;
            }
            const NavigationNotification(canHandlePop: true).dispatch(context);
            return true;
          },
          child: Navigator(
            key: navigatorKey,
            pages: [_HomePage(Builder(builder: _home))],
            onDidRemovePage: (_) {},
            observers: [_routes],
          ),
        ),
      ),
    ),
  );

  /// A browser's Back keys, where nothing with the focus took one. Where the
  /// app has something to go back to, the key is taken, which cancels the
  /// browser's own Back: one press is one step.
  KeyEventResult _backKey(KeyEvent event, int view) {
    final key = event.logicalKey;
    if (!(kIsWeb || _follows) ||
        event is! KeyDownEvent ||
        key != LogicalKeyboardKey.goBack &&
            key != LogicalKeyboardKey.browserBack ||
        androidBackKey(key) ||
        modifierHeld) {
      return KeyEventResult.ignored;
    }
    // A window of the app's own has pages of its own.
    final focus = FocusManager.instance.primaryFocus?.context;
    if (focus != null && focus.mounted && View.maybeOf(focus)?.viewId != view) {
      return KeyEventResult.ignored;
    }
    final menu = openMenus.reversed
        .where((each) => !each.yields && inFront(each.route))
        .firstOrNull;
    if (menu == null &&
        !_hasBack(navigatorKey.currentState) &&
        !(_canPopUnder?.call() ?? false)) {
      return KeyEventResult.ignored;
    }
    spendKey(event.physicalKey);
    if (menu != null) {
      menu.close();
    } else {
      unawaited(popRoute());
    }
    return KeyEventResult.handled;
  }

  @override
  Future<bool> popRoute() async =>
      await super.popRoute() || (await _popUnder?.call() ?? false);

  @override
  void dispose() {
    _disposed = true;
    _changes.removeListener(_later);
    _stopWaiting();
    _stopPassing();
    _information.dispose();
    super.dispose();
  }
}

/// Whether [navigator] has a use for a Back: a page or a dialog over another,
/// or one that asks before it goes.
bool _hasBack(NavigatorState? navigator) {
  final top = topRoute(navigator);
  return top != null && top.popDisposition != RoutePopDisposition.bubble;
}

/// [trail] with [entry] over it, the newest [_most] of them.
List<_Under> _onto(List<_Under> trail, _Under entry) => [
  ...trail.skip(max(0, trail.length + 1 - _most)),
  entry,
];

/// The home, which no pop takes away: an app that closes its dialog after it
/// has been closed for it pops nothing.
class _HomePage extends Page<void> {
  const _HomePage(this.child);

  final Widget child;

  @override
  Route<void> createRoute(BuildContext context) => _HomeRoute(this);
}

class _HomeRoute extends PageRoute<void>
    with MaterialRouteTransitionMixin<void> {
  _HomeRoute(_HomePage page) : super(settings: page);

  @override
  Widget buildContent(BuildContext context) => (settings as _HomePage).child;

  @override
  bool get maintainState => true;

  // A drawer's or a sheet's own entry is still popped.
  @override
  // ignore: must_call_super
  bool didPop(void result) => willHandlePopInternally && super.didPop(result);
}

/// What is known of something open over a screen.
class _Seen {
  _Seen(this.entry);

  /// The entry shown as it opened; null for what came with an address come to.
  final String? entry;

  /// The addresses shown while it was open.
  final at = <Uri>{};

  /// Whether it got an entry of its own; null while that is not written.
  bool? entered;

  /// The address before it, where its own took that one's place or went over it.
  Uri? before;
}

/// What a browser's Back is to undo: asked in [navigator], then [gone] or not,
/// and the address to show again where it then is.
typedef _Undone = ({
  NavigatorState navigator,
  Uri? before,
  bool Function() gone,
});

/// Tells [address] of each step back that opens under it.
class _Watch implements BackWatch {
  _Watch(this.address);

  final ScreenAddress address;

  @override
  void opened(BackStep step) {
    address._steps.add(step);
    address._began(step);
  }

  @override
  void closed(BackStep step) => address._steps.remove(step);
}

/// The routes a navigator has.
class _Routes extends NavigatorObserver {
  _Routes(this.began);

  /// Told of each route that is not a page's.
  final void Function(Route<Object?> route) began;

  final open = <Route<Object?>>{};

  @override
  void didPush(Route<Object?> route, Route<Object?>? previousRoute) {
    open.add(route);
    if (route.settings is! Page) began(route);
  }

  @override
  void didPop(Route<Object?> route, Route<Object?>? previousRoute) =>
      open.remove(route);

  @override
  void didRemove(Route<Object?> route, Route<Object?>? previousRoute) =>
      open.remove(route);

  @override
  void didReplace({Route<Object?>? newRoute, Route<Object?>? oldRoute}) {
    open.remove(oldRoute);
    if (newRoute == null) return;
    open.add(newRoute);
    if (newRoute.settings is! Page) began(newRoute);
  }
}

/// What the app's own code throws is reported once and goes no further.
T? _guard<T>(T Function() call) {
  try {
    return call();
  } catch (error, stack) {
    FlutterError.reportError(
      FlutterErrorDetails(
        exception: error,
        stack: stack,
        library: 'caney',
        context: ErrorDescription('while following an address'),
      ),
    );
    return null;
  }
}

/// Whether [uri]'s parts can be read: [Uri.pathSegments] and the query's
/// parameters throw on an escape that is no text, as `%E9` alone.
bool _isText(Uri uri) {
  try {
    uri.pathSegments;
    uri.queryParametersAll;
    Uri.decodeComponent(uri.fragment);
    return true;
  } on ArgumentError {
    return false;
  } on FormatException {
    return false;
  }
}

/// Hears the keys that nothing with the focus took.
class _BackKeys extends StatefulWidget {
  const _BackKeys({required this.onKey, required this.child});

  final KeyEventResult Function(KeyEvent event, int view) onKey;
  final Widget child;

  @override
  State<_BackKeys> createState() => _BackKeysState();
}

class _BackKeysState extends State<_BackKeys> {
  FocusManager? _listening;
  late int _view;

  @override
  void initState() {
    super.initState();
    _listening = FocusManager.instance..addLateKeyEventHandler(_key);
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _view = View.of(context).viewId;
  }

  @override
  void dispose() {
    _listening?.removeLateKeyEventHandler(_key);
    super.dispose();
  }

  KeyEventResult _key(KeyEvent event) => widget.onKey(event, _view);

  @override
  Widget build(BuildContext context) => widget.child;
}

/// [uri] as it is written in the history: its path, query and fragment.
Uri _written(Uri uri) =>
    Uri.tryParse(
      '/${uri.path.replaceFirst(RegExp('^/+'), '')}'
      '${uri.hasQuery ? '?${uri.query}' : ''}'
      '${uri.hasFragment ? '#${uri.fragment}' : ''}',
    ) ??
    Uri(path: '/');

/// [part] unescaped; as it is where it is no text.
String _plain(String part, {bool query = false}) {
  try {
    return query ? Uri.decodeQueryComponent(part) : Uri.decodeComponent(part);
  } on ArgumentError {
    return part;
  } on FormatException {
    return part;
  }
}

/// Whether [a] and [b] have one path, however each is escaped.
bool _samePath(Uri a, Uri b) => listEquals(
  [for (final part in a.path.split('/')) _plain(part)],
  [for (final part in b.path.split('/')) _plain(part)],
);

/// Whether [a]'s path lies above [b]'s: `/` and `/films` do above `/films/7`.
bool _above(Uri a, Uri b) {
  List<String> parts(Uri uri) => [
    for (final part in uri.path.split('/'))
      if (part.isNotEmpty) _plain(part),
  ];
  final above = parts(a), under = parts(b);
  return above.length < under.length &&
      listEquals(above, under.sublist(0, above.length));
}

/// Whether [a] and [b] are one address: a browser escapes some characters that
/// [Uri] leaves as they are.
bool _same(Uri a, Uri b) {
  String query(Uri uri) => jsonEncode([
    for (final pair in uri.query.split('&'))
      [for (final part in pair.split('=')) _plain(part, query: true)],
  ]);
  return _samePath(a, b) &&
      query(a) == query(b) &&
      _plain(a.fragment) == _plain(b.fragment);
}

final class _AsItComes extends RouteInformationParser<RouteInformation> {
  const _AsItComes();

  @override
  Future<RouteInformation> parseRouteInformation(
    RouteInformation routeInformation,
  ) => SynchronousFuture(routeInformation);
}
