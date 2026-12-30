part of 'screen_address.dart';

/// One page of a [PageStack].
class StackPage<T> {
  StackPage._(this._stack, this._page, [this._held]);

  final PageStack<T> _stack;
  T _page;
  Object? _held;
  LocalKey _key = UniqueKey();
  final Completer<void> _closed = Completer();

  /// The id of the history entry that shows it, null where none does.
  String? _entry;

  /// Pushed, and not yet in the history.
  bool _new = false;

  /// What the page shows; [PageStack.replace] changes it.
  T get page => _page;

  /// What the app has of it in memory, which no address carries; null once the
  /// page has left. Setting it tells the stack's listeners, so not while
  /// building.
  Object? get held => _held;

  set held(Object? value) {
    if (_closed.isCompleted || identical(value, _held)) return;
    _held = value;
    _stack._tell();
  }

  /// The key of its `Page`, or of the widget that draws it with no `Navigator`.
  LocalKey get key => _key;

  /// Completes when the page leaves the stack.
  Future<void> get closed => _closed.future;

  void _close() {
    _held = null;
    if (!_closed.isCompleted) _closed.complete();
  }
}

/// Pages one over the other, each with an address.
///
/// Give [config] to `MaterialApp.router`, draw [pages] in a `Navigator` whose
/// `onDidRemovePage` calls [removed], and dispose this with the app.
class PageStack<T> extends ChangeNotifier {
  /// [foot] is the page at the start. [address] is a page's address and [read]
  /// the page an address names, null for none. [under] is the pages under one
  /// that was opened by its address alone, the first first: an empty list says
  /// that it is a foot itself. Without [under] it is [foot] for every page of
  /// another path than the foot's.
  PageStack({
    required T foot,
    required this.address,
    required this.read,
    this._under,
  }) : _foot = foot {
    _pages = [StackPage._(this, foot)];
  }

  /// A page's address. What a person may not share has no place in it.
  final Uri Function(T page) address;

  /// The page an address names; null leaves the stack as it is, and the address
  /// of the page shown is written back.
  final T? Function(Uri address) read;

  final T _foot;
  final List<T> Function(T page)? _under;
  late List<StackPage<T>> _pages;
  ScreenAddress? _screen;

  /// The pages, the foot first.
  List<StackPage<T>> get pages => List.unmodifiable(_pages);

  /// The page shown.
  StackPage<T> get top => _pages.last;

  /// Puts [page] over the one shown, with a history entry of its own; [held] is
  /// what the app has of it in memory. Completes when the page leaves.
  Future<void> push(T page, {Object? held}) {
    final entry = StackPage._(this, page, held).._new = true;
    _set([..._pages, entry]);
    notifyListeners();
    return entry.closed;
  }

  /// Shows [page] in place of every page, with a history entry of its own.
  void showFoot(T page) {
    if (_pages.length == 1 && _isAt(top, _written(address(page)))) {
      replace(page);
      return;
    }
    _set([StackPage._(this, page).._new = true]);
    notifyListeners();
  }

  /// What a page shows changed (a filter, a text): the one shown, or [of]. Its
  /// address follows in the entry shown, with no entry of its own.
  void replace(T page, {StackPage<T>? of}) {
    final entry = of ?? top;
    if (!_pages.contains(entry)) return;
    entry._page = page;
    notifyListeners();
  }

  /// Takes off the page of [key] and those over it, as a back in the app: for
  /// `Navigator.onDidRemovePage`. The foot stays: a `Navigator` that popped it
  /// is given it again, under a new key.
  void removed(LocalKey key) {
    final at = _pages.indexWhere((entry) => entry.key == key);
    if (at < 0) return;
    if (at == 0) {
      _pages.first._key = UniqueKey();
    } else {
      _set(_pages.sublist(0, at));
    }
    notifyListeners();
  }

  /// Drops what every page holds. The pages get new keys, so they are built
  /// again and read what they show again.
  void forget() {
    for (final entry in _pages) {
      entry
        .._held = null
        .._key = UniqueKey();
    }
    notifyListeners();
  }

  /// A [ScreenAddress] over this stack, for `MaterialApp.router`. [home] is
  /// drawn at every address and built again as the stack or [also] tells.
  /// [information] and [follows] are the [ScreenAddress]'s. Called once.
  RouterConfig<RouteInformation> config({
    required WidgetBuilder home,
    Listenable? also,
    PlatformRouteInformationProvider? information,
    bool? follows,
  }) {
    if (_screen != null) throw StateError('PageStack.config is called once');
    final changes = also == null ? this : Listenable.merge([this, also]);
    final screen = _screen = ScreenAddress(
      information: information,
      follows: follows,
      changes: changes,
      shown: () => address(top.page),
      // In its place, [_come].
      show: (_) {},
      home: (context) => ListenableBuilder(
        listenable: changes,
        builder: (context, _) =>
            _TellsBack(more: _canBack, child: home(context)),
      ),
    );
    BuildContext? under() => screen.navigatorKey.currentContext;
    screen
      .._target = _target
      .._come = _come
      .._openNow = _open
      .._opened = notifyListeners
      .._settled = _noneNew
      .._popUnder = (() => _back(under()))
      .._canPopUnder = (() => _canBack(under()))
      .._refusesUnder = () =>
          _top(_drawn(under()).navigator)?.popDisposition ==
          RoutePopDisposition.doNotPop;
    return screen.config;
  }

  bool _isAt(StackPage<T> entry, Uri at) =>
      _same(_written(address(entry.page)), at);

  void _set(List<StackPage<T>> pages) {
    for (final entry in _pages) {
      if (!pages.contains(entry)) entry._close();
    }
    _pages = pages;
  }

  /// What the entry [shown], whose address is [at], is to be followed by: every
  /// page pushed has an entry of its own over that of the page under it.
  _Target _target(String shown, Uri at) {
    final first = _pages.indexWhere((entry) => entry._new);
    var page = first < 0 ? top : _pages[first];
    var pushed = false;
    if (first > 0) {
      final under = _pages[first - 1];
      pushed = under._entry == shown && _isAt(under, at);
      if (!pushed) page = under;
    }
    return (
      at: address(page.page),
      page: true,
      id: page._entry,
      // A new foot is entered, or gone back to where it lies under.
      step: first == 0 ? AddressStep.enter : AddressStep.replace,
      pushed: pushed,
      wrote: (entry) => _wrote(page, entry),
    );
  }

  /// The history's [entry] shows [page].
  bool _wrote(StackPage<T> page, String entry) {
    for (final each in _pages) {
      if (each._entry == entry) each._entry = null;
    }
    page
      .._entry = entry
      .._new = false;
    return _pages.any((each) => each._new);
  }

  void _noneNew() {
    for (final entry in _pages) {
      entry._new = false;
    }
  }

  void _tell() => notifyListeners();

  /// The address the app was opened at, taken without telling: the router is
  /// being built. The pages under it are those [_under] gives.
  void _open(Uri uri) {
    final page = read(uri);
    if (page == null) return;
    final at = _written(address(page));
    if (_pages.any((entry) => _isAt(entry, at))) return;
    _set([
      for (final each in _pagesUnder(page)) StackPage._(this, each),
      StackPage._(this, page),
    ]);
  }

  /// An address come to, in the history's entry of [id] if it is one of ours,
  /// forwards over the entries [under], or [added] over the one shown. The page
  /// of that entry, or of that address, has what is over it taken off; another
  /// is put on. One gone back to takes the place of what is not under it.
  void _come(Uri uri, {String? id, List<_Under>? under, required bool added}) {
    _noneNew();
    final page = read(uri);
    if (page == null) return;
    final at = _written(address(page));
    var index = id == null
        ? -1
        : _pages.indexWhere((each) => each._entry == id);
    // Forward leads on to a page of its own, though one like it is under.
    if (index < 0 && under == null) {
      index = _pages.lastIndexWhere((each) => _isAt(each, at));
    }
    final below = index < 0 ? _pagesUnder(page) : <T>[];
    // The highest page that the entry come to lies over.
    final over = under == null
        ? -1
        : _pages.lastIndexWhere(
            (each) => under.any(
              (entry) => entry.id == each._entry || _isAt(each, entry.at),
            ),
          );
    if (index >= 0) {
      _set(_pages.sublist(0, index + 1));
    } else if (below.isEmpty) {
      _set([StackPage._(this, page)]);
    } else if (added || over >= 0) {
      _set([
        ...added ? _pages : _pages.take(over + 1),
        StackPage._(this, page),
      ]);
    } else {
      // Gone back to: what is not under it goes.
      var kept = 0;
      while (kept < below.length &&
          kept < _pages.length &&
          _isAt(_pages[kept], _written(address(below[kept])))) {
        kept++;
      }
      _set([
        ..._pages.take(kept),
        for (final each in [...below.skip(kept), page]) StackPage._(this, each),
      ]);
    }
    notifyListeners();
  }

  List<T> _pagesUnder(T page) {
    final under = _under;
    if (under != null) return under(page);
    return _samePath(_written(address(page)), _written(address(_foot)))
        ? const []
        : [_foot];
  }

  /// Where the page shown is drawn under [context]: the navigator that holds
  /// it, or, with none, whether a widget of its key does.
  ({NavigatorState? navigator, bool keyed}) _drawn(BuildContext? context) {
    NavigatorState? found;
    var keyed = false;
    final shown = top.key;
    void visit(Element element) {
      if (found != null || keyed) return;
      if (element case StatefulElement(state: final NavigatorState navigator)
          when navigator.widget.pages.any((page) => page.key == shown)) {
        found = navigator;
      } else if (element.widget.key == shown) {
        keyed = true;
      } else {
        element.visitChildren(visit);
      }
    }

    context?.visitChildElements(visit);
    return (navigator: found, keyed: keyed);
  }

  /// Whether [_back] would do something.
  bool _canBack(BuildContext? context) {
    final (:navigator, :keyed) = _drawn(context);
    return navigator == null ? keyed && _pages.length > 1 : _hasBack(navigator);
  }

  /// The system's Back where the navigator of [ScreenAddress] has nothing to
  /// close: the navigator under it that holds the page shown is asked, so that
  /// a dialog there and the page's `PopScope` have their say. A page that is
  /// not drawn is not taken off.
  Future<bool> _back(BuildContext? context) async {
    final (:navigator, :keyed) = _drawn(context);
    if (navigator != null) return navigator.maybePop();
    if (!keyed || _pages.length < 2) return false;
    removed(top.key);
    return true;
  }

  /// Every page leaves: each [StackPage.closed] completes and drops what it holds.
  @override
  void dispose() {
    for (final entry in _pages) {
      entry._close();
    }
    _screen?.dispose();
    super.dispose();
  }
}

/// Tells the system as there comes to be, or stops being, a page to go back to:
/// no `Navigator` under the home need say it.
class _TellsBack extends StatefulWidget {
  const _TellsBack({required this.more, required this.child});

  final bool Function(BuildContext context) more;
  final Widget child;

  @override
  State<_TellsBack> createState() => _TellsBackState();
}

class _TellsBackState extends State<_TellsBack> {
  bool _told = false;

  @override
  void initState() {
    super.initState();
    _tell();
  }

  @override
  void didUpdateWidget(_TellsBack old) {
    super.didUpdateWidget(old);
    _tell();
  }

  // After the frame, when what is below is built and says its own.
  void _tell() => WidgetsBinding.instance.addPostFrameCallback((_) {
    if (!mounted) return;
    final more = widget.more(context);
    if (more == _told) return;
    _told = more;
    NavigationNotification(canHandlePop: more).dispatch(context);
  });

  @override
  Widget build(BuildContext context) => widget.child;
}
