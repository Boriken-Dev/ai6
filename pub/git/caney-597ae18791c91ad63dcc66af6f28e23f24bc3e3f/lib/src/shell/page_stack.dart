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
  /// the page an address names, null for none. A history entry holds the
  /// addresses of the pages under its own, so the stack comes back as it was.
  /// [under] is the pages under one whose entry does not say, or says one [read]
  /// cannot read (a link from elsewhere), the first first: an empty list says
  /// that it is a foot itself. Without [under] it is [foot] for every page of
  /// another path than the foot's. With [footInPlace] a foot that takes the
  /// place of another has its [StackPage.key]: no animation between them, and
  /// what draws it keeps its State, as sections of a shell do.
  PageStack({
    required T foot,
    required this.address,
    required this.read,
    this._under,
    this.footInPlace = false,
  }) : _foot = foot {
    _pages = [StackPage._(this, foot)];
  }

  /// Whether another foot is shown in the `Page` of the one before.
  final bool footInPlace;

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
  /// again and read what they show again. What its address remembers of dialogs
  /// is dropped too ([ScreenAddress.forget]).
  void forget() {
    _screen?.forget();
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
      .._restore = ((address) {
        final page = read(address);
        if (page != null) replace(page);
      })
      .._settled = _noneNew
      .._overUnder = (() {
        final top = topRoute(_drawn(under()).navigator);
        return top == null || top.settings is Page ? null : top;
      })
      .._popUnder = (() => _back(under()))
      .._canPopUnder = (() => _canBack(under()))
      .._refusesUnder = () =>
          topRoute(_drawn(under()).navigator)?.popDisposition ==
          RoutePopDisposition.doNotPop;
    return screen.config;
  }

  bool _isAt(StackPage<T> entry, Uri at) =>
      _same(_written(address(entry.page)), at);

  void _set(List<StackPage<T>> pages) {
    for (final entry in _pages) {
      if (!pages.contains(entry)) entry._close();
    }
    if (footInPlace) pages.first._key = _pages.first._key;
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
      beneath: _beneathOf(page),
      // A new foot is entered, or gone back to where it lies under.
      step: first == 0 ? AddressStep.enter : AddressStep.replace,
      pushed: pushed,
      wrote: (entry) => _wrote(page, entry),
    );
  }

  /// What an entry that shows [page] says of the pages under it.
  List<_Beneath> _beneathOf(StackPage<T> page) {
    final under = _pages.sublist(0, _pages.indexOf(page));
    // No more than a history holds: the foot and the newest.
    if (under.length > _most) under.removeRange(1, under.length - _most + 1);
    return [
      for (final each in under)
        (at: _written(address(each.page)), id: each._entry),
    ];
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
  /// being built.
  void _open(Uri uri, List<_Beneath>? beneath) {
    final page = read(uri);
    if (page == null) return;
    final at = _written(address(page));
    if ((beneath?.isEmpty ?? true) && _pages.any((entry) => _isAt(entry, at))) {
      return;
    }
    _set([..._heldBy(beneath) ?? _givenUnder(page), StackPage._(this, page)]);
  }

  /// The pages an entry says are under its own; null where it says nothing, or
  /// one that [read] cannot tell.
  List<StackPage<T>>? _heldBy(List<_Beneath>? beneath) {
    if (beneath == null) return null;
    final pages = <StackPage<T>>[];
    for (final (:at, :id) in beneath) {
      final page = _isText(at) ? _guard(() => read(at)) : null;
      if (page == null) return null;
      pages.add(StackPage._(this, page).._entry = id);
    }
    return pages;
  }

  List<StackPage<T>> _givenUnder(T page) => [
    for (final each in _pagesUnder(page)) StackPage._(this, each),
  ];

  /// An address come to, in the history's entry of [id] if it is one of ours,
  /// forwards over the entries [under], or [added] over the one shown. The page
  /// of that entry, or of that address, has what is over it taken off. Another
  /// has under it the pages its entry says are [beneath]; where it says none, it
  /// is put on, and one gone back to takes the place of what is not under it.
  void _come(
    Uri uri, {
    String? id,
    List<_Under>? under,
    List<_Beneath>? beneath,
    required bool added,
  }) {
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
    if (index >= 0) {
      _set(_pages.sublist(0, index + 1));
    } else {
      final held = _heldBy(beneath);
      final below = held ?? _givenUnder(page);
      // The highest page that the entry come to lies over.
      final over = held != null || under == null
          ? -1
          : _pages.lastIndexWhere(
              (each) => under.any(
                (entry) => entry.id == each._entry || _isAt(each, entry.at),
              ),
            );
      if (below.isNotEmpty && held == null && (added || over >= 0)) {
        _set([
          ...added ? _pages : _pages.take(over + 1),
          StackPage._(this, page),
        ]);
      } else {
        // What is not under it goes. A page its entry showed stays, changed too.
        var kept = 0;
        while (kept < below.length &&
            kept < _pages.length &&
            (_isAt(_pages[kept], _written(address(below[kept].page))) ||
                below[kept]._entry != null &&
                    below[kept]._entry == _pages[kept]._entry)) {
          kept++;
        }
        _set([
          ..._pages.take(kept),
          ...below.skip(kept),
          StackPage._(this, page),
        ]);
      }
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
