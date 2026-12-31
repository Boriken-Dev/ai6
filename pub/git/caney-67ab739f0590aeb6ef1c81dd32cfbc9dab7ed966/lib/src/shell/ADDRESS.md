# An address that follows the screen, and a stack of pages over it

`package:caney/shell.dart` (also in `caney.dart`). For an app where a page's address (a browser's, or a link the system hands over) says what
the screen shows. `ShellRoutes` (`AGENTS.md` beside this file) is for a shell whose address is a section and an item, each change an entry of
its own. These two are for the rest: `ScreenAddress` for an app that keeps what it shows itself, `PageStack` for pages one over the other.
Either gives a config for `MaterialApp.router`; how the app itself starts is in the root [AGENTS.md](../../../AGENTS.md), "Start".

## `ScreenAddress`

```dart
enum AddressStep {
  enter,     // a new entry of the history
  replace,   // the entry shown takes the new address
  pass,      // an entry of its own that the next pass takes the place of, unless it was shown for `passing`
  back,      // the nearest entry under that shows the address is gone back to; with none, the entry shown takes it
}

class ScreenAddress extends RouterDelegate<RouteInformation>
    with ChangeNotifier, PopNavigatorRouterDelegateMixin<RouteInformation> {
  ScreenAddress({
    required WidgetBuilder home,          // drawn at every address, under a Navigator its dialogs open in
    required Listenable changes,          // tells that what is shown may have changed
    required Uri? Function() shown,       // the address of what is shown; null while not known, and nothing is written then
    required void Function(Uri address) show,   // an address opened, typed, or come to by back and forward
    AddressStep Function(Uri from, Uri to)? step,   // null: another path enters, one above it (`/` of `/films/7`) is `back`, another query or fragment replaces
    Duration passing = const Duration(seconds: 5),
    PlatformRouteInformationProvider? information,  // null: pageRouteInformationProvider()
    bool? follows,                        // whether the address is written; null: in a browser
  });
  late final RouterConfig<RouteInformation> config;   // for MaterialApp.router
  final GlobalKey<NavigatorState> navigatorKey;       // the Navigator `home` is drawn under
  Future<bool> popRoute();                            // a Back: a dialog, BackHandler or PopScope has it; false: nothing to do
  void forget();                                      // drops what is remembered of where the dialogs and steps open now were shown
  void dispose();                                     // dispose it with the app; `changes` stays the app's
}
```

```dart
class Watching extends ChangeNotifier {
  String? channel;   // null: the list
  void watch(String? id) {
    channel = id;
    notifyListeners();
  }
}

final watching = Watching();
final address = ScreenAddress(
  home: (context) => ListenableBuilder(
    listenable: watching,
    builder: (context, _) => switch (watching.channel) {
      null => ChannelList(onOpen: watching.watch),
      // The channel's own Back goes to the list. The browser's goes where its history says: a watched channel has
      // an entry, said here for a screen that may come after its address.
      final id => BackHandler(
        hasEntry: true,
        onBack: () => watching.watch(null),
        child: ChannelScreen(id),
      ),
    },
  ),
  changes: watching,
  shown: () => switch (watching.channel) {
    null => Uri(path: '/'),
    final id => Uri.parse('/channel/${Uri.encodeComponent(id)}'),
  },
  show: (uri) => watching.watch(switch (uri.pathSegments) {
    ['channel', final id] when id.isNotEmpty => id,
    _ => null,
  }),
  // The list is gone back to. Channels passed with an arrow leave one entry; one that was watched is a step of its own.
  step: (from, to) => to.path == '/' ? AddressStep.back : AddressStep.pass,
);
// MaterialApp.router(routerConfig: address.config)
```

### A screen's own Back: `BackHandler`

```dart
class BackHandler extends StatelessWidget {
  const BackHandler({super.key,
    required VoidCallback? onBack,   // null: nowhere to go back to
    bool? hasEntry,                  // whether the history has an entry of its own for this step; null: as seen
    required Widget child,
  });
}
```

- For "Back in the app goes there". Android's Back, a remote's, a browser's Back keys, Escape where it stands for Back (`EscapeLeaves`), an `AppBar`'s button and `popRoute` call `onBack`. The browser's Back goes where
  its history says, past it. It needs no `ScreenAddress`: any route will do. One above every route (around `MaterialApp`, or in its `builder`) takes nothing and says nothing.
- **One handler for each step.** One whose `onBack` closes a detail and, with the detail closed, goes to the list is one step to a browser, which goes past both.
- **`hasEntry`** decides what a browser's Back does: true, it goes by the history; false, it calls `onBack` and the address stays. Null: caney looks as the step appears. One that appears as an entry is written, or while
  `shown` is still null after an address come to (a reload, a typed address), has an entry; any other has none. **Content that comes after `shown` already gave its address cannot be told from a step with no
  address: say `hasEntry: true` there.** A `ListDetail` says it itself from when its detail is chosen, so one that turns into a page (a phone turned) keeps what it had.
- **A `PopScope` is for what must not be left** (unsaved changes), and **what is nearer to the content goes first.** One inside the handler, or beside it, has its say before it, and `onBack` is not called while it holds.
  One around it (the route's own, one around a `ShellFrame` or a `ListDetail`, a `ShellDialog`'s `dismissible`) has its say once `onBack` is null. A `PopScope` is told of every refused pop of its route, one a
  `BackHandler` takes too: look at your own condition there, not at `didPop` alone. A pop entry of your own kind, registered on the route, goes before the handler.
- Of several on one route the innermost goes, one a press. `Navigator.pop()` leaves all the same. One put away by `KeptAlive` takes nothing. While it takes, iOS's swipe from the edge is off, as with a `PopScope`.
- Under a `Navigator` of your own, Android's Back reaches a handler as it reaches a `PopScope` there: with a `NavigatorPopHandler` around the `Navigator`. The browser's Back finds it without.

### Rules

- **The screen is the truth.** After `changes` tells, `shown` is asked; an address other than the entry's is written, escaping aside. The order of a query's pairs counts.
- **`shown` answers null until what `show` was asked for is on the screen** (a list still loading). An address it gives meanwhile is written over the one asked for.
- **What `show` did with an address is written back into its entry**: one written another way, or that names nothing, ends as the app writes it.
- **Going back in the app goes back in the browser**: a change to the address that an entry under shows goes to the nearest one and adds nothing, so forward still leads on; after a reload too. `replace` goes back
  to the entry directly under alone, `back` however far. An entry `pass` made is not gone back from by the next passed one.
- **Return `back` for where a screen's own Back goes** (the list), as the default does for a path above the one shown: with `enter`, where no entry under shows the list, as on a screen opened by its address, one is
  added, and Back goes round the two for ever.
- **Nothing unknown is stepped over.** Under an entry the app did not write (another version's, a script's), nothing is known. In a browser without the Navigation API, once the history has held 50 entries the
  app goes back to none, and it takes more presses of Back to leave.
- **Two Backs at once, the browser's and the app's, count as two**, with the Navigation API too: one page above the start, that can leave the app.
- **The browser's Back asks a screen that refuses**: with a `PopScope` under `navigatorKey` (or a page's, in a `PageStack`) whose `canPop` is false, the step is taken back and what the app's Back would reach is asked.
  Not held: a step to another document, or onto an entry the app did not write.
- **What has no entry of its own is what the browser's Back undoes.** A dialog, sheet, menu, pushed route or `BackHandler`'s step that opened without an entry being made: one press closes it, or calls `onBack`, and
  the address stays. Where its address took the place of the one before (another query, a `pass`), the address goes back to that one: `show` is asked for it, and a `PageStack` replaces its page with what `read` gives.
  One that got an entry as it opened has it, and Back goes there; so does a press that goes several entries at once. A `ShellDialog` with no `dismissible` closes as any dialog; one with it is asked
  (`ShellDismissal.back`). A Back nobody takes goes by the history. Over the app's first entry a browser's Back leaves the app, a dialog open or not.
- **What the address cannot see** goes by the history: a drawer and a `Scaffold`'s `showBottomSheet` with no `BackHandler` around them, which are not routes, and a dialog in a `Navigator` of your own
  (`useRootNavigator: false`).
- **The opening address** is shown after the first frame, so that `show` may change anything, what is above the router too.
- **Off the web** (`follows` false) nothing is written. `show` is still handed the opening address and every link the system gives the app, which may have a scheme and a host: read its path and query. In a browser an address is a
  path: `item:3` typed after the hash is `/item:3`.
- **A dialog with an address** is the app's own: `shown` gives its address from the moment it opens, `show` opens and closes it (from `navigatorKey.currentContext`). Its `step` returns `back` for the address under it.
- **A dialog over the screen goes with it.** When an address come to changes the path, what was open over `home` at that moment is closed after the frame, once `shown` is not null; one a `PopScope` holds stays, and
  so does one that was shown at the new path before, with what is under it (`/settings` typed with `/settings/delivery` over it closes the upper one alone). `home`
  cannot be popped, but a `Navigator.pop()` that comes after caney closed the dialog takes what is then on top: an app that pops late pops its own (`Navigator.of(dialogContext).pop()` while `dialogContext.mounted`).
- **At a sign-out, or as another account is taken up**, call `forget()` (a `PageStack`'s does it too): what is remembered of where each open dialog was shown is dropped, so none stays for the next one at an
  address typed. The app closes its own dialogs there. The browser's history still has the addresses of before, and a `PageStack` its pages: the app checks who is signed in when `show` or `read` is called.
- **What `show`, `shown` or `step` throws** goes to `FlutterError.reportError`, and the address names nothing. An address with a part that is no text (`%E9` alone) never reaches `show`.
- **A browser's Back keys** (`GoBack`, `BrowserBack`: a television's remote) are the app's where it has something to go back to (a caney menu in front, a route over `home`, a `PopScope` or a `BackHandler` there), and the browser's where
  not. What has the focus takes them first. Android's own Back key is the system's as everywhere.
- On Android an app opened by a link gets the whole link, scheme and host too: read its path. The manifest declares the link in an
  `intent-filter` of `VIEW`; without it a release build opens at the first screen, while a debug build takes the address all the same.
- **The binding.** Without `information` it is made after `WidgetsFlutterBinding.ensureInitialized()`, else a `StateError` says so.
- A path strategy is set before it is made, as for `ShellRoutes` (`../windows/AGENTS.md`, "The web").

## `PageStack` and `StackPage`

```dart
class PageStack<T> extends ChangeNotifier {
  PageStack({
    required T foot,                       // the page at the start
    required Uri Function(T page) address, // a page's address; what a person may not share has no place in it
    required T? Function(Uri address) read,   // the page an address names; null: the stack stays, and its address is written back
    List<T> Function(T page)? under,       // under a page whose history entry does not say what is, the first first; [] says it is a foot itself.
                                           // null: [foot] under every page of another path than the foot's
    bool footInPlace = false,              // another foot has the key of the one before: no animation, the same State
  });
  List<StackPage<T>> get pages;            // the foot first
  StackPage<T> get top;                    // the page shown
  Future<void> push(T page, {Object? held});   // over the one shown, an entry of its own; completes when the page leaves
  void showFoot(T page);                   // in place of every page, an entry of its own
  void replace(T page, {StackPage<T>? of});    // what a page shows changed (a filter): no entry of its own
  void removed(LocalKey key);              // that page and those over it leave: for Navigator.onDidRemovePage; the foot stays, under a new key
  void forget();                           // every `held` is dropped and every page gets a new key; ScreenAddress.forget too
  RouterConfig<RouteInformation> config({  // a ScreenAddress over the stack, for MaterialApp.router; a second call throws
    required WidgetBuilder home,           // built again as the stack or `also` tells
    Listenable? also,
    PlatformRouteInformationProvider? information,
    bool? follows,
  });
  void dispose();                          // disposes its ScreenAddress too
}

class StackPage<T> {                       // made by the stack
  T get page;
  Object? held;                            // what the app has of it in memory; null once it has left
  LocalKey get key;                        // the key of its Page, or of the widget that draws it
  Future<void> get closed;                 // completes when it leaves the stack
}
```

```dart
sealed class Place {
  const Place();
}

class Films extends Place {
  const Films();
}

class Film extends Place {
  const Film(this.id);
  final String id;
}

final stack = PageStack<Place>(
  foot: const Films(),
  address: (page) => switch (page) {
    Films() => Uri(path: '/'),
    Film(:final id) => Uri.parse('/film/${Uri.encodeComponent(id)}'),
  },
  read: (uri) => switch (uri.pathSegments) {
    [] => const Films(),
    ['film', final id] when id.isNotEmpty => Film(id),
    _ => null,
  },
);
final config = stack.config(
  home: (context) => Navigator(
    pages: [
      for (final entry in stack.pages)
        MaterialPage<void>(
          key: entry.key,
          child: switch (entry.page) {
            Films() => FilmsPage(onOpen: (film) => stack.push(Film(film.id), held: film)),
            // `held` is null after a reload or a typed address: the page asks for what `id` names.
            Film(:final id) => FilmPage(id: id, known: entry.held as FilmTitle?),
          },
        ),
    ],
    onDidRemovePage: (page) => stack.removed(page.key!),
  ),
);
// MaterialApp.router(routerConfig: config)
```

### Rules

- What [`ScreenAddress`](#screenaddress) does with the history, the dialogs, the keys and the binding holds here, and `read` and `address` are its `show` and `shown`.
- **Every `push` has an entry of its own**: the same page twice, two in one turn, one before the first frame. `showFoot` makes one; `replace` and a page taken off make none.
- **A back in the app** (`removed`: the page's back button, a gesture, `Navigator.pop`) goes back in the browser to the entry that showed the page then on top, in one step when several leave; `showFoot`, to one that
  shows that foot. With none, the entry shown takes the address.
- **`push` never goes back.** `showFoot` with the address of the only page replaces it.
- **Sections that do not animate** (a shell with a rail) take `footInPlace: true`: another foot, by `showFoot` or an address come to, has the `StackPage.key` of the one before, so a `Navigator` keeps its page and
  what draws it keeps its State. A dialog or a menu open over it there stays too. Give each section a key of its own inside the page where it must start afresh. Do not key the page yourself: Back looks for it by `entry.key`.
- **An address come to.** The page its entry showed is found again, one changed by `replace` meanwhile too, and those over it are taken off. Forward opens a page over those that lie under its
  entry. A typed address whose page is in the stack takes off those over it; another is put on top where the browser is known to have added the entry, else it takes the place of what `under` does not give. A foot
  takes the place of the stack.
- **The stack comes back as it was.** Each history entry holds the addresses of the pages under its own. After a reload, or as an entry whose page has left is come to, those are under it again, so the app's Back
  and the browser's lead to the same place; one still in the stack stays as it is now. Where the entry does not say (a link from elsewhere, an address typed, an entry the app did not write), or `read` cannot read one of
  them, what `under` gives is under the page. What was `held` is not kept.
- **`held`** never reaches the history. Set it outside a build: it tells the listeners. `forget()` (a sign-out, another account) drops it all, and what `ScreenAddress.forget` drops, and each page is built again by its new key; `closed` does not complete.
  `dispose` is every page leaving: each `closed` completes and each `held` is dropped.
- **A system's Back** goes to the `Navigator` under `home` that holds the page shown: its dialogs and the page's `PopScope` or `BackHandler` have their say. An app with no such `Navigator` draws the page under its key
  (`KeyedSubtree(key: stack.top.key, child: ...)`), and Back takes it off. A page drawn in neither way, a sign-in shown in its place say, is not taken off.
- A `Navigator` of the app's own flies no `Hero` by itself: put it under a `HeroControllerScope(controller: MaterialApp.createMaterialHeroController(), child: ...)` that lasts as long as it does.

## In a test

`TestPageAddress` (`package:caney/testing.dart`) is a browser's history to run either over, on any system:

```dart
final history = TestPageAddress();                                    // or TestPageAddress('/channel/1'): opened there
final address = ScreenAddress(
  information: addressRouteInformationProvider(history),              // PageStack.config takes the same two
  follows: true,                                                      // written off the web too
  home: home, changes: watching, shown: shown, show: show, step: step,
);
addTearDown(address.dispose);
await tester.pumpWidget(MaterialApp.router(routerConfig: address.config));
await tester.pumpAndSettle();

watching.watch('1');
await tester.pumpAndSettle();
expect(history.routes, ['/', '>/channel/1']);                         // the one shown is marked
history.personBack();                                                 // the browser's Back
await tester.pumpAndSettle();
expect(watching.channel, isNull);
await address.popRoute();                                             // a system's Back, or a remote's
```

`navigation = true` gives it the Navigation API, and `holds = true` keeps the steps the app asks for until `answer()`.

What was tried in which browser: `tool/browser_test/MEASURED.md`, "Addresses that follow the screen".
