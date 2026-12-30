// The app widget, its access gate and the demo chip.
part of '../main.dart';

// ignore_for_file: invalid_use_of_protected_member, invalid_use_of_visible_for_testing_member

/// The app: its pages are routes ([OoRoute]), read from and written to the web URL after the
/// `#` (`#/missions?state=failed`).
class OuterOfficeApp extends StatefulWidget {
  const OuterOfficeApp({
    required this.board,
    required this.desktopWindows,
    this.chatSettings = const ChatSettings(),
    this.places,
    super.key,
  });

  final MissionBoard board;
  final bool desktopWindows;

  /// Moneypenny's chat sizes and timing, `ai6.cfg`'s `[oo.chat]`.
  final ChatSettings chatSettings;

  /// The windows of last time, opened again once the person is signed in; null opens none.
  final WindowPlaces? places;

  @override
  State<OuterOfficeApp> createState() => _OuterOfficeAppState();
}

class _OuterOfficeAppState extends State<OuterOfficeApp>
    with WidgetsBindingObserver {
  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
  }

  /// Withdraws the notices before the app exits: Windows keeps a toast the app leaves, and
  /// nothing opens it then.
  @override
  Future<ui.AppExitResponse> didRequestAppExit() async {
    widget.board.closeNotices();
    return ui.AppExitResponse.exit;
  }

  // On the web these follow the page's visibility: a tab in the background is `hidden`, and a
  // window merely behind another stays `inactive`, still shown.
  @override
  void didChangeAppLifecycleState(AppLifecycleState state) =>
      widget.board.setVisible(switch (state) {
        AppLifecycleState.resumed || AppLifecycleState.inactive => true,
        _ => false,
      });

  late final OoRouterDelegate _router = OoRouterDelegate(
    shell: (context, router) => _AccessGate(
      board: widget.board,
      desktopWindows: widget.desktopWindows,
      chatSettings: widget.chatSettings,
      places: widget.places,
      router: router,
    ),
    pages: (context, pageId) =>
        widget.board.accessToken == null || widget.board.demo
        ? null
        : HerPagesPage(actions: widget.board, focus: pageId),
  );
  late final _location = makeRouteProvider();
  late final RouterConfig<OoRoute> _config = RouterConfig(
    routeInformationProvider: _location,
    routeInformationParser: OoRouteParser(onUnknown: _router.unknown),
    routerDelegate: _router,
    backButtonDispatcher: RootBackButtonDispatcher(),
  );

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _router.dispose();
    _location.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => OoMaterialApp(
    appearance: widget.board.looks,
    title: ooAppName,
    routerConfig: _config,
    around: (child) => StaySignedIn(board: widget.board, child: child),
  );
}

class _AccessGate extends StatefulWidget {
  const _AccessGate({
    required this.board,
    required this.desktopWindows,
    required this.chatSettings,
    required this.places,
    required this.router,
  });

  final MissionBoard board;
  final bool desktopWindows;
  final ChatSettings chatSettings;
  final WindowPlaces? places;
  final OoRouterDelegate router;

  @override
  State<_AccessGate> createState() => _AccessGateState();
}

class _AccessGateState extends State<_AccessGate> {
  MoneypennyChat? _chat;
  void Function()? _unwatch;
  StreamSubscription<AwayTarget>? _clicks;
  bool _signedIn = false;
  AppWindows? _windows;

  bool get _hasAccess =>
      widget.board.accessToken != null && !widget.board.accessRefused;

  @override
  void initState() {
    super.initState();
    _signedIn = _hasAccess;
    widget.board.addListener(_closeDialogsAtSignOut);
    widget.board.addListener(_tendRunWindows);
    _clicks = widget.board.away.targets.listen(_openTarget);
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    // The page and every window of the app: a notice is shown only while none is looked at.
    final windows = _windows = AppWindows.maybeOf(context);
    if (windows != null) widget.board.away.attach(windows.attended);
  }

  @override
  void dispose() {
    widget.board.removeListener(_closeDialogsAtSignOut);
    widget.board.removeListener(_tendRunWindows);
    unawaited(_clicks?.cancel());
    _drop();
    super.dispose();
  }

  /// A click on a notice: the list of requests, or the conversation, when the app still has it.
  void _openTarget(AwayTarget target) {
    if (!mounted) return;
    switch (target) {
      case ApprovalsTarget():
        widget.router.go(context, const OoRoute(OoPage.greenInk));
      case ConversationTarget(:final id):
        final chat = _chat;
        if (chat == null || chat.controller.conversationId != id) return;
        chat.talkTo(null);
        if (chat.layout == ChatLayout.collapsed) chat.open(focus: false);
    }
  }

  /// A dialog of the person who signed out, or whose access was refused, goes with it, and with it
  /// a secret it showed.
  void _closeDialogsAtSignOut() {
    final signedIn = _hasAccess;
    if (_signedIn && !signedIn) {
      widget.router.navigatorKey?.currentState?.popUntil(
        (route) => route.settings is Page,
      );
      widget.router.forgetHistory();
    }
    _signedIn = signedIn;
  }

  /// Keeps the names of the Runs' windows, and opens those of last time as soon as the Runs of the
  /// person who signed in are known: a window of a Run they may not read is forgotten.
  /// Moneypenny's comes back with her layout.
  void _tendRunWindows() {
    final windows = _windows;
    if (windows == null) return;
    final board = widget.board;
    nameRunWindows(windows, board);
    final places = widget.places;
    if (places == null ||
        !_hasAccess ||
        board.freshness(BoardSource.board) != OoFreshness.live) {
      return;
    }
    places.openAgain(
      windows,
      (last) => last.kind == runWindowKind
          ? RunWindowRequest.again(last.args, board)
          : null,
    );
  }

  /// The conversation with Moneypenny for the signed-in token: made once the profile says this
  /// gateway serves her, replaced when the token changes, gone at sign-out. The preview gets
  /// the scripted sample conversation, which reaches no network, and nothing else does.
  MoneypennyChat? _chatFor(MissionBoard board) {
    final token = board.demo ? 'demo' : board.accessToken;
    if (token == null ||
        !board.moneypennyServed ||
        !board.personalPreferencesReady) {
      _drop();
      return null;
    }
    if (_chat case final chat? when chat.controller.token == token) return chat;
    _drop();
    final chat = _chat = moneypennyChatFor(
      board,
      board.personalChatSettings ?? widget.chatSettings,
      openWindow: !OoPlatform.current.windows
          ? null
          : chatWindowOpener(
              app: (home) => boardThemedApp(
                board,
                title: chatWindowTitle,
                home: home,
                // Input in her window keeps the sign-in alive, as input in the page does.
                around: (child) =>
                    OoActivity(onActivity: board.markActive, child: child),
              ),
            ),
      windowOutlivesPage: widget.desktopWindows,
    );
    // Connected from sign-in, not from the first time the chat is shown, so the stored
    // conversation resumes and the socket outlives the page that is showing.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (identical(_chat, chat)) chat.controller.open();
    });
    if (!board.demo) _unwatch = watchAnswers(board.away, chat.controller);
    return chat;
  }

  /// Disposes the old conversation after this frame, once nothing shows it.
  void _drop() {
    final chat = _chat;
    if (chat == null) return;
    _chat = null;
    _unwatch?.call();
    _unwatch = null;
    WidgetsBinding.instance.addPostFrameCallback((_) => chat.dispose());
  }

  @override
  Widget build(BuildContext context) => AnimatedBuilder(
    animation: widget.board,
    builder: (context, _) {
      final board = widget.board;
      final chat = _chatFor(board);
      if (!board.demo && board.accessToken == null) {
        return board.resuming
            ? const Scaffold(body: Center(child: CircularProgressIndicator()))
            : SignInPage(board: board);
      }
      return MissionBoardPage(
        board: board,
        desktopWindows: widget.desktopWindows,
        chat: chat,
        route: widget.router.page,
        onRoute: (route) => widget.router.go(context, route),
        onFollow: (route) => widget.router.follow(context, route),
        openedByMoneypenny: widget.router.openedByMoneypenny,
        notice: widget.router.notice,
        onDismissNotice: widget.router.dismissNotice,
      );
    },
  );
}

/// The person's conversation with Moneypenny on [board]'s sign-in. The app remembers the
/// layout and the last conversation in the person's settings record; a pop-out is
/// given [conversation] instead and remembers nothing.
MoneypennyChat moneypennyChatFor(
  MissionBoard board,
  ChatSettings settings, {
  ChatWindowOpener? openWindow,
  bool windowOutlivesPage = true,
  Future<String?>? conversation,
  bool remember = true,
}) {
  // The preview's sample conversation is nobody's to go back to.
  final person = board.demo ? null : board.userSession?.personId;
  final preferences = !remember
      ? null
      : board.chatPreferences ??
            (board.deploymentConfig == null
                ? null
                : ChatPreferences(
                    (owner) => board.userSession?.personId == owner
                        ? board.personalChatSettings ?? settings
                        : settings,
                    (owner, changes) {
                      if (board.userSession?.personId != owner) {
                        return Future.error(StateError('Sign-in changed.'));
                      }
                      return board.changeOoPreferences(changes);
                    },
                  )); // The agents a provider offers and the ones added by hand: none in the preview.
  final providers = board.demo
      ? null
      : ProviderChats(
          AgentSources.platform(
            tokens: board,
            settings: board.limits.agents,
            person: person,
            connectTimeout: board.limits.terminal.connectTimeout,
          ),
        );
  return MoneypennyChat(
    controller: AssistantController(
      providers: providers,
      token: board.demo ? 'demo' : board.accessToken!,
      connect: board.demo
          ? DemoAssistantChannel.new
          : board.assistantChannel ??
                () => connectAssistant(
                  board.apiOrigin,
                  links: board.browserLinks,
                ),
      connectTimeout: settings.connectTimeout,
      retryDelay: settings.retryDelay,
      retryMaxDelay: settings.retryMaxDelay,
      lastConversation:
          conversation ??
          (person == null ? null : preferences?.readConversation(person)),
      onConversation: person == null || preferences == null
          ? null
          : (id) => unawaited(
              preferences
                  .writeConversation(person, id)
                  .catchError((Object _) {}),
            ),
    ),
    label: board.demo ? demoConversationLabel : null,
    preferences: preferences,
    settings: settings,
    proposalWait: board.limits.controls.confirming,
    pageActions: board.demo ? null : board,
    missions: board.demo ? null : board,
    transcripts: board.demo ? null : board,
    takesImages: !board.demo,
    imageLoader: board.demo ? null : board.conversationImage,
    commands: board.demo ? const DemoCommands() : board,
    talk: board.demo ? null : BoardTalk(board),
    ownAgents: OwnAgentLinks(board, providers: providers),
    openWindow: openWindow,
    windowOutlivesPage: windowOutlivesPage,
  );
}

/// The app of a native window: [home] in the board's look and wallpaper, following
/// every change the person makes in the main window.
Widget boardThemedApp(
  MissionBoard board, {
  required String title,
  required Widget home,
  Widget Function(Widget child)? around,
}) => OoMaterialApp(
  appearance: board.looks,
  title: title,
  home: home,
  around: around,
);

/// Marks the app as running on sample data, not a gateway's.
class _DemoChip extends StatelessWidget {
  const _DemoChip();

  @override
  Widget build(BuildContext context) =>
      MediaQuery.sizeOf(context).width < OoBreakpoints.phone
      ? const Tooltip(
          message: 'Demo data',
          child: Icon(Icons.science_outlined, semanticLabel: 'Demo data'),
        )
      : const Padding(
          padding: EdgeInsets.only(right: 8),
          child: Chip(
            avatar: Icon(Icons.science_outlined, size: 16),
            label: Text('Demo data'),
            visualDensity: VisualDensity.compact,
          ),
        );
}
