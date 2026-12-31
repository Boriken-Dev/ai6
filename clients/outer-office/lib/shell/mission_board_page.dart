// The Mission board page.
part of '../main.dart';

// ignore_for_file: invalid_use_of_protected_member, invalid_use_of_visible_for_testing_member

class MissionBoardPage extends StatefulWidget {
  const MissionBoardPage({
    required this.board,
    required this.desktopWindows,
    this.chat,
    required this.route,
    required this.onRoute,
    this.onFollow,
    this.openedByMoneypenny = false,
    this.notice,
    this.onDismissNotice,
    super.key,
  });

  final MissionBoard board;
  final bool desktopWindows;

  /// The conversation with Moneypenny; none in the preview or before sign-in.
  final MoneypennyChat? chat;

  /// The page shown and its filters.
  final OoRoute route;

  /// Opens another route: a new history entry for another page, a replaced one for a
  /// filter of this page.
  final ValueChanged<OoRoute> onRoute;

  /// Opens a route from one of Moneypenny's links or cards: always a new history entry, and
  /// marked as hers; [onRoute] where unset.
  final ValueChanged<OoRoute>? onFollow;

  /// Whether one of her links or cards opened [route]; the page then says so.
  final bool openedByMoneypenny;

  /// Why a link opened Overview instead of its page, until dismissed.
  final String? notice;
  final VoidCallback? onDismissNotice;

  @override
  State<MissionBoardPage> createState() => _MissionBoardPageState();
}

class _MissionBoardPageState extends State<MissionBoardPage> {
  /// Opens the app page one of her views, links or navigation cards points to
  /// (`app:/missions?operation_id=G`); a link that is not a route is ignored. An expanded chat
  /// docks and one over the page closes, so the page is in view. Opening only reads.
  void _openLink(String link) {
    final OoRoute route;
    try {
      route = OoRoute.parseUri(link);
    } on FormatException {
      return;
    }
    if (!mounted) return;
    if (widget.chat case final chat?) {
      switch (chatPlacement(chat.layout, MediaQuery.sizeOf(context).width)) {
        case ChatPlacement.centre:
          chat.dock();
        case ChatPlacement.sheet || ChatPlacement.fullScreen:
          chat.collapse();
        case _:
      }
    }
    (widget.onFollow ?? widget.onRoute)(route);
  }

  bool get _canReadRoles =>
      widget.board.demo ||
      (widget.board.userSession?.operations.any(
            (operation) => operation.actions.contains('agent.read'),
          ) ??
          false);

  /// Every page this person's permissions open; the shell puts them in the rail's groups.
  List<OoPage> _pages(MissionBoard board) => [
    OoPage.overview,
    OoPage.operations,
    OoPage.missions,
    OoPage.tasks,
    OoPage.runs,
    if (_canReadRoles || board.canReadRoster) OoPage.agents,
    OoPage.stations,
    if (board.canOpenCharges) OoPage.charges,
    if (board.greenInkOperations.isNotEmpty ||
        board.classAuthorizationOperations.isNotEmpty)
      OoPage.greenInk,
    if (board.proposalOperations.isNotEmpty) OoPage.briefings,
    // What everyone knows is read by whoever signs in, so the page is always there.
    OoPage.reports,
    if (board.canReadRecords('sandboxes')) OoPage.sandboxes,
    if (_secretHomes.any((home) => board.canReadRecords(home.kind)))
      OoPage.secrets,
    if (board.canReadRecords('theaters') ||
        board.stationBoard.stations.isNotEmpty)
      OoPage.theaters,
    if (_systemHomes.any((home) => board.canReadRecords(home.kind)))
      OoPage.systemSettings,
    if (board.proposalOperations.isNotEmpty) OoPage.newMission,
    if (board.canReadRecords('loadouts')) OoPage.loadouts,
    if (board.canReadRecords('overlays')) OoPage.overlays,
    if (board.canReadRecords('mcps')) OoPage.mcpServers,
    if (board.poolOperations.isNotEmpty || board.canReadRecords('pools'))
      OoPage.pools,
    if (board.sleeperOperations.isNotEmpty) OoPage.sleepers,
    if (board.timelineOperations.isNotEmpty) OoPage.timeline,
    if (board.demo || board.canReadAudit) OoPage.audit,
    if (board.canOpenAccess) OoPage.access,
    if (board.canOpenCompartments) OoPage.compartments,
    if (board.moneypennyServed && !board.agentLinksForbidden) OoPage.ownAgent,
    OoPage.profile,
  ];

  void _open(OoPage page) => _openRoute(OoRoute(page));

  /// Opens a route chosen from Moneypenny's menu: docks an expanded chat and collapses a
  /// modal or full-screen one so the page is visible.
  void _openFromChat(OoRoute route) {
    if (widget.chat case final chat?) {
      switch (chatPlacement(chat.layout, MediaQuery.sizeOf(context).width)) {
        case ChatPlacement.centre:
          chat.dock();
        case ChatPlacement.sheet || ChatPlacement.fullScreen:
          chat.collapse();
        case _:
      }
    }
    widget.onRoute(route);
  }

  /// Opens a page of the person's own choosing: an expanded chat hides the page, so it docks.
  void _openRoute(OoRoute route) {
    if (widget.chat case final chat? when chat.layout == ChatLayout.expanded) {
      chat.dock();
    }
    widget.onRoute(route);
  }

  /// The board sources the page shows, whose staleness it says.
  static List<BoardSource> _sourcesOf(OoPage page) => switch (page) {
    OoPage.overview || OoPage.pages => const [
      BoardSource.board,
      BoardSource.stations,
      ...attentionSources,
    ],
    OoPage.missions => const [BoardSource.board, BoardSource.missions],
    OoPage.operations || OoPage.runs => const [BoardSource.board],
    OoPage.stations || OoPage.theaters => const [BoardSource.stations],
    _ => const [],
  };

  /// The tab a person picks, kept in the route.
  void _tab(OoRoute route, String tab) =>
      widget.onRoute(route.withField('tab', tab));

  static Iterable<OoRecordHome> get _systemHomes =>
      OoRecordHome.values.where((home) => home.page == OoPage.systemSettings);
  static const _secretHomes = [
    OoRecordHome.secret,
    OoRecordHome.secretProvider,
  ];

  Widget _recordHome(OoRoute route, OoRecordHome home) => RecordHomeView(
    board: widget.board,
    home: home,
    route: route,
    onRoute: widget.onRoute,
  );

  /// A family's reported or operational view and its configuration share one page.
  Widget _withConfiguration(
    OoRoute route,
    OoRecordHome home,
    Widget overview, {
    String overviewLabel = 'Overview',
    bool canSeeOverview = true,
  }) {
    if (!widget.board.canReadRecords(home.kind) && route['section'] == null) {
      return overview;
    }
    return OoTabs(
      selected: route['section'],
      empty: 'This account may not read ${home.label}.',
      onSelect: (section) => widget.onRoute(
        section == 'overview' ? OoRoute(route.page) : home.route(),
      ),
      tabs: [
        if (canSeeOverview) ('overview', overviewLabel, overview),
        if (widget.board.canReadRecords(home.kind) || route['section'] != null)
          (
            'configuration',
            'Configuration',
            _recordHome(route['section'] != null ? route : home.route(), home),
          ),
      ],
    );
  }

  /// The Accounts page: its logins, its pools, their usage and, for who has it, the pool records.
  Widget _accountsPage(OoRoute route) {
    final board = widget.board;
    const home = OoRecordHome.pool;
    final reads = board.canReadRecords(home.kind);
    final records = reads || route['section'] != null;
    Widget tab(String id) => AccountPoolsPage(
      key: ValueKey('accounts-$id'),
      board: board,
      route: route,
      onRoute: widget.onRoute,
      tab: id,
      refreshEvery: board.limits.refresh.pools,
    );
    return OoTabs(
      selected: route['section'] != null ? 'configuration' : route['tab'],
      empty: 'No account pool is visible to this account.',
      onSelect: (id) => widget.onRoute(
        id == 'configuration'
            ? home.route()
            : OoRoute(route.page)
                  .withField('operation_id', route['operation_id'])
                  .withField('tab', id == 'logins' ? null : id),
      ),
      tabs: [
        if (board.poolOperations.isNotEmpty)
          ('logins', 'Logins', tab('logins')),
        if (board.poolOperations.isNotEmpty || reads)
          ('pools', 'Pools', tab('pools')),
        if (board.poolOperations.isNotEmpty) ('usage', 'Usage', tab('usage')),
        if (records)
          (
            'configuration',
            'Configuration',
            _recordHome(route['section'] != null ? route : home.route(), home),
          ),
      ],
    );
  }

  Widget _agentPage(OoRoute route) {
    final board = widget.board;
    final onRoute = widget.onRoute;
    final home = route['section'] == 'role_configuration'
        ? OoRecordHome.role
        : OoRecordHome.agent;
    if (route['section'] != null) {
      return Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          if (_canReadRoles)
            TextButton(
              onPressed: () => onRoute(
                OoRoute(OoPage.agents).withField(
                  'tab',
                  home == OoRecordHome.role ? 'roles' : 'agents',
                ),
              ),
              child: Text(
                home == OoRecordHome.role
                    ? 'Operational roles'
                    : 'Operational Agents',
              ),
            ),
          Expanded(child: _recordHome(route, home)),
        ],
      );
    }
    return AgentsHost(
      board: board,
      route: route,
      onRoute: onRoute,
      table: OoTabs(
        empty: 'No Agents are available to this account.',
        selected: route['tab'],
        onSelect: (tab) => _tab(route, tab),
        tabs: [
          (
            'agents',
            'Agents',
            _agentListWithConfiguration(
              OoRecordHome.agent,
              _canReadRoles
                  ? AgentsPage(
                      board: board,
                      route: route,
                      onRoute: onRoute,
                      tools: _configureTools(OoRecordHome.agent),
                      after: [
                        if (board.moneypennyServed)
                          MoneypennyTile(onRoute: onRoute),
                      ],
                    )
                  : null,
            ),
          ),
          (
            'roles',
            'Roles',
            _agentListWithConfiguration(
              OoRecordHome.role,
              _canReadRoles
                  ? AgentRolesPage(
                      board: board,
                      route: route,
                      onRoute: onRoute,
                      tools: _configureTools(OoRecordHome.role),
                    )
                  : null,
            ),
          ),
        ],
      ),
    );
  }

  static String _configureLabel(OoRecordHome home) => home == OoRecordHome.role
      ? 'Global role configuration'
      : 'Global Agent configuration';

  List<Widget> _configureTools(OoRecordHome home) => [
    if (_onPhone(context) && widget.board.canReadRoster)
      ToolButton(
        icon: Icons.tune,
        tooltip: _configureLabel(home),
        onPressed: () => widget.onRoute(home.route()),
      ),
  ];

  Widget _agentListWithConfiguration(OoRecordHome home, Widget? list) {
    if (list == null) return _recordHome(home.route(), home);
    // A phone has it as an icon in the page's row.
    if (!widget.board.canReadRoster || _onPhone(context)) return list;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        TextButton(
          onPressed: () => widget.onRoute(home.route()),
          child: Text(_configureLabel(home)),
        ),
        Expanded(child: list),
      ],
    );
  }

  Widget _pageBody(
    BuildContext context,
    OoRoute route,
    List<OoPage> pages,
  ) => AnimatedBuilder(
    animation: Listenable.merge([widget.board, ?widget.chat]),
    builder: (context, _) {
      final board = widget.board;
      final onRoute = widget.onRoute;
      // In place of the page, so what it read for itself goes with its state.
      if (board.accessRefused) return accessRefusedState(board);
      return switch (route.page) {
        OoPage.overview || OoPage.pages => OverviewPage(
          board: board,
          pages: pages,
          onOpen: _open,
          activityEvery: board.limits.refresh.overview,
          onRoute: _openRoute,
        ),
        OoPage.operations
            when route['section'] != null ||
                (route['tab'] == 'configuration' &&
                    route['operation_id'] != null &&
                    !(board.userSession?.operations.any(
                          (op) => op.operationId == route['operation_id'],
                        ) ??
                        false)) =>
          Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              TextButton(
                onPressed: () => _open(OoPage.operations),
                child: const Text('Back to Operations'),
              ),
              Expanded(
                child: _recordHome(
                  route.withField('key', route['key'] ?? route['operation_id']),
                  OoRecordHome.operation,
                ),
              ),
            ],
          ),
        OoPage.operations => OperationsPage(
          board: board,
          route: route,
          onRoute: onRoute,
          pages: pages,
        ),
        OoPage.missions => MissionsPage(
          board: board,
          route: route,
          onRoute: onRoute,
          desktopWindows: widget.desktopWindows,
          pages: pages,
          onDraftMission: _draftMission(route),
        ),
        OoPage.newMission => NewMissionPage(
          board: board,
          route: route,
          onRoute: onRoute,
          onDraft: _draftMission(route),
        ),
        OoPage.runs => RunsPage(
          board: board,
          route: route,
          onRoute: onRoute,
          desktopWindows: widget.desktopWindows,
          underBar: _onPhone(context),
        ),
        OoPage.agents => _agentPage(route),
        OoPage.profile => PersonHub(
          board: board,
          route: route,
          onRoute: onRoute,
        ),
        OoPage.stations
            when route['section'] != null ||
                (route['station_id'] == null && route['tab'] == null) =>
          _withConfiguration(
            route,
            OoRecordHome.station,
            StationsPage(board: board, route: route, onRoute: onRoute),
            overviewLabel: 'Stations',
          ),
        OoPage.stations => StationsPage(
          board: board,
          route: route,
          onRoute: onRoute,
        ),
        OoPage.theaters => _withConfiguration(
          route,
          OoRecordHome.theater,
          StationTheatersTab(board: board.stationBoard),
          overviewLabel: 'Reported Theaters',
        ),
        OoPage.greenInk => OoTabs(
          empty: 'No green ink is available to this account.',
          selected: route['tab'],
          onSelect: (tab) => _tab(route, tab),
          tabs: [
            if (board.greenInkOperations.isNotEmpty ||
                (board.greenInkInboxOperations.isNotEmpty &&
                    (route['request_id'] != null ||
                        route['tab'] == 'inbox' ||
                        (board.attention?.items.any(
                              (item) => item.kind == 'green_ink',
                            ) ??
                            false))))
              (
                'inbox',
                'Inbox',
                GreenInkPage(board: board, route: route, onRoute: onRoute),
              ),
            if (board.greenInkOperations.isNotEmpty)
              (
                'expired',
                'Expired',
                ExpiredGreenInkPage(
                  board: board,
                  route: route,
                  onRoute: onRoute,
                ),
              ),
            if (board.classAuthorizationOperations.isNotEmpty)
              (
                'classes',
                'Class authorisations',
                ClassAuthorizationsPage(
                  board: board,
                  route: route,
                  onRoute: onRoute,
                ),
              ),
          ],
        ),
        OoPage.briefings => OoTabs(
          empty: 'No briefings are available to this account.',
          selected: route['tab'],
          onSelect: (tab) => _tab(route, tab),
          tabs: [
            (
              'proposals',
              'Mission proposals',
              MissionProposalsPage(
                board: board,
                route: route,
                onRoute: onRoute,
              ),
            ),
            (
              'held',
              'Held briefs',
              HeldBriefsPage(board: board, route: route, onRoute: onRoute),
            ),
          ],
        ),
        OoPage.roster =>
          const SizedBox.shrink(), // The router redirects legacy links.
        OoPage.systemSettings => RecordSections(
          board: board,
          homes: _systemHomes,
          route: route,
          onRoute: onRoute,
        ),
        OoPage.secrets => RecordSections(
          board: board,
          homes: _secretHomes,
          route: route,
          onRoute: onRoute,
        ),
        OoPage.sandboxes => _recordHome(route, OoRecordHome.sandbox),
        OoPage.loadouts => _withConfiguration(
          route,
          OoRecordHome.loadout,
          LoadoutsPage(
            api: BoardQuartermaster(board),
            focus: route['section'] == null ? route['key'] : null,
            onFocus: (key) => onRoute(route.withField('key', key)),
          ),
          overviewLabel: 'Loadouts',
        ),
        OoPage.overlays => _withConfiguration(
          route,
          OoRecordHome.overlay,
          OverlaysPage(
            api: BoardQuartermaster(board),
            focus: route['section'] == null ? route['key'] : null,
            onFocus: (key) => onRoute(route.withField('key', key)),
          ),
          overviewLabel: 'Overlays',
        ),
        OoPage.mcpServers => _withConfiguration(
          route,
          OoRecordHome.mcp,
          McpServersPage(
            api: BoardQuartermaster(board),
            focus: route['section'] == null ? route['key'] : null,
            onFocus: (key) => onRoute(route.withField('key', key)),
          ),
          overviewLabel: 'MCP Servers',
        ),
        OoPage.pools => _accountsPage(route),
        OoPage.sleepers => SleepersPage(
          board: board,
          route: route,
          onRoute: onRoute,
          refreshEvery: board.limits.refresh.slow,
        ),
        OoPage.charges => ChargesPage(
          board: board,
          route: route,
          onRoute: onRoute,
          refreshEvery: board.limits.refresh.slow,
        ),
        OoPage.reports => ReportsPage(
          board: board,
          route: route,
          onRoute: onRoute,
        ),
        OoPage.timeline => OperationTimelinePage(
          board: board,
          route: route,
          onRoute: onRoute,
          refreshEvery: board.limits.refresh.timeline,
        ),
        OoPage.audit => AuditLogPage(
          board: board,
          route: route,
          onRoute: onRoute,
        ),
        OoPage.access => AccessPage(
          board: board,
          route: route,
          onRoute: onRoute,
        ),
        OoPage.compartments => CompartmentsPage(
          board: board,
          route: route,
          onRoute: onRoute,
        ),
        OoPage.tasks => TasksPage(board: board, route: route, onRoute: onRoute),
        OoPage.ownAgent => OwnAgentPage(
          api: board,
          refreshEvery: board.limits.refresh.slow,
          agentSettings: board.limits.agents,
          connectTimeout: board.limits.terminal.connectTimeout,
          person: board.userSession?.personId,
        ),
      };
    },
  );

  /// Opens the conversation on a Mission draft for an Operation; null where there is no
  /// Moneypenny to draft with.
  ValueChanged<String>? _draftMission(OoRoute route) =>
      widget.board.demo || widget.chat == null
      ? null
      : (operationId) {
          widget.chat?.askHer();
          widget.chat?.controller.ask(
            'I want to start a new Mission in Operation $operationId. '
            'Draft it for me: ask only for what you cannot find out, '
            'then propose it.',
            route: route,
          );
        };

  /// Copies the web link of the current page, `<OO_API origin>/#<route>`: the web app is
  /// served from the gateway's origin.
  Future<void> _copyLink(BuildContext context, OoRoute route) async {
    final link = '${widget.board.apiOrigin.origin}/#${route.location}';
    await copyToClipboard(
      context,
      link,
      done: 'Copied $link',
      what: 'the link',
      textInNotice: true,
    );
  }

  /// What the frame remembers; Moneypenny's place is the chat's own record, which the bridge
  /// mirrors into it.
  final _layout = ShellLayout();
  final _search = OoSearchController();

  /// The route each page showed last, which a hidden page keeps showing.
  final _lastRoutes = <OoPage, OoRoute>{};

  // The side she is docked on is read when the page builds (the frame puts the panel at the start
  // or the end), so the page builds again when the person moves her.
  MoneypennyChat? _watched;
  ChatSide? _side;

  /// Whether the chat's bar is Moneypenny's: another title stands over the other chats.
  static bool _hers(MoneypennyChat? chat) =>
      chat?.talking == null && !(chat?.listing ?? false);
  bool _drawnHers = true;

  void _sideChanged() {
    final chat = _watched;
    if (mounted && (chat?.side, _hers(chat)) != (_side, _drawnHers)) {
      setState(() {});
    }
  }

  @override
  void initState() {
    super.initState();
    _watch();
  }

  @override
  void didUpdateWidget(MissionBoardPage old) {
    super.didUpdateWidget(old);
    _watch();
  }

  void _watch() {
    if (identical(_watched, widget.chat)) return;
    _watched?.removeListener(_sideChanged);
    _watched = widget.chat?..addListener(_sideChanged);
  }

  @override
  void dispose() {
    _watched?.removeListener(_sideChanged);
    _layout.dispose();
    super.dispose();
  }

  static bool _onPhone(BuildContext context) =>
      MediaQuery.sizeOf(context).width < OoBreakpoints.phone;

  /// The section of [page], drawn for the route it shows: the shown route's own page, or what
  /// the page showed last while it is out of sight.
  Widget _sectionMain(
    BuildContext context,
    OoPage page,
    OoRoute route,
    List<OoPage> pages,
  ) {
    final shownRoute = route.page == page
        ? route
        : (_lastRoutes[page] ?? OoRoute(page));
    return PageSection(
      builder: (context) => Column(
        children: [
          AnimatedBuilder(
            animation: widget.board,
            builder: (context, _) => FreshnessNote(
              board: widget.board,
              sources: _sourcesOf(shownRoute.page),
            ),
          ),
          // On a phone the bar of an open Run is the page's only heading.
          AnimatedBuilder(
            animation: widget.board,
            builder: (context, _) =>
                shownRoute.page == OoPage.runs &&
                    _onPhone(context) &&
                    openRunOf(widget.board, shownRoute) != null
                ? const SizedBox.shrink()
                : OoPageHeading(shownRoute.page),
          ),
          Expanded(
            child: OoPrincipalsScope(
              principals: widget.board.principals,
              child: OoLinks(
                pages: pages,
                onRoute: _openRoute,
                child: _pageBody(context, shownRoute, pages),
              ),
            ),
          ),
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final pages = _pages(widget.board);
    final requested = redirectRosterRoute(widget.route);
    final route = pages.contains(requested.page)
        ? requested
        : const OoRoute(OoPage.overview);
    widget.board.showPage(route.page);
    _lastRoutes[route.page] = route;
    final chat = widget.chat;
    _side = chat?.side;
    _drawnHers = _hers(chat);
    final width = MediaQuery.sizeOf(context).width;
    final phone = width < OoBreakpoints.phone;
    final notice = widget.notice;
    final shell = ChatShell(
      chat: chat,
      personId: widget.board.userSession?.personId,
      route: route,
      operations: [
        for (final operation
            in widget.board.userSession?.operations ??
                const <UserOperationAccess>[])
          operation.operationId,
      ],
      onLink: _openLink,
      onMemory: (context) => _openRoute(
        OoRoute(OoPage.reports).withField('report_kind', ['memory']),
      ),
      onOwnAgent: widget.board.canOwnAgent && !widget.board.agentLinksForbidden
          ? (context) => _openFromChat(const OoRoute(OoPage.ownAgent))
          : null,
      child: OoShortcuts(
        search: _search,
        child: OoShell(
          pages: pages,
          page: route.page,
          onSelect: _open,
          dividerStep: chat?.settings.widthStep ?? 16,
          layout: _layout,
          counts: (page) =>
              attentionCount(widget.board, () => widget.board.attention, page),
          main: (context, page) => _sectionMain(context, page, route, pages),
          barFor: phone && route.page == OoPage.runs && route['run_id'] != null
              ? (ordinary) => RunPhoneBar(
                  board: widget.board,
                  route: route,
                  pages: pages,
                  onRoute: _openRoute,
                  otherwise: ordinary,
                  desktopWindows: widget.desktopWindows,
                  actions: [
                    if (widget.board.demo) const _DemoChip(),
                    if (chat != null) MoneypennyButton(chat: chat),
                  ],
                )
              : null,
          right: chat == null
              ? null
              : chatShellPanel(
                  chat,
                  pageLabel: route.page.label,
                  windowWidth: width,
                ),
          over: chat == null
              ? null
              : ChatFrameBridge(
                  key: ObjectKey(chat),
                  chat: chat,
                  layout: _layout,
                ),
          search: (expanded) => AnimatedBuilder(
            animation: widget.board,
            builder: (context, _) => OoSearch(
              controller: _search,
              entries: () => boardSearch(
                board: widget.board,
                pages: [
                  ..._pages(widget.board),
                  if (widget.chat != null && !widget.board.demo) OoPage.pages,
                ],
                open: _openRoute,
                previewPlacement: _previewPlacement,
                askMoneypenny: widget.chat?.askHer,
              ),
              changes: widget.board,
              limit: widget.board.limits.pages.search,
              expanded: expanded,
            ),
          ),
          strips: [
            if (notice != null)
              MaterialBanner(
                content: OoInline(notice),
                leading: const Icon(Icons.link_off),
                actions: [
                  TextButton(
                    onPressed: widget.onDismissNotice,
                    child: const Text('Dismiss'),
                  ),
                ],
              ),
            if (widget.openedByMoneypenny) const OpenedByMoneypenny(),
            AnimatedBuilder(
              animation: widget.board,
              builder: (context, _) => Column(
                children: [
                  GatewayStrip(board: widget.board),
                  SignInEndingStrip(board: widget.board),
                ],
              ),
            ),
          ],
          actions: [
            if (widget.board.demo) const _DemoChip(),
            if (!phone)
              Builder(
                builder: (context) => IconButton(
                  tooltip: 'Copy link to this page',
                  onPressed: () => unawaited(_copyLink(context, route)),
                  icon: const Icon(Icons.link),
                ),
              ),
            if (chat != null) MoneypennyButton(chat: chat),
            AnimatedBuilder(
              animation: widget.board,
              builder: (context, _) => AttentionBell(
                board: widget.board,
                pages: pages,
                onOpen: _openRoute,
              ),
            ),
            const SizedBox(width: 4),
            AnimatedBuilder(
              animation: widget.board,
              builder: (context, _) => UserChip(
                run: widget.board.userSession,
                compact: width < OoBreakpoints.wide,
                onPressed: () => unawaited(
                  showOperatorPopover(
                    context,
                    widget.board,
                    onOpenAccount: () => _openRoute(profileRoute()),
                  ),
                ),
              ),
            ),
          ],
        ),
      ),
    );
    // Pages that point at a Run (a charge, a Mission's live Run) open the chat on it.
    return chat == null || chat.talk == null
        ? shell
        : RunTalkScope(open: chat.showTalk, child: shell);
  }

  void _previewPlacement(String operation) {
    unawaited(
      showDialog<void>(
        context: context,
        builder: (context) => AlertDialog(
          scrollable: true,
          content: SizedBox(
            width: 600,
            child: PlacementPanel(
              board: widget.board,
              initialOperation: operation,
            ),
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.of(context).pop(),
              child: const Text('Close'),
            ),
          ],
        ),
      ),
    );
  }
}
