// ignore_for_file: invalid_use_of_internal_member
// ignore_for_file: implementation_imports

import 'shell/oo_notices.dart';
import 'shell/operation_names.dart';

import 'dart:async';
import 'dart:ui' as ui show AppExitResponse;
import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:caney/appearance.dart' show AppearanceChoice;
import 'package:caney_forms/caney_forms.dart' show CaneyForm;
import 'package:caney/sign_in.dart' show PasskeyAuthenticator;
import 'package:caney/shell.dart'
    show BriefCard, ItemBrief, ItemTone, ShellLayout, ToolButton;
import 'package:caney/windows.dart'
    show AppWindows, MainWindow, WindowPlaces, WindowsHost;
import 'package:material_ui/material_ui.dart';
import 'package:http/http.dart' as http;
import 'package:shared_preferences/shared_preferences.dart';
import 'package:web_socket_channel/web_socket_channel.dart';
import 'package:guatiao/guatiao.dart' as guatiao;
import 'package:guatiao_serde/guatiao_serde.dart' as serde;

import 'access/access_page.dart';
import 'compartments/compartments_page.dart';
import 'audit/audit_page.dart';
import 'agents/agent_hub.dart';
import 'access/person_hub.dart';
import 'access/passkey_credentials.dart';
import 'shell/operator_popover.dart';
import 'agents/agents_page.dart';
import 'agents/scorecard.dart';
import 'pools/models_section.dart';
import 'assistant/assistant_controller.dart';
import 'assistant/chat_commands.dart';
import 'assistant/chat_layout.dart';
import 'assistant/chat_talk.dart';
import 'assistant/chat_region.dart';
import 'assistant/chat_frame.dart';
import 'assistant/chat_window.dart';
import 'assistant/demo_conversation.dart';
import 'assistant/views_catalog.dart';
import 'assistant/mission_draft.dart';
import 'assistant/navigation_card.dart';
import 'assistant/own_agent_chat.dart' show OwnAgentLinks;
import 'assistant/agent_connector.dart' show AgentSources, forgetAgentsOf;
import 'assistant/mcp_tokens.dart';
import 'assistant/provider_chat.dart' show ProviderChats;
import 'assistant/own_agent_page.dart';
import 'assistant/pages.dart';
import 'assistant/transcripts.dart';
import 'controls/mission_actions.dart';
import 'green_ink/green_ink_moved.dart';
import 'green_ink/green_ink_page.dart';
import 'held/held_briefs_page.dart';
import 'issues/linked_issues.dart';
import 'pools/account_sign_ins.dart';
import 'pools/pools_page.dart';
import 'pools/sign_in_messages.dart' show AccountOffers;
import 'quartermaster/board_quartermaster.dart';
import 'quartermaster/loadouts_page.dart';
import 'quartermaster/mcp_servers_page.dart';
import 'quartermaster/overlays_page.dart';
import 'quartermaster/quartermaster_api.dart';
import 'sleepers/sleeper_summary.dart';
import 'sleepers/sleepers_page.dart';
import 'terminal/open_runs.dart';
import 'wire/board.g.dart';
import 'wire/mission.g.dart';
import 'wire/station.g.dart';
import 'reviews/mission_reviews.dart';
import 'charges/attachment.dart';
import 'charges/board_talk.dart';
import 'charges/charge_talk.dart';
import 'charges/charges_model.dart';
import 'charges/charges_page.dart';
import 'reports/reports_model.dart';
import 'reports/reports_page.dart';
import 'roster/found_libraries.dart';
import 'roster/demo_records.dart' show demoProviders;
import 'roster/record_editor.dart';
import 'forms/form_dialog.dart';
import 'forms/form_model.dart';
import 'roster/reported_providers.dart';
import 'roster/roster_page.dart';
import 'app_name.dart';
import 'notices/away_notices.dart';
import 'notices/watch_answers.dart';
import 'routes/browser_link.dart';
import 'routes/oo_filters.dart';
import 'routes/page_route_provider.dart';
import 'routes/oo_route.dart';
import 'routes/oo_record_home.dart';
import 'settings/system_settings_page.dart';
import 'routes/oo_router.dart';
import 'routes/socket_uri.dart';
import 'stations/station_host.dart';
import 'stations/station_hub.dart';
import 'settings/oo_config.dart';
import 'settings/oo_schema.dart';
import 'widgets/oo_data_table.dart' show OoDensity, OoTablePreferences;
import 'settings/oo_config_file.dart';
import 'settings/gateway_address.dart';
import 'settings/platform_trust.dart';
import 'settings/token_store.dart';
import 'platform/oo_platform.dart';
import 'settings/settings_folder.dart';
import 'shell/demo_documents.dart';
import 'shell/oo_markdown.dart' show OoDocument;
import 'shell/attention_summary.dart';
import 'tasks/tasks_page.dart';
import 'shell/board_reads.dart';
import 'shell/board_search.dart';
import 'shell/stay_signed_in.dart';
import 'shell/oo_shell.dart';
import 'shell/page_section.dart';
import 'operations/operation_tree.dart';
import 'shell/operations_page.dart';
import 'shell/missions_board.dart';
import 'shell/missions_page.dart';
import 'shell/new_mission_page.dart';
import 'shell/oo_empty.dart';
import 'shell/oo_freshness.dart';
import 'shell/oo_link.dart';
import 'shell/oo_search.dart';
import 'shell/overview_page.dart';
import 'shell/run_phone_bar.dart';
import 'shell/runs_page.dart';
import 'shell/sign_in_page.dart';
import 'shell/gateway_app.dart';
import 'sso/negotiator.dart' show platformNegotiator;
import 'sso/single_sign_on.dart';
import 'shell/oo_search.dart' show OoSearch, OoSearchController, OoShortcuts;
import 'shell/top_bar.dart' hide OoSearch;
import 'shell/window_store.dart';
import 'settings/settings_status.dart';
import 'theme/oo_art.dart';
import 'theme/oo_code.dart';
import 'theme/oo_icon.dart';
import 'theme/oo_theme.dart';
import 'timeline/timeline_page.dart';
import 'shell/attention_counts.dart' show attentionCount;
import 'widgets/oo_copy.dart' show copyToClipboard;
import 'widgets/oo_inline.dart';
import 'widgets/oo_principals.dart';
import 'wire/vocabularies.dart';
import 'widgets/oo_phone.dart';
import 'widgets/oo_list_bar.dart';
import 'routes/oo_scope.dart';

part 'board/access.dart';
part 'board/agents.dart';
part 'board/green_ink.dart';
part 'board/issues.dart';
part 'board/missions.dart';
part 'board/preferences.dart';
part 'board/reports.dart';
part 'board/roster.dart';
part 'board/sign_in.dart';
part 'board/stations.dart';
part 'board/timeline.dart';
part 'models/access.dart';
part 'models/missions.dart';
part 'models/stations.dart';
part 'models/theaters.dart';
part 'shell/app_shell.dart';
part 'shell/mission_board_page.dart';
part 'shell/proposal_pages.dart';
part 'shell/station_pages.dart';

const _apiOverride = String.fromEnvironment('OO_API');
const _demoMode = bool.fromEnvironment('OO_DEMO');

/// Where a desktop app looks for Universal Exports when `ai6.cfg` names no `[unex] url`: the
/// gateway on this machine, at the port `ai6.cfg` gives it by default.
final _loopbackUnexUrl = Uri.parse('http://127.0.0.1:7082');

/// Universal Exports' origin: the `OO_API` define, else on the web the page's own origin, else
/// `ai6.cfg`'s `[unex] url`, else the loopback default.
Uri _apiOrigin(OoConfig config) => _apiOverride.isNotEmpty
    ? Uri.parse(_apiOverride)
    : kIsWeb
    ? Uri.base
    : config.unexUrl ?? _loopbackUnexUrl;

void main() {
  WidgetsFlutterBinding.ensureInitialized();
  LicenseRegistry.addLicense(() => fontLicenses(web: kIsWeb));
  if (kIsWeb) {
    unawaited(_startWeb());
    return;
  }
  if (defaultTargetPlatform == TargetPlatform.android) {
    unawaited(_startAndroid());
    return;
  }
  unawaited(_startDesktop());
}

/// A phone or a tablet: one window, no `ai6.cfg` a person can write, so the gateway's address
/// is asked for unless the build names one, and the token is kept in the keystore.
Future<void> _startAndroid() async {
  OoPlatform.current = OoPlatform.android;
  // Before anything connects, and again on the way back from Settings, where an authority may
  // just have been added.
  await trustPlatformCertificates();
  AppLifecycleListener(onResume: () => unawaited(trustPlatformCertificates()));
  final preferences = await SharedPreferences.getInstance();
  _loadCodeFontAfterFirstFrame();
  WindowsHost.run(
    GatewayApp(
      preferences: preferences,
      tokens: _demoMode ? null : const KeystoreTokenStore(),
      fixed: _apiOverride.isEmpty ? null : Uri.parse(_apiOverride),
      board: (origin, tokens, changeGateway) async {
        const config = OoConfig.none;
        final appearance = AppearancePreferences(Future.value(preferences));
        final board = MissionBoard(
          apiOrigin: origin,
          demo: _demoMode,
          look: config.choice,
          deploymentConfig: _demoMode ? null : config,
          appearance: appearance,
          pollInterval: config.limits.refresh.runs,
          limits: config.limits,
          tokenStore: tokens,
          changeGateway: changeGateway,
        );
        try {
          await appearance.restore(board);
        } on Object {
          // Device storage unavailable: the defaults stand.
        }
        unawaited(board.restoreSignIn());
        return board;
      },
    ),
  );
}

/// The licences of the fonts the app ships, for its licence page: Roboto, Cinzel and the
/// Source Code Pro of code and terminals everywhere, and on the [web] the Noto fallback fonts
/// its build serves.
Stream<LicenseEntry> fontLicenses({required bool web}) async* {
  yield LicenseEntryWithLineBreaks(const [
    'Roboto',
  ], await rootBundle.loadString('assets/fonts/LICENSE-Roboto.txt'));
  yield LicenseEntryWithLineBreaks(const [
    'Cinzel',
  ], await rootBundle.loadString('assets/fonts/LICENSE-Cinzel.txt'));
  yield LicenseEntryWithLineBreaks(const [
    'Source Code Pro',
  ], await rootBundle.loadString('assets/fonts/LICENSE-SourceCodePro.txt'));
  if (web) {
    yield LicenseEntryWithLineBreaks(const [
      'Noto fonts',
    ], await rootBundle.loadString('assets/fonts/LICENSE-Noto.txt'));
  }
}

Future<void> _startWeb() async {
  // The module carries guatiao_serde, which reads `ai6.cfg`, as well as the terminal's and the
  // forms' surfaces, so it is loaded before the configuration is read. A page that cannot load it
  // runs on the defaults, and the board holds the first sign-in with the reason.
  final runtime = _loadTerminalRuntime();
  final appearance = AppearancePreferences.browser();
  await runtime;
  final config = await loadWebConfig(Uri.base);
  OoRouteLimits.current = config.routeLimits;
  OoArtLimits.current = config.art;
  final board = MissionBoard(
    apiOrigin: _apiOrigin(config),
    demo: _demoMode,
    look: config.choice,
    backdrop: config.backdrop,
    deploymentConfig: _demoMode ? null : config,
    appearance: appearance,
    pollInterval: config.limits.refresh.runs,
    limits: config.limits,
  );
  // The preview shows its forms with the module when the page has one; without it the preview
  // goes on, and says nothing of terminals it has none of.
  board.followRuntime(_demoMode ? Future<String?>.value() : runtime);
  try {
    await appearance.restore(board);
  } on Object {
    // Browser storage unavailable: the deployment defaults stand.
  }
  _loadCodeFontAfterFirstFrame();
  // The session cookie is a browser's, and the desktop app's sign-in stays in memory.
  unawaited(board.resumeSignIn());
  // Another window of the app is a view of this one where the browser starts in views mode
  // (web/flutter_bootstrap.js); elsewhere the page is one view and she floats in it.
  WindowsHost.run(
    OuterOfficeApp(
      board: board,
      desktopWindows: false,
      chatSettings: config.chat,
    ),
  );
}

/// The first page does not wait for the font of code text, nor compete with it.
void _loadCodeFontAfterFirstFrame() => WidgetsBinding.instance
    .addPostFrameCallback((_) => unawaited(loadCodeFont()));

/// Loads the guatiao module; the error to show where it is needed when it cannot be.
Future<String?> _loadTerminalRuntime() async {
  try {
    await guatiao.loadModule(Uri.base.resolve('ai6_guatiao.wasm'));
    return null;
  } on Object {
    return 'The terminal protocol could not be initialized.';
  }
}

Future<void> _startDesktop() async {
  final config = loadDesktopConfig();
  trustDesktopCa(config);
  OoRouteLimits.current = config.routeLimits;
  OoArtLimits.current = config.art;
  // Before the first read of a preference.
  await carryOverSettings();
  final appearance = AppearancePreferences(SharedPreferences.getInstance());
  final board = MissionBoard(
    apiOrigin: _apiOrigin(config),
    demo: _demoMode,
    look: config.choice,
    backdrop: config.backdrop,
    deploymentConfig: _demoMode ? null : config,
    appearance: appearance,
    pollInterval: config.limits.refresh.runs,
    limits: config.limits,
  );
  try {
    await appearance.restore(board);
  } on Object {
    // Device storage unavailable: the deployment defaults stand.
  }
  _loadCodeFontAfterFirstFrame();
  // The preview's windows are of a sample, and nobody's to come back to.
  final places = _demoMode
      ? null
      : WindowPlaces(const WindowStore(), rememberOpen: true);
  // Before the first window is made, which otherwise opens in its own size.
  await places?.load();
  WindowsHost.run(
    OuterOfficeApp(
      board: board,
      desktopWindows: true,
      chatSettings: config.chat,
      places: places,
    ),
    mainWindow: const MainWindow(size: Size(1280, 820), title: ooAppName),
    places: places,
  );
}

/// Now in Unix seconds, from which the sample data's times are measured.
double _demoNow() => ooClock().millisecondsSinceEpoch / 1000;

/// The last look and mode are needed before the gateway knows who's signing in. Older versions also
/// kept personal choices here. Their keys are consumed once a sign-in has read and saved them.
class AppearancePreferences {
  AppearancePreferences(Future<SharedPreferences> preferences)
    : _load = (() => preferences);
  AppearancePreferences.browser() : _load = SharedPreferences.getInstance;

  final Future<SharedPreferences> Function() _load;
  static const lookKey = 'oo.pre_sign_in_look';
  static const modeKey = 'oo.pre_sign_in_mode';
  static const _formerThemeKey = 'oo.pre_sign_in_theme';
  static const _legacyThemeKey = 'oo.theme';
  static const _legacyBackdropKey = 'oo.backdrop';
  static const _legacyDensityKey = 'oo.table_density';
  static const _legacyMissionsKey = 'oo.missions_table';

  Future<void> saveLook(AppearanceChoice choice) async {
    final preferences = await _load();
    for (final (key, value) in [
      (lookKey, choice.look),
      (modeKey, choice.mode),
    ]) {
      await (value.isEmpty
          ? preferences.remove(key)
          : preferences.setString(key, value));
    }
    await preferences.remove(_formerThemeKey);
  }

  /// The look and mode last drawn on this device, over the deployment's.
  Future<void> restore(MissionBoard board) async {
    final preferences = await _load();
    if (board.accessToken != null) return;
    final moved = OoConfig.choiceOfTheme(
      preferences.get(_formerThemeKey) ?? preferences.get(_legacyThemeKey),
    );
    final look = preferences.getString(lookKey) ?? moved?.look;
    final mode = preferences.getString(modeKey) ?? moved?.mode;
    if (look == null && mode == null) return;
    board.restoreLook(
      AppearanceChoice(
        look: look ?? board.look.look,
        mode: mode ?? board.look.mode,
      ),
    );
    if (moved != null) await saveLook(board.look);
  }

  /// The former device and browser settings, with person-scoped choices taking precedence.
  Future<({Map<String, Object?> values, List<String> keys})> legacy(
    Uri origin,
    String person,
    ChatSettings chat,
  ) async {
    final preferences = await _load();
    final keys = <String>[];
    Object? held(String key, {bool scoped = false}) {
      final personKey = '$key.${origin.origin}|$person';
      if (scoped && preferences.containsKey(personKey)) keys.add(personKey);
      if (preferences.containsKey(key)) keys.add(key);
      return (scoped ? preferences.get(personKey) : null) ??
          preferences.get(key);
    }

    final theme = held(_legacyThemeKey, scoped: true);
    final backdrop = held(_legacyBackdropKey, scoped: true);
    final density = held(_legacyDensityKey);
    final missions = held(_legacyMissionsKey);
    final appearance = <String, Object?>{
      if (OoConfig.choiceOfTheme(theme) case final choice?) ...{
        'look': choice.look,
        'mode': choice.mode,
      },
      if (backdrop is bool) 'backdrop': backdrop,
      if (OoDensity.values.any((one) => one.name == density))
        'table_density': density,
      if (missions is bool) 'missions_as_table': missions,
    };
    final chatKey = 'oo.chat.$person';
    final storedChat = held(chatKey);
    final follow = held('$chatKey.follow');
    final conversation = held('$chatKey.conversation');
    final savedChat = <String, Object?>{
      if (follow is bool) 'follow_at_once': follow,
      if (conversation is String && conversation.isNotEmpty)
        'last_conversation': conversation,
    };
    if (storedChat is String) {
      try {
        final decoded = serde.parse(storedChat);
        if (decoded is Map) {
          if (ChatLayout.byName(decoded['layout']) case final layout?) {
            savedChat['layout'] = layout.name;
          }
          final width = decoded['width'];
          if (width is num && width.isFinite) {
            savedChat['width'] = chat.clamp(width.toDouble());
          }
        }
      } on Object {
        // An unreadable historical choice leaves the deployment default.
      }
    }
    return (
      values: {
        if (appearance.isNotEmpty) 'appearance': appearance,
        if (savedChat.isNotEmpty) 'chat': savedChat,
      },
      keys: keys,
    );
  }

  Future<void> forgetLegacy(List<String> keys) async {
    final preferences = await _load();
    for (final key in keys) {
      await preferences.remove(key);
    }
  }
}

class MissionBoard extends ChangeNotifier
    implements
        PageActions,
        TranscriptReads,
        ChatCommands,
        MissionDraftReads,
        OwnAgentApi,
        McpTokenApi,
        AwayFacts {
  MissionBoard({
    required this.apiOrigin,
    this.demo = false,
    this.terminalRuntimeError,
    this._look = const AppearanceChoice(),
    this.backdrop = true,
    this.deploymentConfig,
    this.appearance,
    this.assistantChannel,
    this.chatPreferences,
    this.attachChannel,
    this.signInSocket,
    this.tokenStore,
    this.changeGateway,
    http.Client? client,
    Duration? pollInterval = RefreshSettings.defaultRuns,
    OoLimits limits = const OoLimits(),
    PasskeyCredentials? passkeyCredentials,
    PasskeyAuthenticator? passkeyAuthenticator,
    SingleSignOn? singleSignOn,
  }) : passkeyCredentials = passkeyCredentials ?? platformPasskeyCredentials(),
       passkeyAuthenticator =
           passkeyAuthenticator ?? PasskeyAuthenticator.platform,
       singleSignOn =
           singleSignOn ??
           SingleSignOn(
             negotiator: platformNegotiator(spn: deploymentConfig?.spn),
             when: deploymentConfig?.negotiate ?? SignInByTicket.auto,
           ),
       _defaultPollInterval = pollInterval,
       _defaultLimits = limits,
       _client = client ?? http.Client() {
    if (demo) {
      runs = [
        RunSummary(
          operationId: 'G',
          missionId: 'mission-007',
          runId: 'preview-run-007',
          state: 'working',
          sequence: 18,
          updatedAt: _demoNow() - 90,
          stationId: 'station-control-01',
          agent: 'technical-officer',
        ),
        RunSummary(
          operationId: 'A',
          missionId: 'mission-016',
          runId: 'preview-run-008',
          state: 'stalled',
          attention: Attention.worthALook,
          sequence: 7,
          updatedAt: _demoNow() - 1320,
          exposure: const ['tool:WebFetch'],
          stationId: 'station-control-01',
          agent: 'technical-officer',
        ),
        RunSummary(
          operationId: 'G',
          missionId: 'mission-021',
          runId: 'preview-run-021',
          state: 'done',
          sequence: 32,
          updatedAt: _demoNow() - 86400,
          stationId: 'station-control-01',
        ),
        // What the page shows in each group: a Run held on green ink with its request, one that
        // verifies and waits for a decision, one failed, two going on and one queued, one done.
        RunSummary(
          operationId: 'G',
          missionId: 'mission-010',
          runId: '4f1c09d2-preview-run-010',
          state: 'blocked',
          reason: 'green-ink',
          attention: Attention.needsPerson,
          sequence: 9,
          updatedAt: _demoNow() - 420,
          stationId: 'station-control-01',
          agent: 'quill',
        ),
        RunSummary(
          operationId: 'L',
          missionId: 'mission-011',
          runId: '7be2a410-preview-run-011',
          state: 'verifying',
          attention: Attention.needsPerson,
          sequence: 12,
          updatedAt: _demoNow() - 540,
          stationId: 'station-remote-02',
          agent: 'marlow',
        ),
        RunSummary(
          operationId: 'A',
          missionId: 'mission-012',
          runId: 'c93d58e1-preview-run-012',
          state: 'failed',
          attention: Attention.worthALook,
          sequence: 14,
          updatedAt: _demoNow() - 7300,
          stationId: 'station-control-01',
          agent: 'quill',
        ),
        RunSummary(
          operationId: 'A',
          missionId: 'mission-013',
          runId: '1a6f7c33-preview-run-013',
          state: 'working',
          sequence: 3,
          updatedAt: _demoNow() - 120,
          stationId: 'station-control-01',
          agent: 'technical-officer',
        ),
        RunSummary(
          operationId: 'L',
          missionId: 'mission-014',
          runId: 'e07b9d25-preview-run-014',
          state: 'queued',
          sequence: 1,
          updatedAt: _demoNow() - 30,
          agent: 'marlow',
        ),
        RunSummary(
          operationId: 'G',
          missionId: 'mission-015',
          runId: '58d1c4aa-preview-run-015',
          state: 'done',
          sequence: 21,
          updatedAt: _demoNow() - 7200,
          stationId: 'station-control-01',
          agent: 'quill',
        ),
      ];
      missionHandles = const {
        ('G', 'mission-007'): 'flaky-login-test',
        ('G', 'mission-010'): 'release-2-4',
        ('L', 'mission-011'): 'close-november',
        ('A', 'mission-012'): 'hero-refresh',
        ('A', 'mission-013'): 'es-translations',
        ('L', 'mission-014'): 'tax-table-2027',
        ('G', 'mission-015'): 'deps-weekly',
        ('A', 'mission-016'): 'image-cdn',
        ('G', 'mission-021'): 'api-docs',
      };
      missionBriefs = const [
        MissionBriefSummary(
          operationId: 'G',
          missionId: 'mission-007',
          name: 'Review the requested change',
          prompt: 'Review the requested change and report findings.',
          agentId: 'technical-officer',
          roleId: 'case-officer',
          handlerProvider: 'claude',
          terminalProvider: 'pty',
          workingDirectory: 'C:/operations/field',
          model: 'claude-sonnet',
          effort: 'high',
          environmentKeys: ['AI6_MISSION_ID'],
          stationId: 'station-control-01',
          theaterId: 'local',
          origin: BriefOrigin(
            origin: 'operator',
            principal: 'demo-operator',
            receivedBy: 'universal-exports',
          ),
        ),
      ];
      missionRuns = const {
        ('G', 'mission-007'): [
          MissionRunSummary(
            number: 1,
            station: 'station-remote-02',
            theater: 'local',
            status: 'lost',
            lost:
                'Station "station-remote-02" went dark with Theater "local"; '
                'its harness ran on that Station\'s own host',
            checkpointBranch: 'mission-007-review',
          ),
          MissionRunSummary(
            number: 2,
            station: 'station-control-01',
            theater: 'local',
            status: 'active',
          ),
        ],
      };
      auditEntries = [
        AuditEntrySummary(
          id: 'preview-audit-001',
          actor: 'operator-007',
          action: 'mission.create.requested',
          operation: 'G',
          target: 'oo--mission-007',
          at: _demoNow() - 600,
        ),
      ];
      userSession = const UserSessionSummary(
        personId: 'preview-operator',
        name: 'preview-operator',
        displayName: 'Preview Operator',
        groups: ['preview'],
        expiresAt: 0,
        operations: [
          UserOperationAccess(
            operationId: 'G',
            name: 'harbor',
            actions: [
              'mission.read',
              'mission.control',
              'run.read',
              'audit.read',
              'agent.read',
            ],
          ),
          UserOperationAccess(
            operationId: 'L',
            name: 'ledger',
            actions: ['mission.read', 'run.read'],
          ),
          UserOperationAccess(
            operationId: 'A',
            name: 'atlas',
            actions: ['mission.read', 'run.read'],
          ),
        ],
        stations: [
          UserStationAccess(
            stationId: 'station-control-01',
            actions: ['station.read', 'station.configure', 'station.enroll'],
          ),
        ],
        globalActions: ['assistant.own_agent'],
        moneypenny: true,
      );
      _demoAgentLinks = [
        AgentLink(
          linkId: 'demo-link-1',
          personId: 'preview-operator',
          label: 'work-laptop',
          peerId: 'sha256:a1b2c3d4e5f60718293a4b5c6d7e8f90112233445566778899aabbccddeeff00',
          createdAt: _demoNow() - 7200,
          pending: false,
          confirmedAt: _demoNow() - 7100,
          lastSeen: _demoNow() - 1800,
          connected: true,
          tools: true,
        ),
        AgentLink(
          linkId: 'demo-link-2',
          personId: 'preview-operator',
          label: 'home-desktop',
          peerId: 'sha256:11223344556677889900aabbccddeeff00112233445566778899aabbccddeeff',
          createdAt: _demoNow() - 90,
          pending: true,
          connected: true,
          tools: false,
        ),
        AgentLink(
          linkId: 'demo-link-3',
          personId: 'preview-operator',
          label: 'ci-runner-box',
          peerId: 'sha256:deadbeefcafebabe00112233445566778899aabbccddeeff0011223344556677',
          createdAt: _demoNow() - 86400,
          pending: false,
          confirmedAt: _demoNow() - 86300,
          lastSeen: _demoNow() - 3600,
          connected: false,
          tools: false,
        ),
      ];
      stationBoard = StationBoardSummary(
        headquartersStation: 'station-control-01',
        stations: [
          StationSummary(
            stationId: 'station-control-01',
            healthy: true,
            headquarters: true,
            sourcePolls: [
              SourcePoll(
                operationId: 'G',
                source: 'jira',
                state: 'ok',
                every: 60,
                lastStarted: _demoNow() - 42,
                lastCompleted: _demoNow() - 41,
                lastOk: _demoNow() - 41,
                cursorUpdated: _demoNow() - 7200,
              ),
            ],
            seen: _demoNow() - 2,
            roles: ['control', 'execution'],
            running: 2,
            capacity: 4,
            operations: ['G', 'A'],
            headOfStation: StationLogReport(
              at: _demoNow().round() - 600,
              agent: '007',
              summary:
                  '# Chief of Station report\n\nTheaters are ready. Tracked as OPS-12 and '
                  'acme/demo#12, continuing mission-007.',
            ),
            resources: HostResources(
              sampledAt: _demoNow().round() - 8,
              cpus: 8,
              cpuPercent: 20,
              load1m: 1.2,
              memoryTotalMb: 16384,
              memoryAvailableMb: 10240,
            ),
            theaters: [
              TheaterSummary(id: 'local', access: 'local'),
              TheaterSummary(
                id: 'build-box',
                access: 'ssh',
                host: 'build.example.net',
                labels: {'os': 'linux'},
              ),
            ],
          ),
          StationSummary(
            stationId: 'station-remote-02',
            healthy: false,
            headquarters: false,
            seen: _demoNow() - 2,
            roles: ['execution'],
            running: 0,
            capacity: 4,
            operations: ['L'],
          ),
        ],
      );
      heldBriefs = _demoHeldBriefs('G');
      missionProposals = _demoMissionProposals;
      greenInkRequests = _demoGreenInk();
      attention = _demoAttention();
      for (final source in BoardSource.values) {
        _freshness[source] = OoFreshness.live;
        _lastGood[source] = ooClock();
      }
      loading = false;
      return;
    }
    unawaited(refresh());
    _startPolling();
  }

  void _startPolling() {
    _poll?.cancel();
    final page = _cadence?.page ?? OoPage.overview;
    final every = pollInterval;
    _cadence = every == null
        ? null
        : (BoardCadence(every: every, settings: limits.refresh)
            ..page = page
            ..visible = visible);
    _poll = every == null ? null : Timer.periodic(every, (_) => _tick());
  }

  @override
  final Uri apiOrigin;
  final bool demo;

  /// How often the board reads again; `null` reads only when asked.
  Duration? get pollInterval =>
      _personalConfig == null ? _defaultPollInterval : limits.refresh.runs;
  final Duration? _defaultPollInterval;

  /// `ai6.cfg`'s refresh, control, page, terminal and input settings.
  OoLimits get limits => _personalConfig?.limits ?? _defaultLimits;

  /// The open Runs' terminals, kept while a view of each is open.
  final openRuns = OpenRuns();

  /// The size of the terminal's text: what the person chose last, else `[oo.terminal] font_size`.
  double get terminalFontSize =>
      _chosenFontSize ?? limits.terminal.fontSize.toDouble();
  double? _chosenFontSize;

  /// Takes the person's size at once and stores it with their settings.
  void setTerminalFontSize(double size) {
    final whole = size.round();
    if (whole == terminalFontSize) return;
    _chosenFontSize = whole.toDouble();
    notifyListeners();
    if (deploymentConfig != null && accessToken != null) {
      _storeChoice({
        'terminal': {'font_size': whole},
      });
    }
  }

  final OoLimits _defaultLimits;

  /// The public configuration at startup. The signed-in person's record takes over when available.
  final OoConfig? deploymentConfig;
  final AppearancePreferences? appearance;
  final ChatPreferences? chatPreferences;
  OoConfig? _personalConfig;

  ChatSettings? get personalChatSettings =>
      (_personalConfig ?? deploymentConfig)?.chat;
  bool get personalPreferencesReady =>
      deploymentConfig == null || _preferencesReady;

  /// The notices of this board's sign-in, made when first asked for and closed with the board.
  AwayNotices get away => _away ??= AwayNotices(this);
  AwayNotices? _away;

  /// Withdraws every notice and lets go of the platform's notifier.
  void closeNotices() => _away?.dispose();

  @override
  String? get noticePerson =>
      demo || accessToken == null ? null : userSession?.personId;

  @override
  bool get noticeApprovals =>
      (_personalConfig ?? deploymentConfig)?.notices.approvals ?? false;

  @override
  bool get noticeAnswers =>
      (_personalConfig ?? deploymentConfig)?.notices.answers ?? false;

  @override
  Set<String> get approvalsWaiting {
    final now = ooClock().millisecondsSinceEpoch / 1000;
    return {
      for (final request in greenInkRequests)
        if (!request.question &&
            request.awaiting == 'person' &&
            request.expiresAt > now &&
            canDecideGreenInk(request.operationId))
          '${request.operationId}/${request.id}',
    };
  }

  String? terminalRuntimeError;

  /// Completes once the module the terminals and forms need has loaded or failed; a sign-in waits
  /// for it so that nothing drawn after it finds the module missing.
  Future<void> runtimeReady = Future<void>.value();

  /// Follows the module's load: its error, if any, becomes [terminalRuntimeError].
  void followRuntime(Future<String?> loading) {
    runtimeReady = loading.then((error) {
      if (error == null) return;
      terminalRuntimeError = error;
      notifyListeners();
    });
  }

  /// Opens the channel to Moneypenny; without one, her socket on [apiOrigin]. Tests give a
  /// fake one.
  final AssistantChannel Function()? assistantChannel;

  /// Opens the attach socket to a Run; without one, the gateway's. Tests give a fake one.
  final AttachChannel Function()? attachChannel;

  /// Opens the plain socket of a sign-in to a pool account; without one, the gateway's. Tests
  /// give a fake one.
  final Future<BrowserStream> Function()? signInSocket;
  final http.Client _client;
  late final browserLinks = BrowserLinks.forBoard(
    apiOrigin,
    _client,
    () => accessToken,
    () => limits.terminal.connectTimeout,
  );

  /// This person's sign-ins to pool accounts.
  late final accountSignIns = AccountSignIns(
    read: loadAccountOffers,
    open: _openAccountSignIn,
    token: () => accessToken,
    retryDelay: () => limits.terminal.retryDelay,
    retryMaxDelay: () => limits.terminal.retryMaxDelay,
  );
  Timer? _poll;

  /// What the timer reads and when; null with no [pollInterval].
  BoardCadence? _cadence;

  /// Whether the timer's last read is still out: a slow link gets no second one on top.
  bool _reading = false;

  /// Whether the tab or window can be seen; hidden, the board and the pages' own timers back
  /// off (`[refresh] hidden`).
  @override
  bool visible = true;
  List<RunSummary> runs = const [];
  List<MissionBriefSummary> missionBriefs = const [];

  /// Every run at each Mission, by (Operation, Mission), first first.
  Map<(String, String), List<MissionRunSummary>> missionRuns = const {};

  /// What each Mission is called now, by (Operation, Mission UID).
  Map<(String, String), String> missionHandles = const {};

  /// Tokens each Mission's conversation holds, an estimate, for the Missions that report one.
  Map<(String, String), int> missionConversation = const {};

  /// Where each Mission with no Run stands, by (Operation, Mission UID): queued, waiting,
  /// retrying a start, or failed before one.
  Map<(String, String), PendingMission> missionPending = const {};

  /// How each Mission's filed brief stands, by (Operation, Mission UID), for the Missions the
  /// Registry holds a brief for.
  Map<(String, String), MissionDisposition> missionDispositions = const {};

  /// What each Mission's stopped Run waits for, by (Operation, Mission UID): a check, or the end of
  /// a limit.
  Map<(String, String), MissionWait> missionWaits = const {};

  /// The Missions the board lists: those with a Run, then those with none yet.
  List<MissionGroup> missionGroups() {
    final started = [
      for (final group in groupMissions(runs))
        group.standing(
          missionDispositions[(group.operationId, group.missionId)],
          missionWaits[(group.operationId, group.missionId)],
        ),
    ];
    final seen = {
      for (final group in started) (group.operationId, group.missionId),
    };
    final waiting = [
      for (final entry in missionPending.entries)
        if (!seen.contains(entry.key))
          MissionGroup(
            operationId: entry.key.$1,
            missionId: entry.key.$2,
            runs: const [],
            pending: entry.value,
            disposition: missionDispositions[entry.key],
          ),
    ];
    if (waiting.isEmpty) return started;
    return sortedMissionGroups([...started, ...waiting]);
  }

  List<AuditEntrySummary> auditEntries = const [];

  /// The briefs vetting holds, in the Operations whose held briefs this account may review.
  List<HeldBriefSummary> heldBriefs = const [];

  /// The Mission proposals waiting for a decision, in the Operations where this account may
  /// decide them; read at most every `ai6.cfg`'s `[oo.refresh] slow`, not with each refresh.
  List<MissionProposalSummary> missionProposals = const [];

  /// The Runs page's list as this person last had it with no Run open (`runsListRoute`).
  OoRoute? runsList;

  /// The green ink requests waiting for a decision, in the Operations where this account may
  /// decide them; read at most every `[refresh] slow`.
  List<GreenInkRequestSummary> greenInkRequests = const [];

  /// What needs the person, as the gateway derived it for this page and for Moneypenny alike;
  /// null until it has been read.
  AttentionSummary? attention;
  DateTime? _slowAt;

  final _freshness = <BoardSource, OoFreshness>{
    for (final source in BoardSource.values) source: OoFreshness.loading,
  };
  final _lastGood = <BoardSource, DateTime>{};
  final _unread = <BoardSource, Map<String, String>>{};

  /// The Operations whose last read of [source] failed while others answered, each with why.
  Map<String, String> unreadOperations(BoardSource source) =>
      _unread[source] ?? const {};

  /// How current what the board holds from [source] is.
  OoFreshness freshness(BoardSource source) => _freshness[source]!;

  /// When [source] was last read successfully; `null` before it was.
  DateTime? lastUpdated(BoardSource source) => _lastGood[source];

  /// Whether the gateway refused the person's profile (403): the sign-in stands, and nothing
  /// read before it is held or taken in until the profile is read again with a 200.
  bool get accessRefused =>
      freshness(BoardSource.profile) == OoFreshness.noAccess;

  /// Whether what a read begun under [token] brings back may still be taken in.
  bool _takes(String token) => accessToken == token && !accessRefused;

  /// Whether the gateway answered nothing usable to the last read of the board, so what is
  /// shown is the last it said.
  bool get unreachable => switch (freshness(BoardSource.board)) {
    OoFreshness.stale || OoFreshness.unavailable => true,
    _ => false,
  };

  /// The sources whose state does not let the board say "nothing" about what they cover:
  /// anything not read and current.
  List<BoardSource> gaps(Iterable<BoardSource> sources) => [
    for (final source in sources)
      if (freshness(source) != OoFreshness.live) source,
  ];

  void _live(BoardSource source) {
    _freshness[source] = OoFreshness.live;
    _lastGood[source] = ooClock();
  }

  /// A read of [source] failed: its last data stays, marked stale, or it is unavailable when
  /// there never was any; a 403 means the person may not see it, and only a 200 takes that back.
  void _failed(BoardSource source, {bool forbidden = false}) {
    if (forbidden) _lastGood.remove(source);
    _freshness[source] = forbidden || _freshness[source] == OoFreshness.noAccess
        ? OoFreshness.noAccess
        : _lastGood.containsKey(source)
        ? OoFreshness.stale
        : OoFreshness.unavailable;
  }

  /// The controls the person asked for, one per Mission (the latest), in this sign-in only.
  Map<(String, String), PendingControl> requests = const {};

  /// Whether a request for the Mission has not reached its end.
  bool requestInProgress(String operationId, String missionId) =>
      requests[(operationId, missionId)]?.open ?? false;

  /// The requests that have not reached their end, oldest first.
  List<PendingControl> get openRequests => [
    for (final request in requests.values)
      if (request.open) request,
  ];

  void _request(PendingControl request) {
    requests = Map.unmodifiable({
      ...requests,
      (request.operationId, request.missionId): request,
    });
    notifyListeners();
  }

  UserSessionSummary? _userSession;

  /// Who signed in, kept while a refusal holds no profile: sign-out forgets what was theirs.
  String? _personId;
  UserSessionSummary? get userSession => _userSession;
  set userSession(UserSessionSummary? session) {
    if (!setEquals(_searchAccess(_userSession), _searchAccess(session))) {
      _searchEpoch++;
      _loadedAgents.clear();
      _loadedIssues.clear();
      _loadedCharges = const [];
      _loadedReports = const [];
      _agentLinksForbidden = false;
    }
    _userSession = session;
    if (session != null) _personId = session.personId;
    OperationNames.use({
      for (final operation
          in session?.operations ?? const <UserOperationAccess>[])
        operation.operationId: ?operation.name,
    });
  }

  /// Loaded by the corresponding pages. A permission change invalidates cached
  /// results and any in-flight reads under the old permissions.
  int _searchEpoch = 0;
  final _loadedAgents = <String, List<AgentSummary>>{};
  final _loadedIssues = <(String, String), List<String>>{};
  List<ChargeSummary> _loadedCharges = const [];
  List<ReportSummary> _loadedReports = const [];

  static Set<(String, String, String)> _searchAccess(
    UserSessionSummary? session,
  ) => {
    if (session != null) ...{
      ('person', session.personId, ''),
      for (final group in session.groups) ('group', group, ''),
      for (final op in session.operations) ...{
        for (final action in op.actions) ('operation', op.operationId, action),
        for (final compartment in op.compartments)
          ('compartment', op.operationId, compartment),
      },
      for (final station in session.stations)
        for (final action in station.actions)
          ('station', station.stationId, action),
      for (final action in session.reports) ('reports', action, ''),
      for (final action in session.config['charges'] ?? const <String>[])
        ('charges', action, ''),
      for (final action in session.globalActions) ('global', action, ''),
    },
  };

  Iterable<(String, AgentSummary)> get loadedAgents sync* {
    for (final operation in agentOperations) {
      for (final agent
          in demo
              ? _demoAgents
              : _loadedAgents[operation] ?? const <AgentSummary>[]) {
        yield (operation, agent);
      }
    }
  }

  List<ChargeSummary> get loadedCharges => demo ? _demoCharges : _loadedCharges;
  List<ReportSummary> get loadedReports =>
      demo ? _demoReports.reports : _loadedReports;

  List<String> loadedIssueKeys(String operation, String mission) =>
      _loadedIssues[(operation, mission)] ?? const [];

  StationBoardSummary stationBoard = const StationBoardSummary(
    headquartersStation: null,
    stations: [],
  );
  String? error;
  String? loginError;

  /// The sign-in that has passed its first step and waits for the next, as the gateway named it.
  String? pendingSignIn;

  /// What the waiting sign-in may be given next: `totp`, `recovery_code`.
  List<String> pendingMethods = const [];

  /// When the waiting sign-in runs out, by the gateway's own count of seconds.
  DateTime? pendingEnds;

  String? accessToken;

  /// Whether the app is asking the gateway to resume a sign-in, so nothing asks for a password
  /// yet.
  bool resuming = false;

  /// Where the token is kept between starts; null keeps it in memory alone.
  final TokenStore? tokenStore;

  /// Goes back to asking for the gateway's address; null where the address is not the person's
  /// to choose.
  final VoidCallback? changeGateway;

  /// When [accessToken] stops being accepted and when renewing it stops, Unix seconds, as the
  /// gateway last said; with no end, renewing never stops.
  double? _tokenExpiresAt;
  double? _tokenEndsAt;

  /// The token's next step: its renewal, or telling the person once nothing can move it. It
  /// does not rest on the board's poll, which `ai6.cfg` may turn off.
  Timer? _tokenTimer;

  /// When the sign-in ends, from the moment the person is told until they dismiss it.
  DateTime? signInEnding;

  /// Whether any input reached the app since the token was last renewed. A renewal due with
  /// none asks the person first ([idleEnds]); signing in counts as input.
  bool _active = false;

  /// While the "Stay signed in?" question is up: when the sign-in ends if nobody answers.
  DateTime? idleEnds;

  /// Signs out at [idleEnds].
  Timer? _idleTimer;

  /// When the gateway's idle limit ends the token, or the token's end when it has none.
  DateTime? _idleDeadline;

  bool loading = true;

  /// The look and mode in force before a default of the app's: the person's, else the deployment's.
  AppearanceChoice get look => _look;
  AppearanceChoice _look;

  /// What draws the app in [look] and [backdrop], for each of its windows.
  OoAppearance get looks => _looks ??= OoAppearance(
    choice: _look,
    wallpaper: backdrop,
    onChosen: _keepLook,
  );
  OoAppearance? _looks;

  /// Whether the look's wallpaper is painted where one may be.
  bool backdrop;

  static const _ooPreferencesPath = '/v1/user/oo-preferences';
  static const _ooPreferencesTimeout = Duration(seconds: 10);
  Future<void> _preferenceWrites = Future.value();
  String? _editorVersion;

  /// What the record last read holds that this version cannot read, which every save sends back.
  Map<String, Object?> _unreadPreferences = const {};
  String? appearanceError;
  bool _preferencesReady = false;

  Future<({Map<String, Object?>? settings, String? version})>
  _readOoPreferences() async {
    final token = accessToken;
    if (token == null) throw StateError('Sign in to read your settings.');
    final response = await _client
        .get(
          apiOrigin.resolve(_ooPreferencesPath),
          headers: {'authorization': 'Bearer $token'},
        )
        .timeout(_ooPreferencesTimeout);
    if (accessToken != token) throw StateError('Sign-in changed.');
    if (response.statusCode != 200) {
      throw StateError(
        'The gateway could not load your settings (${response.statusCode}).',
      );
    }
    return _preferencesAnswer(response);
  }

  Future<({Map<String, Object?>? settings, String? version})>
  _replaceOoPreferences(
    Map<String, Object?> settings,
    String? version,
    String token,
  ) async {
    if (accessToken != token) throw StateError('Sign-in changed.');
    final effective = _readPersonalConfig(settings);
    // The gateway also validates a record independently of a device's deployment defaults.
    // Keep the effective chat limits with a choice that needs them to remain valid there.
    if (settings['chat'] case final Map written) {
      const defaults = ChatSettings();
      final min = written['min_width'] == null
          ? defaults.minWidth
          : effective.chat.minWidth;
      final max = written['max_width'] == null
          ? defaults.maxWidth
          : effective.chat.maxWidth;
      final width = written['width'] == null
          ? defaults.width
          : effective.chat.width;
      if (width < min || width > max) {
        settings = OoSchema.overlay(settings, {
          'chat': {
            'min_width': effective.chat.minWidth,
            'max_width': effective.chat.maxWidth,
            'width': effective.chat.width,
          },
        });
      }
    }
    final response = await _client
        .put(
          apiOrigin.resolve(_ooPreferencesPath),
          headers: {
            'authorization': 'Bearer $token',
            'content-type': 'application/json',
            // A gateway of the previous version sends no version and saves unconditionally.
            'if-match': ?version,
          },
          body: serde.render(OoSchema.overlay(_unreadPreferences, settings)),
        )
        .timeout(_ooPreferencesTimeout);
    if (accessToken != token) throw StateError('Sign-in changed.');
    if (response.statusCode == 412) throw const OoPreferencesChanged();
    if (response.statusCode != 200) {
      final reason = response.statusCode == 400 && response.body.length < 512
          ? response.body
          : 'The gateway refused your settings (${response.statusCode}).';
      throw FormatException(reason);
    }
    return _preferencesAnswer(response);
  }

  @override
  Future<DraftPlacement?> placement(String operationId) async {
    try {
      final preview = await loadPlacementPreview(operationId);
      final best = preview.choices.firstOrNull;
      return DraftPlacement(
        best: best == null
            ? null
            : '${best.station} · ${best.theater} · Agent ${best.agent}',
        reasons: [
          for (final rejection in preview.rejections)
            '${rejection.subject.isEmpty ? 'Any' : rejection.subject}: '
                '${localTimes(rejection.reason)}',
        ],
      );
    } on Object {
      // A preview this account may not read, or that failed, is left out of the card.
      return null;
    }
  }

  @override
  MissionStanding? standing(String operationId, String missionId) {
    for (final group in missionGroups()) {
      if (group.operationId == operationId && group.missionId == missionId) {
        return MissionStanding(group.state, reason: group.reason);
      }
    }
    return null;
  }

  @override
  Future<String?> finalReport(String operationId, String missionId) async =>
      (await loadLatestRun(operationId, missionId))?.finalReport;

  /// The latest control asked for each Mission, by Operation and Mission ID.
  Map<(String, String), ControlStatusSummary> controls = const {};
  int _controlSerial = 0;

  /// The attention summary of the preview data, in the gateway's shape.
  static AttentionSummary _demoAttention() {
    final now = _demoNow();
    AttentionEntry entry(
      String id,
      String kind,
      String title,
      String scope,
      Map<String, Object> route, {
      AttentionCondition condition = AttentionCondition.current,
      Attention attention = Attention.worthALook,
      String? detail,
      String? runId,
      double? since,
    }) => AttentionEntry(
      id: id,
      kind: kind,
      condition: condition,
      attention: attention,
      entityKind: runId == null ? null : 'run',
      entityId: runId,
      title: title,
      detail: detail,
      scope: scope,
      checkedAt: now,
      since: since,
      route: OoRoute.fromJson(route),
    );
    return AttentionSummary(
      checkedAt: now,
      scopeLabel: 'All accessible Operations',
      headline: '',
      complete: true,
      coverage: const [],
      items: [
        entry(
          'station_dark:station-remote-02',
          'station_dark',
          'Station station-remote-02 has gone dark',
          'station:station-remote-02',
          {'page': 'stations', 'station_id': 'station-remote-02'},
          since: now - 900,
        ),
        entry(
          'green_ink:G:green-ink-preview',
          'green_ink',
          'quill waits for green ink to push origin:refs/heads/release/2.4 in '
              'Operation harbor',
          'operation:G',
          {
            'page': 'green_ink',
            'operation_id': 'G',
            'request_id': 'green-ink-preview',
          },
          attention: Attention.needsPerson,
          runId: '4f1c09d2-preview-run-010',
          since: now - 420,
        ),
        entry(
          'green_ink:L:green-ink-preview-question',
          'green_ink',
          'marlow asks if November is closed in Operation ledger',
          'operation:L',
          {
            'page': 'green_ink',
            'operation_id': 'L',
            'request_id': 'green-ink-preview-question',
          },
          attention: Attention.needsPerson,
          runId: '7be2a410-preview-run-011',
          since: now - 540,
        ),
        entry(
          'blocked_run:A:preview-run-008',
          'blocked_run',
          'Run preview-run-008 of Mission image-cdn is stalled',
          'operation:A',
          {'page': 'runs', 'operation_id': 'A', 'run_id': 'preview-run-008'},
          detail: 'No word from its Station for 22 min',
          runId: 'preview-run-008',
          since: now - 1320,
        ),
        entry(
          'blocked_run:A:preview-run-012',
          'blocked_run',
          'Run c93d58e1 of Mission hero-refresh failed',
          'operation:A',
          {
            'page': 'runs',
            'operation_id': 'A',
            'run_id': 'c93d58e1-preview-run-012',
          },
          detail: 'Tests failed three times',
          runId: 'c93d58e1-preview-run-012',
          since: now - 7300,
        ),
        entry(
          'held_brief:G:source_github--org_repo_7',
          'held_brief',
          'Brief "Resolve github item org/repo#7" is held for review in '
              'Operation harbor',
          'operation:G',
          {
            'page': 'briefings',
            'tab': 'held',
            'operation_id': 'G',
            'item_id': 'source_github--org_repo_7',
          },
          attention: Attention.needsPerson,
          since: now - 3000,
        ),
        entry(
          'mission_proposal:G:proposal-preview-001',
          'mission_proposal',
          'Mission proposal "Review the role catalog" waits for a decision in '
              'Operation harbor',
          'operation:G',
          {
            'page': 'briefings',
            'tab': 'proposals',
            'operation_id': 'G',
            'item_id': 'proposal-preview-001',
          },
          attention: Attention.needsPerson,
          since: now - 1200,
        ),
        entry(
          'assistant_proposal:assistant-preview-001',
          'assistant_proposal',
          'An assistant outside AI6 proposes: Queue a Mission in Operation harbor',
          'person',
          {'page': 'tasks'},
          attention: Attention.needsPerson,
          since: now - 600,
        ),
        entry(
          'config_refused:station-control-01:78',
          'config_refused',
          'Station station-control-01 refused a configuration (revision 78)',
          'station:station-control-01',
          {
            'page': 'stations',
            'station_id': 'station-control-01',
            'tab': 'settings',
          },
          condition: AttentionCondition.historical,
          detail:
              'configuration revision 78: the roster does not parse (the '
              'Station now runs revision 79 and reports no refusal)',
          since: now - 7200,
        ),
      ],
    );
  }

  static List<MissionProposalSummary> get _demoMissionProposals => [
    MissionProposalSummary(
      id: 'proposal-preview-001',
      operationId: 'G',
      parentMissionId: 'mission-007',
      proposerAgentId: 'coordinator-007',
      proposerRunId: 'preview-run-007',
      title: 'Review the role catalog',
      body: 'Report which roles have no qualified Agent.',
      role: 'analyst',
      tags: ['configuration', 'review'],
      priority: 2,
      createdAt: _demoNow() - 1200,
      vetting: const [],
    ),
  ];

  Future<List<MissionProposalSummary>> loadMissionProposals(
    String operationId,
  ) async {
    if (demo) return _demoMissionProposals;
    final token = accessToken;
    if (token == null) {
      throw StateError('Sign in before reviewing Mission proposals.');
    }
    final response = await _client.get(
      apiOrigin.resolve(
        '/v1/user/operations/${Uri.encodeComponent(operationId)}/mission-proposals',
      ),
      headers: {'authorization': 'Bearer $token'},
    );
    if (response.statusCode != 200) {
      throw GatewayRefused(
        response.statusCode,
        'The gateway refused Mission proposals.',
      );
    }
    return (jsonDecode(response.body) as List<dynamic>)
        .map(
          (proposal) =>
              MissionProposalSummary.fromJson(proposal as Map<String, dynamic>),
        )
        .toList(growable: false);
  }

  static const _demoMissionIssues = MissionIssuesSummary(
    issues: [
      LinkedIssueSummary(
        issue: 'github:jose-pr/demo#12',
        relation: 'source',
        state: 'active',
        url: 'https://github.com/jose-pr/demo/issues/12',
        title: 'Flaky test on Tuesdays',
        issueState: 'open',
        labels: ['ai6:ready'],
        phase: 'working',
      ),
    ],
    entries: [
      IssueEntrySummary(
        id: 'preview-entry',
        kind: 'status',
        issue: 'github:jose-pr/demo#12',
        state: 'posted',
      ),
    ],
  );

  static String _operationPath(String operationId) =>
      '/v1/user/operations/${Uri.encodeComponent(operationId)}';

  Future<OoDocument> loadBriefDocument(String operationId, String missionId) =>
      loadDocument(
        '${_operationPath(operationId)}/missions/'
        '${Uri.encodeComponent(missionId)}/brief',
      );

  Future<OoDocument> loadGreenInkDocument(String operationId, String id) =>
      loadDocument(
        '${_operationPath(operationId)}/green-ink/'
        '${Uri.encodeComponent(id)}/document',
      );

  Future<OoDocument> loadHeldBriefDocument(String operationId, String key) =>
      loadDocument(
        '${_operationPath(operationId)}/held-briefs/'
        '${Uri.encodeComponent(key)}/document',
      );

  /// One Run's report as a document: its record in the frontmatter, its Agent's last message as
  /// the body (data, never instructions).
  Future<OoDocument> loadRunDocument(
    String operationId,
    String missionId,
    String runId,
  ) => loadDocument(
    '${_operationPath(operationId)}/missions/'
    '${Uri.encodeComponent(missionId)}/runs/'
    '${Uri.encodeComponent(runId)}/document',
  );

  Future<OoDocument> loadReviewsDocument(
    String operationId,
    String missionId,
  ) => loadDocument(
    '${_operationPath(operationId)}/missions/'
    '${Uri.encodeComponent(missionId)}/reviews/document',
  );

  /// The issues a Mission is linked to and what it posted.
  Future<MissionIssuesSummary> loadMissionIssues(
    String operationId,
    String missionId,
  ) async {
    final key = (operationId, missionId);
    if (demo) {
      _loadedIssues[key] = [
        for (final issue in _demoMissionIssues.issues) issue.issue,
      ];
      return _demoMissionIssues;
    }
    final epoch = _searchEpoch;
    final response = await _userRequest(
      'GET',
      _missionIssuesPath(operationId, missionId),
    );
    if (epoch == _searchEpoch &&
        (response.statusCode == 403 || response.statusCode == 404)) {
      _loadedIssues.remove(key);
    }
    if (response.statusCode == 404) return const MissionIssuesSummary();
    if (response.statusCode != 200) {
      throw GatewayRefused(
        response.statusCode,
        'The gateway refused the linked issues.',
      );
    }
    final issues = MissionIssuesSummary.fromJson(
      jsonDecode(response.body) as Map<String, dynamic>,
    );
    if (epoch == _searchEpoch) {
      _loadedIssues[key] = [for (final issue in issues.issues) issue.issue];
    }
    return issues;
  }

  /// A link to one of the person's pages (`POST /v1/user/pages/{id}/open`): where to open it
  /// outside the app and when it stops working; with [network] `none`, a link whose page can
  /// reach nothing but its own files; with [handoff] `false`, the plain address.
  @override
  Future<PageLink> open(
    String id, {
    String? network,
    bool handoff = true,
  }) async {
    if (demo) throw StateError('Pages are unavailable in preview.');
    final response = await _userRequest(
      'POST',
      '/v1/user/pages/${Uri.encodeComponent(id)}/open',
      body: {'network': ?network, if (!handoff) 'handoff': false},
    );
    if (response.statusCode != 200) {
      throw GatewayRefused(
        response.statusCode,
        'The gateway refused the page link.',
      );
    }
    final body = jsonDecode(response.body) as Map<String, dynamic>;
    return PageLink(
      Uri.parse(body['url'] as String),
      (body['expires_at'] as num).toDouble(),
    );
  }

  /// A live report's surface and the feeds it reads
  /// (`GET /v1/user/pages/{id}/surface`).
  @override
  Future<LiveReport> liveReport(String id) async => LiveReport.fromJson(
    await _readObject(
      '/v1/user/pages/${Uri.encodeComponent(id)}/surface',
      'the live report',
    ),
  );

  /// One feed of a live report, read by the gateway as the person
  /// (`GET /v1/user/pages/{id}/feeds/{name}`): the data, or the gateway's refusal.
  @override
  Future<FeedRead> readFeed(String id, String name) async {
    if (demo) throw StateError('Pages are unavailable in preview.');
    final response = await _userRequest(
      'GET',
      '/v1/user/pages/${Uri.encodeComponent(id)}/feeds/${Uri.encodeComponent(name)}',
    );
    final body = response.body.isEmpty ? null : jsonDecode(response.body);
    if (response.statusCode == 200 && body is Map) {
      return FeedData(body['data'], (body['at'] as num?)?.toDouble() ?? 0);
    }
    final reason = body is Map ? body['error'] : null;
    return FeedRefused(
      response.statusCode,
      reason is String ? reason : 'The gateway refused the read.',
      needsAllowing: body is Map && body['confirm'] == true,
    );
  }

  /// Lets a live report's feeds read the person's data
  /// (`POST /v1/user/pages/{id}/feeds/allow`).
  @override
  Future<void> allowFeeds(String id) async {
    if (demo) throw StateError('Pages are unavailable in preview.');
    final response = await _userRequest(
      'POST',
      '/v1/user/pages/${Uri.encodeComponent(id)}/feeds/allow',
    );
    if (response.statusCode != 204) {
      throw GatewayRefused(
        response.statusCode,
        'The gateway refused to allow the feeds.',
      );
    }
  }

  /// Keeps one of the person's pages with no expiry, or lets it expire in a day.
  @override
  Future<void> remember(String id, {required bool remember}) async {
    if (demo) throw StateError('Pages are unavailable in preview.');
    final response = await _userRequest(
      'POST',
      '/v1/user/pages/${Uri.encodeComponent(id)}/remember',
      body: {'remember': remember},
    );
    if (response.statusCode != 200) {
      throw GatewayRefused(
        response.statusCode,
        'The gateway refused the page change.',
      );
    }
  }

  /// A JSON object from `GET path`; a refusal carries [what] was refused.
  Future<Map<String, Object?>> _readObject(String path, String what) async {
    if (demo) throw StateError('$what is unavailable in preview.');
    final response = await _userRequest('GET', path);
    if (response.statusCode != 200) {
      throw GatewayRefused(response.statusCode, 'The gateway refused $what.');
    }
    return (jsonDecode(response.body) as Map<String, dynamic>)
        .cast<String, Object?>();
  }

  @override
  Future<Map<String, Object?>> runContext(String operation, String run) =>
      _readObject(
        '/v1/user/operations/${Uri.encodeComponent(operation)}/runs/'
            '${Uri.encodeComponent(run)}/context',
        "the Run's context",
      );

  @override
  Future<Map<String, Object?>> conversationLog(
    String conversation,
  ) => _readObject(
    '/v1/user/assistant/conversations/${Uri.encodeComponent(conversation)}/log',
    "the conversation's log",
  );

  /// What the composer offers after `/` (`GET /v1/user/moneypenny/commands`), with the
  /// harness commands of [conversation] when it is named.
  @override
  Future<List<ChatCommand>> load({String? conversation}) async {
    final query = conversation == null
        ? ''
        : '?conversation=${Uri.encodeQueryComponent(conversation)}';
    final response = await _userRequest(
      'GET',
      '/v1/user/moneypenny/commands$query',
    );
    if (response.statusCode != 200) {
      throw StateError('The gateway refused her commands.');
    }
    final body = jsonDecode(utf8.decode(response.bodyBytes));
    return [
      for (final command
          in (body is Map ? body['commands'] : null) as List? ?? const [])
        ?ChatCommand.fromJson(command),
    ];
  }

  /// An image of the person's conversations with Moneypenny, by its digest
  /// (`GET /v1/user/moneypenny/images/{sha256}`); `null` once it is no longer kept.
  Future<Uint8List?> conversationImage(String sha256) async {
    final response = await _userRequest(
      'GET',
      '/v1/user/moneypenny/images/${Uri.encodeComponent(sha256)}',
    );
    return response.statusCode == 200 ? response.bodyBytes : null;
  }

  @override
  Future<Map<String, Object?>> conversationContext(
    String conversation,
  ) => _readObject(
    '/v1/user/assistant/conversations/${Uri.encodeComponent(conversation)}/context',
    "the conversation's context",
  );

  @override
  Future<List<Map<String, Object?>>> conversations({
    String? person,
    bool everyone = false,
  }) async {
    final query = everyone
        ? '?everyone=true'
        : person == null
        ? ''
        : '?person=${Uri.encodeQueryComponent(person)}';
    final listed = await _readObject(
      '/v1/user/assistant/conversations$query',
      'the list of conversations',
    );
    return [
      for (final conversation in listed['conversations'] as List<dynamic>)
        (conversation as Map<String, dynamic>).cast<String, Object?>(),
    ];
  }

  /// The person's own pages, then those shared with them (`GET /v1/user/pages`).
  @override
  Future<List<Map<String, Object?>>> list() async {
    if (demo) throw StateError('Pages are unavailable in preview.');
    final response = await _userRequest('GET', '/v1/user/pages');
    if (response.statusCode != 200) {
      throw GatewayRefused(
        response.statusCode,
        'The gateway refused the list of pages.',
      );
    }
    return [
      for (final page in jsonDecode(response.body) as List<dynamic>)
        (page as Map<String, dynamic>).cast<String, Object?>(),
    ];
  }

  /// Shares one of the person's pages with [subjects] (`PUT /v1/user/pages/{id}/shares`); a
  /// refusal carries the gateway's reason.
  @override
  Future<List<String>> share(String id, List<String> subjects) async {
    if (demo) throw StateError('Pages are unavailable in preview.');
    final response = await _userRequest(
      'PUT',
      '/v1/user/pages/${Uri.encodeComponent(id)}/shares',
      body: {'subjects': subjects},
    );
    final body = response.body.isEmpty ? null : jsonDecode(response.body);
    if (response.statusCode != 200) {
      final reason = body is Map ? body['error'] : null;
      throw GatewayRefused(
        response.statusCode,
        reason is String ? reason : 'The gateway refused to share the page.',
      );
    }
    return [
      for (final share in ((body as Map)['shares'] as List?) ?? const [])
        '$share',
    ];
  }

  /// Gives one of the person's pages a public link, or takes it away
  /// (`PUT /v1/user/pages/{id}/public`); a refusal carries the gateway's reason.
  @override
  Future<String?> setPublic(String id, {required bool on}) async {
    if (demo) throw StateError('Pages are unavailable in preview.');
    final response = await _userRequest(
      'PUT',
      '/v1/user/pages/${Uri.encodeComponent(id)}/public',
      body: {'on': on},
    );
    final body = response.body.isEmpty ? null : jsonDecode(response.body);
    if (response.statusCode != 200) {
      final reason = body is Map ? body['error'] : null;
      throw GatewayRefused(
        response.statusCode,
        reason is String ? reason : 'The gateway refused the public link.',
      );
    }
    return (body as Map)['public_url'] as String?;
  }

  /// The app's link to one of the pages (`#/pages?page_id=ID` on the app's own origin, where
  /// the reverse proxy serves both the app and the API).
  @override
  Uri appLink(String id) => Uri(
    scheme: apiOrigin.scheme,
    host: apiOrigin.host,
    port: apiOrigin.hasPort ? apiOrigin.port : null,
    path: '/',
    fragment: const OoRoute(OoPage.pages).withField('page_id', id).location,
  );

  /// Deletes one of the person's pages.
  @override
  Future<void> delete(String id) async {
    if (demo) throw StateError('Pages are unavailable in preview.');
    final response = await _userRequest(
      'DELETE',
      '/v1/user/pages/${Uri.encodeComponent(id)}',
    );
    if (response.statusCode != 204) {
      throw GatewayRefused(
        response.statusCode,
        'The gateway refused to delete the page.',
      );
    }
  }

  /// The briefs vetting holds in an Operation, oldest first.
  Future<List<HeldBriefSummary>> loadHeldBriefs(String operationId) async {
    if (demo) return _demoHeldBriefs(operationId);
    final response = await _userRequest(
      'GET',
      '/v1/user/operations/${Uri.encodeComponent(operationId)}/held-briefs',
    );
    if (response.statusCode != 200) {
      throw GatewayRefused(
        response.statusCode,
        'The gateway refused the held briefs.',
      );
    }
    return [
      for (final held in jsonDecode(response.body) as List<dynamic>)
        HeldBriefSummary.fromJson(held as Map<String, dynamic>),
    ];
  }

  /// Every charge this account may see: its Run's state, who keeps it and where it runs.
  Future<List<ChargeSummary>> loadCharges() async {
    if (demo) return _demoCharges;
    final epoch = _searchEpoch;
    final response = await _userRequest('GET', '/v1/user/charges');
    if (response.statusCode != 200) {
      if (epoch == _searchEpoch && response.statusCode == 403) {
        _loadedCharges = const [];
      }
      throw GatewayRefused(
        response.statusCode,
        'The gateway refused the Charges list.',
      );
    }
    final charges = [
      for (final charge in jsonDecode(response.body) as List<dynamic>)
        ChargeSummary.fromJson(charge as Map<String, dynamic>),
    ];
    if (epoch == _searchEpoch) _loadedCharges = List.unmodifiable(charges);
    return charges;
  }

  /// One charge with its logbook, for a person who may converse with it.
  Future<ChargeSummary> loadCharge(String scope) async {
    if (demo) {
      return _demoCharges.firstWhere((charge) => charge.scope == scope);
    }
    final response = await _userRequest(
      'GET',
      '/v1/user/charges/${Uri.encodeComponent(scope)}',
    );
    if (response.statusCode != 200) {
      throw GatewayRefused(
        response.statusCode,
        'The gateway refused the logbook of $scope.',
      );
    }
    return ChargeSummary.fromJson(
      jsonDecode(response.body) as Map<String, dynamic>,
    );
  }

  static const _demoCharges = [
    ChargeSummary(
      scope: 'm',
      agent: 'M',
      handler: 'claude',
      held: true,
      turnsLastHour: 2,
      canConverse: false,
      canInterrupt: false,
      station: 'station-control-01',
    ),
  ];

  /// Every Report of every scope this account reads.
  Future<ReportsListing> loadReports() async {
    if (demo) return _demoReports;
    final epoch = _searchEpoch;
    final sweep = await _sweep<ReportsRead>([
      ...reportScopes,
      // What everyone knows, and what is known of this person: read by whoever signs in.
      'global',
      if (userSession?.personId case final person?) 'person:$person',
    ], (scope) async => [await _readScopeReports(scope)]);
    // What is known in the Operations read through a compartment, and the guides shipped with
    // the build, are found by a search of every scope; a Report the scopes gave is kept as it is.
    final found = await _sweep<ReportsRead>(
      Vocabularies.current.reportKinds.words,
      (kind) async => [
        ReportsRead.fromJson(
          await _reportsCall(
            'GET',
            '/v1/reports?words=&kind=${Uri.encodeQueryComponent(kind)}',
            'what is known as $kind',
          ),
        ),
      ],
    );
    final reports = <String, ReportSummary>{
      for (final read in [...found.items, ...sweep.items])
        for (final report in read.reports) report.id: report,
    };
    final first = sweep.items.firstOrNull;
    final listing = ReportsListing(
      reports: [
        for (final read in sweep.items)
          for (final report in read.reports) ?reports.remove(report.id),
        ...reports.values,
      ],
      priorities: first?.priorities ?? const [],
      classifications: first?.classifications ?? const [],
      handlings: first?.handlings ?? const [],
      unread: {...sweep.unread, ...found.unread},
      refused: sweep.refused,
    );
    if (epoch == _searchEpoch) {
      _loadedReports = List.unmodifiable(listing.reports);
    }
    return listing;
  }

  /// The Reports tied to a Mission, by its UID.
  Future<ReportsRead> loadMissionReports(String missionId) async {
    if (demo) {
      return ReportsRead(
        reports: [
          for (final report in _demoReports.reports)
            if (report.missions.contains(missionId)) report,
        ],
        priorities: _demoReports.priorities,
      );
    }
    return ReportsRead.fromJson(
      await _reportsCall(
        'GET',
        '/v1/reports?mission=${Uri.encodeQueryComponent(missionId)}',
        'the Reports of this Mission',
      ),
    );
  }

  /// One Report as far as this account may see it.
  Future<ReportSummary> loadReport(String id) async {
    if (demo) {
      return _demoReports.reports.firstWhere(
        (report) => report.id == id,
        orElse: () => throw const GatewayRefused(404, 'No such report.'),
      );
    }
    return ReportSummary.fromJson(
      await _reportsCall(
        'GET',
        '/v1/reports/${Uri.encodeComponent(id)}',
        'the report',
      ),
    );
  }

  static final _demoReports = ReportsListing(
    reports: [
      ReportSummary.fromJson(const {
        'id': 'preview-report-001',
        'scope': 'operation:G',
        'sight': 'content',
        'kind': 'finding',
        'severity': 'warning',
        'state': 'open',
        'priority': 'high',
        'untrusted': true,
        'title': 'The release notes name an old version',
        'text': 'The notes in docs/release.md still say 0.3.',
        'filer': {
          'type': 'agent',
          'agent': '007',
          'run': 'run-1',
          'mission': 'mission-007',
        },
        'source': 'agent:007',
        'reliability': 'F',
        'links': [
          {'kind': 'mission', 'id': 'mission-007'},
        ],
        'created': 1700000000.0,
        'updated': 1700000000.0,
      }),
    ],
    priorities: const ['critical', 'high', 'normal', 'low'],
    classifications: const ['unclassified', 'restricted', 'confidential'],
  );

  static List<HeldBriefSummary> _demoHeldBriefs(String operationId) => [
    HeldBriefSummary(
      key: 'source_github--org_repo_7',
      operationId: operationId,
      title: 'Resolve github item org/repo#7',
      body:
          '# Crash on save\n\nThe app crashes when saving. Tracked as OPS-12 and '
          'acme/demo#12, continuing mission-007.',
      source: 'source:github',
      url: 'https://github.com/org/repo/issues/7',
      findings: const [
        VettingFinding(
          kind: 'duplicate',
          detail: 'the same URL as other work',
          related: 'mission-007',
        ),
      ],
      heldAt: _demoNow() - 3000,
    ),
  ];

  /// The Sleepers of an Operation: what starts each, when it fires next, its last window and
  /// whether its current definition is authorized.
  Future<List<SleeperSummary>> loadSleepers(String operationId) async {
    if (demo) return _demoSleepers;
    final token = accessToken;
    if (token == null) throw StateError('Sign in before viewing Sleepers.');
    final response = await _client.get(
      apiOrigin.resolve(
        '/v1/user/operations/${Uri.encodeComponent(operationId)}/sleepers',
      ),
      headers: {'authorization': 'Bearer $token'},
    );
    if (response.statusCode != 200) {
      throw _readRefused(response.statusCode, 'the Sleepers');
    }
    final list = jsonDecode(response.body) as Map<String, dynamic>;
    return [
      for (final sleeper in list['sleepers'] as List<dynamic>)
        SleeperSummary.fromJson(sleeper as Map<String, dynamic>),
    ];
  }

  /// What the preview shows of Sleepers.
  static final _demoSleepers = [
    SleeperSummary(
      name: 'nightly-deps',
      title: 'Update the lockfile and open a branch',
      trigger: 'schedule',
      schedule: '0 3 * * *',
      role: 'maintenance',
      authorization: 'authorized',
      authorizedBy: 'operator',
      nextWindow: 1_798_081_200,
      last: const SleeperLast(
        window: '20261124T0300Z',
        firedAt: 1_797_994_800,
        missionId: 'mission-007',
        handle: 'G-nightly-deps-1',
        state: 'done',
      ),
    ),
    SleeperSummary(
      name: 'weekly-audit',
      title: 'Review access and report what changed',
      trigger: 'schedule',
      schedule: '30 6 * * 1',
      agent: '007',
      standing: true,
      resume: true,
      authorization: 'authorized',
      authorizedBy: 'operator',
      nextWindow: 1_798_266_600,
      last: const SleeperLast(
        window: '20261123T0630Z',
        firedAt: 1_797_921_000,
        missionId: 'mission-008',
        handle: 'G-weekly-audit-1',
        state: 'claimed',
      ),
    ),
    const SleeperSummary(
      name: 'ci-failures',
      title: 'Look into a failed check',
      trigger: 'event',
      on: 'source:github:check_failed',
      role: 'maintenance',
      authorization: 'changed',
      authorizedBy: 'operator',
    ),
    SleeperSummary(
      name: 'tidy-branches',
      title: 'Delete merged branches',
      trigger: 'schedule',
      schedule: '*/30 * * * *',
      enabled: false,
      authorization: 'authorized',
      authorizedBy: 'operator',
      nextWindow: 1_798_000_000,
    ),
  ];

  /// Whether the person holds `assistant.own_agent` to create a link code and confirm
  /// pending links.
  @override
  bool get canOwnAgent => demo || globalActions.contains('assistant.own_agent');

  bool _agentLinksForbidden = false;

  List<AgentLink> _demoAgentLinks = const [];

  @override
  List<AgentAdapter> agentAdapters = const [];

  /// The person's own-agent links (`GET /v1/user/assistant/agent-links`), oldest first; with
  /// them come the [agentAdapters].
  @override
  Future<List<AgentLink>> loadAgentLinks() async {
    if (demo) return List<AgentLink>.unmodifiable(_demoAgentLinks);
    final epoch = _searchEpoch;
    final response = await _userRequest(
      'GET',
      '/v1/user/assistant/agent-links',
    );
    if (response.statusCode == 403) {
      if (epoch == _searchEpoch && !_agentLinksForbidden) {
        _agentLinksForbidden = true;
        notifyListeners();
      }
      throw GatewayRefused(
        403,
        _gatewayErrorMessage(
          response,
          'Your account may not list agent links.',
        ),
      );
    }
    if (response.statusCode != 200) {
      throw GatewayRefused(
        response.statusCode,
        _gatewayErrorMessage(
          response,
          'The gateway refused the list of agent links.',
        ),
      );
    }
    if (epoch == _searchEpoch && _agentLinksForbidden) {
      _agentLinksForbidden = false;
      notifyListeners();
    }
    final body = jsonDecode(response.body) as Map<String, dynamic>;
    if (epoch == _searchEpoch) {
      agentAdapters = AgentAdapter.listFromJson(body['adapters']);
    }
    return [
      for (final raw in (body['links'] as List<dynamic>? ?? const []))
        AgentLink.fromJson(raw as Map<String, dynamic>),
    ];
  }

  /// Creates a one-time code to bind a relay (`POST /v1/user/assistant/agent-links`).
  @override
  Future<AgentLinkCode> createAgentLinkCode() async {
    if (demo) {
      return AgentLinkCode(
        code: 'demo-one-time-code-not-real',
        expiresAt: _demoNow() + 300,
        gatewayPeerId: 'sha256:0000000000000000000000000000000000000000000000000000000000000000',
      );
    }
    final response = await _userRequest(
      'POST',
      '/v1/user/assistant/agent-links',
    );
    if (response.statusCode != 200) {
      throw GatewayRefused(
        response.statusCode,
        _gatewayErrorMessage(
          response,
          'The gateway refused to create a link code.',
        ),
      );
    }
    return AgentLinkCode.fromJson(
      jsonDecode(response.body) as Map<String, dynamic>,
    );
  }

  /// Confirms a pending link (`POST /v1/user/assistant/agent-links/{id}/confirm`).
  @override
  Future<AgentLink> confirmAgentLink(String linkId) async {
    if (demo) {
      final now = _demoNow();
      AgentLink? confirmed;
      _demoAgentLinks = [
        for (final link in _demoAgentLinks)
          if (link.linkId == linkId)
            confirmed = AgentLink(
              linkId: link.linkId,
              personId: link.personId,
              label: link.label,
              peerId: link.peerId,
              createdAt: link.createdAt,
              pending: false,
              confirmedAt: link.confirmedAt ?? now,
              lastSeen: link.lastSeen,
              revokedAt: link.revokedAt,
              connected: link.connected,
              tools: link.tools,
            )
          else
            link,
      ];
      return confirmed ??
          (throw StateError('Agent link $linkId was not found.'));
    }
    final response = await _userRequest(
      'POST',
      '/v1/user/assistant/agent-links/${Uri.encodeComponent(linkId)}/confirm',
    );
    if (response.statusCode != 200) {
      throw GatewayRefused(
        response.statusCode,
        _gatewayErrorMessage(
          response,
          'The gateway refused to confirm the link.',
        ),
      );
    }
    return AgentLink.fromJson(
      jsonDecode(response.body) as Map<String, dynamic>,
    );
  }

  /// Revokes a link (`DELETE /v1/user/assistant/agent-links/{id}`).
  @override
  Future<void> revokeAgentLink(String linkId) async {
    if (demo) {
      final now = _demoNow();
      _demoAgentLinks = [
        for (final link in _demoAgentLinks)
          if (link.linkId == linkId)
            AgentLink(
              linkId: link.linkId,
              personId: link.personId,
              label: link.label,
              peerId: link.peerId,
              createdAt: link.createdAt,
              pending: link.pending,
              confirmedAt: link.confirmedAt,
              lastSeen: link.lastSeen,
              revokedAt: link.revokedAt ?? now,
              connected: false,
              tools: false,
            )
          else
            link,
      ];
      return;
    }
    final response = await _userRequest(
      'DELETE',
      '/v1/user/assistant/agent-links/${Uri.encodeComponent(linkId)}',
    );
    if (response.statusCode != 200) {
      throw GatewayRefused(
        response.statusCode,
        _gatewayErrorMessage(
          response,
          'The gateway refused to disconnect the link.',
        ),
      );
    }
  }

  /// A tool token bound to [conversation] for an agent the page speaks to itself
  /// (`POST /v1/user/assistant/mcp-tokens`): never the sign-in bearer.
  @override
  Future<McpGrant> mintMcpToken(String conversation) async {
    if (demo) {
      return McpGrant(
        id: 'demo-token',
        token: 'demo-token-not-real',
        expiresAt: _demoNow() + 300,
        url: apiOrigin.resolve('/v1/moneypenny/mcp').toString(),
      );
    }
    final response = await _userRequest(
      'POST',
      '/v1/user/assistant/mcp-tokens',
      body: {'conversation': conversation},
    );
    if (response.statusCode != 200) {
      throw GatewayRefused(
        response.statusCode,
        _gatewayErrorMessage(
          response,
          'The gateway refused to give the agent a tool token.',
        ),
      );
    }
    return McpGrant.fromJson(jsonDecode(response.body) as Map<String, dynamic>);
  }

  /// Withdraws a token (`DELETE /v1/user/assistant/mcp-tokens/{id}`).
  @override
  Future<void> revokeMcpToken(String id) async {
    if (demo) return;
    final response = await _userRequest(
      'DELETE',
      '/v1/user/assistant/mcp-tokens/${Uri.encodeComponent(id)}',
    );
    if (response.statusCode != 200 && response.statusCode != 404) {
      throw GatewayRefused(
        response.statusCode,
        _gatewayErrorMessage(response, 'The token could not be withdrawn.'),
      );
    }
  }

  /// The path of a roster record or kind, with the Station whose own records are meant
  /// (`station`; the global ones when null) and a confirmation of a change that goes past what is in force.
  static String _rosterPath(
    String kind, {
    String? key,
    String? station,
    bool confirm = false,
    String? approves,
  }) {
    final query = [
      if (station != null) 'station=${Uri.encodeQueryComponent(station)}',
      if (confirm) 'confirm=true',
      if (approves != null) 'approves=${Uri.encodeQueryComponent(approves)}',
    ].join('&');
    return '/v1/user/roster/${Uri.encodeComponent(kind)}'
        '${key == null ? '' : '/${Uri.encodeComponent(key)}'}'
        '${query.isEmpty ? '' : '?$query'}';
  }

  /// The roster records of one kind (`operations`, `agents`, `roles`, `covers` or
  /// `assistant`); with a [station], the records that Station has of its own.
  Future<RosterRecords> loadRoster(String kind, {String? station}) async {
    if (demo) return RosterRecords.demo(kind);
    final response = await _userRequest(
      'GET',
      _rosterPath(kind, station: station),
    );
    if (response.statusCode == 503) {
      throw StateError('Universal Exports serves no roster.');
    }
    if (response.statusCode != 200) {
      throw StateError('The gateway refused the roster.');
    }
    return RosterRecords.fromJson(
      jsonDecode(response.body) as Map<String, dynamic>,
    );
  }

  final _recordForms = <String, RecordFormSpec>{};

  /// Stores one record's definition; returns the roster revision it moved to and what the
  /// stored record has outside the policy in force. Throws [RosterRefused] with the reason when the roster it would
  /// leave is not acceptable, and [RosterChanged] when `revision`, the one the record was read
  /// at (`0`: there was none), is no longer its own. `approves` is [RosterHeld.approves] of the
  /// hold the person says yes to.
  Future<RosterChange> saveRosterRecord(
    String kind,
    String key,
    Map<String, dynamic> definition, {
    String? revision,
    bool confirm = false,
    String? approves,
    String? station,
  }) async {
    if (demo) throw StateError('Roster changes are unavailable in preview.');
    return _rosterChange(
      await _userRequest(
        'PUT',
        _rosterPath(
          kind,
          key: key,
          station: station,
          confirm: confirm,
          approves: approves,
        ),
        body: definition,
        headers: {if (revision != null) 'if-match': '"$revision"'},
      ),
    );
  }

  /// Removes one record; returns the roster revision it moved to.
  Future<RosterChange> deleteRosterRecord(
    String kind,
    String key, {
    String? revision,
    String? station,
  }) async {
    if (demo) throw StateError('Roster changes are unavailable in preview.');
    return _rosterChange(
      await _userRequest(
        'DELETE',
        _rosterPath(kind, key: key, station: station),
        headers: {if (revision != null) 'if-match': '"$revision"'},
      ),
    );
  }

  /// The Report [id] as the Markdown document the gateway writes: its fields as front matter,
  /// its text as the body.
  Future<String> loadReportMarkdown(String id) async {
    if (demo) {
      final report = _demoReports.reports.firstWhere(
        (report) => report.id == id,
        orElse: () => throw const GatewayRefused(404, 'No such report.'),
      );
      return '---\nid: ${jsonEncode(report.id)}\nkind: ${jsonEncode(report.kind)}\n'
          'title: ${jsonEncode(report.title)}\n---\n\n${report.text ?? ''}';
    }
    return (await loadDocument(
      '/v1/reports/${Uri.encodeComponent(id)}/document',
    )).markdown;
  }

  static const _demoAgents = [
    AgentSummary(
      agent: '007',
      posted: true,
      operation: AgentTallySummary(done: 12, failed: 1, stalled: 1),
      routes: [AgentRouteSummary(handler: 'claude', model: 'sonnet')],
      clearance: 'field',
      configuredClearance: 'desk',
      grant: ClearanceGrantSummary(
        clearance: 'field',
        signer: 'operator',
        approval: 'green-ink-preview',
      ),
      retirement: RetirementSummary(
        retireOn: '2027-01-31',
        onRetire: 'desk',
        status: 'retiring',
      ),
    ),
    AgentSummary(
      agent: '008',
      posted: true,
      operation: AgentTallySummary(done: 4),
      routes: [AgentRouteSummary(handler: 'codex', model: 'gpt-5.6')],
      clearance: 'field',
      configuredClearance: 'field',
    ),
  ];

  /// The Agents of an Operation and their records there.
  Future<List<AgentSummary>> loadAgents(String operationId) async {
    if (demo) return _demoAgents;
    final epoch = _searchEpoch;
    final response = await _userRequest(
      'GET',
      '/v1/user/operations/${Uri.encodeComponent(operationId)}/agents',
    );
    if (response.statusCode != 200) {
      if (epoch == _searchEpoch && response.statusCode == 403) {
        _loadedAgents.remove(operationId);
      }
      throw _readRefused(response.statusCode, 'the Operation\'s Agents');
    }
    final agents = [
      for (final agent in jsonDecode(response.body) as List<dynamic>)
        AgentSummary.fromJson(agent as Map<String, dynamic>),
    ];
    if (epoch == _searchEpoch) {
      _loadedAgents[operationId] = List.unmodifiable(agents);
    }
    return agents;
  }

  /// The steps waiting for green ink in an Operation, oldest first.
  static List<GreenInkRequestSummary> _demoGreenInk() => [
    GreenInkRequestSummary(
      id: 'green-ink-preview',
      operationId: 'G',
      missionId: 'mission-010',
      runId: '4f1c09d2-preview-run-010',
      agent: 'quill',
      kind: 'push',
      target: 'origin:refs/heads/release/2.4',
      title: 'Let quill push release/2.4',
      reason:
          'Release 2.4 passed review in PR 318 and all 412 checks are green. '
          'Pushing this branch starts the public build, and it cannot be recalled once '
          'people have installed it. Tracked as OPS-12 and acme/demo#12.',
      links: const [
        GreenInkLink(label: 'PR 318', url: 'https://github.com/o/n/pull/318'),
      ],
      requestedAt: _demoNow() - 420,
      expiresAt: _demoNow() + 82_800,
    ),
    GreenInkRequestSummary(
      id: 'green-ink-preview-question',
      operationId: 'L',
      missionId: 'mission-011',
      runId: '7be2a410-preview-run-011',
      agent: 'marlow',
      kind: 'question',
      target: 'November',
      title: 'Is November closed?',
      question: true,
      reason: 'The ledger balances. Is November closed, so that I may post December?',
      requestedAt: _demoNow() - 540,
      expiresAt: _demoNow() + 82_000,
    ),
  ];

  Future<List<GreenInkRequestSummary>> loadGreenInk(
    String operationId, {
    ValueChanged<String>? leftOut,
  }) async {
    if (demo) return _demoGreenInk();
    final path = canDecideGreenInk(operationId)
        ? '/v1/user/operations/${Uri.encodeComponent(operationId)}/green-ink'
        : canAnswerGreenInkQuestions(operationId)
        ? '/v1/user/operations/${Uri.encodeComponent(operationId)}/green-ink/questions'
        : throw StateError(
            'Your account lacks approval.decide or mission.read in this Operation.',
          );
    final response = await _userRequest('GET', path);
    if (response.statusCode != 200) {
      throw GatewayRefused(
        response.statusCode,
        'The gateway refused the green ink inbox.',
      );
    }
    _noteLeftOut(response, leftOut);
    return [
      for (final request in jsonDecode(response.body) as List<dynamic>)
        GreenInkRequestSummary.fromJson(request as Map<String, dynamic>),
    ];
  }

  final _sourcePages = <String, Future<List<SourcePageSummary>>>{};

  /// The requests of an Operation that expired with no decision, the newest first.
  Future<List<ExpiredGreenInkSummary>> loadExpiredGreenInk(
    String operationId, {
    ValueChanged<String>? leftOut,
  }) async {
    if (demo) {
      return [
        ExpiredGreenInkSummary(
          request: _demoGreenInk().first,
          expiredAt: _demoNow() - 3_600,
        ),
      ];
    }
    final response = await _userRequest(
      'GET',
      '/v1/user/operations/${Uri.encodeComponent(operationId)}/green-ink/expired',
    );
    if (response.statusCode != 200) {
      throw GatewayRefused(
        response.statusCode,
        'The gateway refused the expired green ink.',
      );
    }
    _noteLeftOut(response, leftOut);
    return [
      for (final record in jsonDecode(response.body) as List<dynamic>)
        ExpiredGreenInkSummary.fromJson(record as Map<String, dynamic>),
    ];
  }

  /// The names of the people who signed in through the gateway, for the pages that show a
  /// principal.
  late final OoPrincipals principals = OoPrincipals(
    lookup: _lookupPeople,
    search: _searchPeople,
  );

  Future<List<OoPerson>> _lookupPeople(List<String> ids) async {
    final token = accessToken;
    if (demo || token == null) return const [];
    final response = await _client.post(
      apiOrigin.resolve('/v1/user/principals'),
      headers: {
        'authorization': 'Bearer $token',
        'content-type': 'application/json',
      },
      body: jsonEncode({'ids': ids}),
    );
    if (response.statusCode != 200) {
      throw _readRefused(response.statusCode, 'people');
    }
    return _people(jsonDecode(response.body) as Map<String, dynamic>);
  }

  Future<OoPrincipalHits> _searchPeople(String text) async {
    final token = accessToken;
    if (demo || token == null) return const OoPrincipalHits();
    final response = await _client.get(
      apiOrigin
          .resolve('/v1/user/principals')
          .replace(queryParameters: {'q': text}),
      headers: {'authorization': 'Bearer $token'},
    );
    if (response.statusCode != 200) {
      throw _readRefused(response.statusCode, 'people');
    }
    final body = jsonDecode(response.body) as Map<String, dynamic>;
    return OoPrincipalHits(
      people: _people(body),
      groups: (body['groups'] as List<dynamic>? ?? const []).cast<String>(),
    );
  }

  static List<OoPerson> _people(Map<String, dynamic> body) => [
    for (final person in body['people'] as List<dynamic>? ?? const [])
      OoPerson.fromJson(person as Map<String, dynamic>),
  ];

  /// A read of [path] with the signed-in token; `null` when the gateway did not answer.
  Future<http.Response?> _core(String path) async {
    try {
      return await _client.get(
        apiOrigin.resolve(path),
        headers: {'authorization': 'Bearer $accessToken'},
      );
    } on Object {
      return null;
    }
  }

  /// The timer: reads what the page shown needs now.
  void _tick() {
    if (demo || accessToken == null || _reading) return;
    final cadence = _cadence!;
    final now = ooClock();
    final due = cadence.due(now);
    if (due.isEmpty) return;
    cadence.read(due, now);
    _reading = true;
    unawaited(_read(due).whenComplete(() => _reading = false));
  }

  /// Says which page is shown, so the timer reads what it displays; what it wants and has not
  /// read lately is read now.
  void showPage(OoPage page) {
    final cadence = _cadence;
    if (cadence == null || cadence.page == page) return;
    cadence.page = page;
    _catchUp();
  }

  /// Says whether the tab or window can be seen; on coming back, what the page shows is read
  /// now.
  void setVisible(bool visible) {
    if (this.visible == visible) return;
    this.visible = visible;
    _cadence?.visible = visible;
    if (visible) _catchUp();
  }

  void _catchUp() {
    final cadence = _cadence;
    if (cadence == null || demo || accessToken == null) return;
    final now = ooClock();
    final due = cadence.catchUp(now);
    if (due.isEmpty) return;
    cadence.read(due, now);
    unawaited(_read(due));
  }

  /// Reads the whole board again, as after a change the person made. Each source settles on its
  /// own: a failed read keeps that source's last data and marks it stale, a 403 hides it, and a
  /// 401 ends the sign-in.
  Future<void> refresh() async {
    final now = ooClock();
    final slow = limits.refresh.slow;
    final reads = {
      BoardRead.board,
      BoardRead.missions,
      BoardRead.stations,
      BoardRead.profile,
      BoardRead.heldBriefs,
      BoardRead.attention,
      if (_slowAt == null ||
          slow == null ||
          now.difference(_slowAt!) >= slow) ...{
        BoardRead.proposals,
        BoardRead.greenInk,
      },
    };
    _cadence?.read(reads, now);
    await _read(reads);
  }

  Future<void> _read(Set<BoardRead> reads) async {
    final token = accessToken;
    if (demo || token == null) {
      notifyListeners();
      return;
    }
    try {
      Future<http.Response?> core(BoardRead read, String path) =>
          reads.contains(read) ? _core(path) : Future<http.Response?>.value();
      final responses = await Future.wait([
        core(BoardRead.board, '/v1/board'),
        core(BoardRead.missions, '/v1/missions'),
        core(BoardRead.stations, '/v1/stations'),
        core(BoardRead.profile, '/v1/user/profile'),
        core(BoardRead.attention, '/v1/user/attention'),
      ]);
      if (accessToken != token) return;
      if (responses.any((response) => response?.statusCode == 401)) {
        _signedOut('Your sign-in ended. Sign in again.');
        return;
      }
      var failed = false;
      final wasRefused = accessRefused;
      // Parses a 200 into [source]'s data; a 403 [drop]s it, and any other failure leaves it
      // and marks it.
      void settle(
        BoardSource source,
        http.Response? response,
        void Function(String body) apply,
        void Function() drop,
      ) {
        if (response?.statusCode == 200) {
          try {
            apply(response!.body);
            _live(source);
            return;
          } on Object {
            // An unreadable answer counts as a failed read.
          }
        }
        // A refusal is the person's access, not a failure to reach the gateway.
        final forbidden = response?.statusCode == 403;
        if (forbidden) {
          drop();
        } else {
          failed = true;
        }
        _failed(source, forbidden: forbidden);
      }

      // First: what it says decides whether anything else is taken in.
      if (reads.contains(BoardRead.profile)) {
        settle(BoardSource.profile, responses[3], (body) {
          userSession = UserSessionSummary.fromJson(
            jsonDecode(body) as Map<String, dynamic>,
          );
        }, _refuseAccess);
      }
      if (reads.contains(BoardRead.board) && !accessRefused) {
        settle(BoardSource.board, responses[0], (body) {
          runs = (jsonDecode(body) as List<dynamic>)
              .map((item) => RunSummary.fromJson(item as Map<String, dynamic>))
              .toList(growable: false);
        }, () => runs = const []);
      }
      if (reads.contains(BoardRead.missions) && !accessRefused) {
        settle(BoardSource.missions, responses[1], (body) {
          final missions = (jsonDecode(body) as List<dynamic>)
              .cast<Map<String, dynamic>>()
              .map(WireBoardMission.fromJson)
              .toList(growable: false);
          missionBriefs = missions
              .map(MissionBriefSummary.fromWire)
              .whereType<MissionBriefSummary>()
              .toList(growable: false);
          missionRuns = {
            for (final mission in missions)
              (mission.operationId, mission.missionId): [
                for (final attempt in mission.history)
                  MissionRunSummary.fromWire(attempt),
              ],
          };
          missionConversation = {
            for (final mission in missions)
              if (mission.conversationTokens case final int tokens)
                (mission.operationId, mission.missionId): tokens,
          };
          missionHandles = {
            for (final mission in missions)
              if (mission.handle case final String handle)
                (mission.operationId, mission.missionId): handle,
          };
          missionPending = {
            for (final mission in missions)
              if (mission.pending case final pending?)
                (mission.operationId, mission.missionId):
                    PendingMission.fromWire(pending),
          };
          missionDispositions = {
            for (final mission in missions)
              if (mission.disposition case final disposition?)
                (mission.operationId, mission.missionId):
                    MissionDisposition.fromWire(disposition),
          };
          missionWaits = {
            for (final mission in missions)
              if (mission.wait case final wait?)
                (mission.operationId, mission.missionId): MissionWait.fromWire(
                  wait,
                ),
          };
        }, _dropMissions);
      }
      if (reads.contains(BoardRead.stations) && !accessRefused) {
        settle(BoardSource.stations, responses[2], (body) {
          stationBoard = StationBoardSummary.fromJson(
            jsonDecode(body) as Map<String, dynamic>,
          );
        }, _dropStations);
      }
      if (reads.contains(BoardRead.attention) && !accessRefused) {
        // Not a failure of the board when it is missing: the summary says it is not read.
        final response = responses[4];
        if (response?.statusCode == 200) {
          try {
            attention = AttentionSummary.fromJson(
              jsonDecode(response!.body) as Map<String, dynamic>,
            );
            _live(BoardSource.attention);
          } on Object {
            _failed(BoardSource.attention);
          }
        } else {
          final forbidden = response?.statusCode == 403;
          if (forbidden) attention = null;
          _failed(BoardSource.attention, forbidden: forbidden);
        }
      }
      // A sweep that ends after a sign-out or a refusal is of the access before it.
      if (reads.contains(BoardRead.heldBriefs) && !accessRefused) {
        final sweep = await _sweep(proposalOperations, loadHeldBriefs);
        if (_takes(token)) {
          heldBriefs = _settle(
            BoardSource.heldBriefs,
            sweep,
            heldBriefs,
            (brief) => brief.operationId,
          );
        }
      }
      if (reads.contains(BoardRead.proposals) && _takes(token)) {
        _slowAt = ooClock();
        final sweep = await _loadAllProposals();
        if (_takes(token)) {
          missionProposals = _settle(
            BoardSource.proposals,
            sweep,
            missionProposals,
            (proposal) => proposal.operationId,
          );
        }
      }
      if (reads.contains(BoardRead.greenInk) && _takes(token)) {
        _slowAt = ooClock();
        final sweep = await _sweep(greenInkOperations, loadGreenInk);
        if (_takes(token)) {
          greenInkRequests = _settle(
            BoardSource.greenInk,
            sweep,
            greenInkRequests,
            (request) => request.operationId,
          );
        }
      }
      if (accessToken != token) return;
      // What is not read this time still counts: its last read failed, and the page says so.
      final down =
          gaps(const [
            BoardSource.board,
            BoardSource.missions,
            BoardSource.stations,
          ]).any(
            (source) => switch (freshness(source)) {
              OoFreshness.stale || OoFreshness.unavailable => true,
              _ => false,
            },
          );
      error = failed || down
          ? 'Could not load Stations from Universal Exports.'
          : null;
      // Access is back: what was passed over while it was refused is read now.
      if (wasRefused && !accessRefused) unawaited(refresh());
    } on Object {
      error = 'Could not load Stations from Universal Exports.';
    } finally {
      loading = false;
      notifyListeners();
    }
  }

  /// Ends the sign-in because the gateway no longer accepts the token: every view of the
  /// board, attention item, open request and Station fact is dropped before the sign-in page
  /// shows, and [why] is said there.
  void _signedOut(String why) {
    _clearBoard();
    loginError = why;
    notifyListeners();
  }

  void _clearBoard() {
    singleSignOn.signedOut();
    _keep((store) => store.delete());
    // What the profile kept of this person's own agents goes with the sign-in.
    if (_personId case final person?) {
      unawaited(forgetAgentsOf(person));
    }
    _personId = null;
    accountSignIns.reset();
    browserLinks.reset();
    Vocabularies.current = Vocabularies.bundled;
    ViewsCatalog.use(ViewsCatalog.bundled);
    pendingSignIn = null;
    pendingMethods = const [];
    pendingEnds = null;
    accessToken = null;
    final priorLook = _look;
    _applyPersonalConfig(null);
    _setLook(priorLook);
    _preferencesReady = false;
    _editorVersion = null;
    _chosenFontSize = null;
    appearanceError = null;
    OoTablePreferences.release(this);
    _tokenTimer?.cancel();
    _tokenTimer = null;
    _tokenExpiresAt = null;
    _tokenEndsAt = null;
    signInEnding = null;
    _endIdleQuestion();
    _idleDeadline = null;
    _active = false;
    _cadence?.forget();
    _dropRead();
    error = null;
    loading = false;
    for (final source in BoardSource.values) {
      _freshness[source] = OoFreshness.loading;
    }
  }

  /// Drops everything read for the person: each list, what was asked about them and the names.
  void _dropRead() {
    userSession = null;
    runs = const [];
    _dropMissions();
    _dropStations();
    auditEntries = const [];
    heldBriefs = const [];
    missionProposals = const [];
    greenInkRequests = const [];
    attention = null;
    runsList = null;
    _sourcePages.clear();
    _recordForms.clear();
    agentAdapters = const [];
    controls = const {};
    requests = const {};
    principals.forget();
    _slowAt = null;
    _lastGood.clear();
    _unread.clear();
  }

  void _dropMissions() {
    missionBriefs = const [];
    missionRuns = const {};
    missionHandles = const {};
    missionConversation = const {};
    missionPending = const {};
    missionDispositions = const {};
    missionWaits = const {};
  }

  void _dropStations() => stationBoard = const StationBoardSummary(
    headquartersStation: null,
    stations: [],
  );

  /// The profile was refused: nothing it allowed is kept, and no source may say it is empty.
  void _refuseAccess() {
    _dropRead();
    for (final source in BoardSource.values) {
      _freshness[source] = OoFreshness.noAccess;
    }
  }

  /// Tokens the Mission's conversation holds, or null when none is reported.
  int? conversationTokens(String operationId, String missionId) =>
      missionConversation[(operationId, missionId)];

  List<MissionRunSummary> history(String operationId, String missionId) =>
      missionRuns[(operationId, missionId)] ?? const [];

  /// What a Mission is called: its handle, else its ID. Routes and links keep the ID.
  String handleOf(String operationId, String missionId) =>
      missionHandles[(operationId, missionId)] ?? missionId;

  /// What the server says about why a Run stands where it does, in a line: the request an Agent
  /// has made of a person for it, else what an item of the attention summary says about the Run.
  /// `null` when it says nothing: no line is drawn then.
  String? runNote(RunSummary run) {
    for (final request in greenInkRequests) {
      if (request.runId == run.runId &&
          request.operationId == run.operationId) {
        return request.question
            ? '${request.shownAgent} asks ${revealInvisible(request.title ?? request.target)}'
            : '${request.shownAgent} wants to ${request.shownKind} ${request.shownTarget}';
      }
    }
    for (final entry in attention?.open ?? const <AttentionEntry>[]) {
      if (entry.entityKind == 'run' &&
          entry.entityId == run.runId &&
          (entry.detail?.trim().isNotEmpty ?? false)) {
        return localTimes(revealInvisible(entry.detail!.trim()));
      }
    }
    return null;
  }

  /// Whether [id] names the Mission [missionId]: its UID, or its handle compared without case.
  bool names(String operationId, String missionId, String id) =>
      id == missionId ||
      handleOf(operationId, missionId).toLowerCase() == id.toLowerCase();

  /// What the sign-in page reaches the gateway with.
  http.Client get gatewayClient => _client;

  /// The browser's WebAuthn for making a passkey: none on a desktop build.
  final PasskeyCredentials passkeyCredentials;

  /// What asks the device for a passkey at sign-in: the browser's, Windows' or macOS's own.
  final PasskeyAuthenticator passkeyAuthenticator;

  /// Signing in with the ticket the person's computer holds.
  final SingleSignOn singleSignOn;

  Future<String?> prepareRunSocket(
    RunSummary run, {
    required bool write,
  }) async {
    final token = accessToken;
    if (token == null) throw StateError('Sign in before opening a Run.');
    if (kIsWeb && apiOrigin.origin != Uri.base.origin) {
      throw StateError('Web Run views require the same gateway origin.');
    }
    final grant = await _client.post(
      apiOrigin.resolve('/v1/user/attach-grants'),
      headers: {
        'authorization': 'Bearer $token',
        'content-type': 'application/json',
      },
      body: jsonEncode({
        'operation_id': run.operationId,
        'mission_id': run.missionId,
        'run_id': run.runId,
        'mode': write ? 'write' : 'read',
      }),
    );
    if (grant.statusCode != 201) {
      throw StateError('The gateway refused the Run attachment.');
    }
    final grantToken =
        (jsonDecode(grant.body) as Map<String, dynamic>)['token'] as String;
    final headers = <String, String>{'content-type': 'application/json'};
    if (!kIsWeb) {
      headers['origin'] = apiOrigin.origin;
      headers['x-forwarded-proto'] = 'https';
    }
    final exchange = await _client.post(
      apiOrigin.resolve('/v1/attach'),
      headers: headers,
      body: jsonEncode({'token': grantToken}),
    );
    if (exchange.statusCode != 204) {
      throw StateError('The gateway refused the Run attachment.');
    }
    if (kIsWeb) return null;
    final setCookie = exchange.headers['set-cookie'];
    final cookie = setCookie == null
        ? null
        : RegExp(r'(?:^|;\s*)ai6_attach=([^;]+)').firstMatch(setCookie);
    if (cookie == null) {
      throw StateError('The gateway did not issue a Session cookie.');
    }
    return 'ai6_attach=${cookie.group(1)}';
  }

  void applyLifecycle(
    String runId,
    String state,
    int sequence, {
    String? reason,
  }) {
    final index = runs.indexWhere((item) => item.runId == runId);
    if (index < 0 || sequence <= runs[index].sequence) return;
    final updated = runs.toList();
    updated[index] = runs[index].copyWith(
      state: state,
      sequence: sequence,
      reason: reason,
    );
    runs = List.unmodifiable(updated);
    notifyListeners();
    // What the Run is for the person is the gateway's word, so the board is read again for it.
    if (!demo && accessToken != null) unawaited(_read({BoardRead.board}));
  }

  @override
  void dispose() {
    accessToken = null;
    _away?.dispose();
    _looks?.dispose();
    OoTablePreferences.release(this);
    openRuns.dispose();
    _poll?.cancel();
    accountSignIns.dispose();
    browserLinks.reset();
    _tokenTimer?.cancel();
    _idleTimer?.cancel();
    _client.close();
    super.dispose();
  }
}

/// What Settings says on a deployment that does not serve Moneypenny.
const moneypennyOffNote =
    'Moneypenny is off on this deployment. Whoever runs its Universal Exports can turn her '
    'on (assistant in its unex record).';
