import 'dart:async';
import 'dart:convert';

import 'package:caney/appearance.dart' show AppearanceChoice;
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/access/operator_preferences.dart';
import 'package:outer_office/assistant/chat_layout.dart';
import 'package:outer_office/forms/form_model.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/routes/oo_route.dart';
import 'package:outer_office/settings/oo_config.dart';
import 'package:outer_office/settings/oo_schema.dart';
import 'package:outer_office/settings/oo_settings.g.dart' show OoDefaults;
import 'package:outer_office/settings/oo_settings_section.dart';
import 'package:outer_office/theme/oo_art.dart';
import 'package:outer_office/theme/oo_looks.dart' show ooLooks;
import 'package:outer_office/widgets/oo_data_table.dart';
import 'package:shared_preferences/shared_preferences.dart';

/// How the app holds each `[oo.table] key`, read back from a file with nothing in it.
Map<String, Object?> _held(OoConfig config) {
  final chat = config.chat;
  final limits = config.limits;
  final refresh = limits.refresh;
  final controls = limits.controls;
  final pages = limits.pages;
  final terminal = limits.terminal;
  final inputs = limits.inputs;
  return {
    'appearance.look': config.choice.look.isEmpty
        ? OoDefaults.appearanceLook
        : config.choice.look,
    'appearance.mode': config.choice.mode.isEmpty
        ? OoDefaults.appearanceMode
        : config.choice.mode,
    'appearance.backdrop': config.backdrop,
    'appearance.table_density': config.tableDensity,
    'appearance.missions_as_table': config.missionsAsTable,
    'appearance.runs_as_table': config.runsAsTable,
    'chat.layout': chat.layout,
    'chat.follow_at_once': chat.followAtOnce,
    'chat.last_conversation': chat.lastConversation,
    'chat.read': chat.read,
    'chat.min_width': chat.minWidth,
    'chat.max_width': chat.maxWidth,
    'chat.side': chat.side,
    'chat.float_left': chat.floatLeft,
    'chat.float_top': chat.floatTop,
    'chat.float_width': chat.floatWidth,
    'chat.float_height': chat.floatHeight,
    'chat.min_height': chat.minHeight,
    'chat.width': chat.width,
    'chat.width_step': chat.widthStep,
    'chat.min_page_width': chat.minPageWidth,
    'chat.text_width': chat.textWidth,
    'chat.window_width': chat.windowWidth,
    'chat.window_height': chat.windowHeight,
    'chat.transition_ms': chat.transitionMs,
    'chat.connect_timeout': chat.connectTimeout,
    'chat.retry_delay': chat.retryDelay,
    'chat.retry_max_delay': chat.retryMaxDelay,
    'routes.text_bytes': config.routeLimits.textBytes,
    'art.max_width': config.art.maxWidth,
    'refresh.runs': refresh.runs,
    'refresh.overview': refresh.overview,
    'refresh.timeline': refresh.timeline,
    'refresh.pools': refresh.pools,
    'refresh.slow': refresh.slow,
    'refresh.profile': refresh.profile,
    'refresh.hidden': refresh.hidden,
    'refresh.silent_intervals': refresh.silentIntervals,
    'refresh.renew_before': refresh.renewBefore,
    'refresh.renew_retry': refresh.renewRetry,
    'controls.wait': controls.wait,
    'controls.poll': controls.poll,
    'controls.confirming': controls.confirming,
    'pages.timeline': pages.timeline,
    'pages.audit': pages.audit,
    'pages.summary': pages.summary,
    'pages.search': pages.search,
    'terminal.scrollback_lines': terminal.scrollbackLines,
    'terminal.connect_timeout': terminal.connectTimeout,
    'terminal.retry_delay': terminal.retryDelay,
    'terminal.retry_max_delay': terminal.retryMaxDelay,
    'terminal.waiting_output_bytes': terminal.waitingOutputBytes,
    'terminal.font_size': terminal.fontSize,
    'limits.mission_title_chars': inputs.missionTitleChars,
    'limits.mission_prompt_chars': inputs.missionPromptChars,
    'limits.reason_chars': inputs.reasonChars,
    'limits.note_bytes': inputs.noteBytes,
    'agents.origins': limits.agents.origins,
    'agents.unverified': limits.agents.unverified,
    'agents.ai6ctl_from_path': limits.agents.ai6ctlFromPath,
    'secret_prompts.roots': limits.secretPromptRoots,
    'notices.approvals': config.notices.approvals,
    'notices.answers': config.notices.answers,
  };
}

/// A schema's default as the app holds it.
Object? _asHeld(String table, String key) {
  final field = OoSchema.field(table, key);
  final declared = field['default'];
  if (field['format'] == 'seconds') {
    return Duration(
      microseconds: ((declared as num) * Duration.microsecondsPerSecond)
          .round(),
    );
  }
  return declared;
}

void main() {
  test('every default the app holds is the one its schema states', () {
    final held = _held(OoConfig.parse(''));
    final declared = <String>{
      for (final table in OoSchema.tables)
        // The web page's bootstrap reads [oo.assets], before the app runs.
        if (table != 'assets')
          for (final key in OoSchema.keysOf(table)) '$table.$key',
    };
    expect(held.keys.toSet(), declared);
    for (final path in declared) {
      final [table, key] = path.split('.');
      expect(held[path], _asHeld(table, key), reason: path);
    }
    // The const constructors read the same constants.
    expect(_held(OoConfig.none), held);
    expect(const ChatSettings().width, held['chat.width']);
    expect(const OoRouteLimits().textBytes, held['routes.text_bytes']);
    expect(const OoArtLimits().maxWidth, held['art.max_width']);
    expect(const RefreshSettings().renewRetry, held['refresh.renew_retry']);
    expect(
      const TerminalSettings().scrollbackLines,
      held['terminal.scrollback_lines'],
    );
  });

  test('the looks and modes the schema offers are the ones there are', () {
    expect(OoSchema.field('appearance', 'look')['enum'], [
      for (final look in ooLooks()) look.id,
    ]);
    expect(OoSchema.field('appearance', 'mode')['enum'], [
      for (final mode in ThemeMode.values) mode.name,
    ]);
  });

  group('a value is held to its schema, by name and never quoted', () {
    const planted = 'p1anted-secret';
    for (final (toml, name) in [
      ('[oo.chat]\nwidth = "$planted"\n', 'oo.chat.width'),
      ('[oo.chat]\nwidth = 0\n', 'oo.chat.width'),
      ('[oo.chat]\ntransition_ms = 1.5\n', 'oo.chat.transition_ms'),
      ('[oo.refresh]\nruns = -1\n', 'oo.refresh.runs'),
      ('[oo.refresh]\nrenew_retry = 0\n', 'oo.refresh.renew_retry'),
      ('[oo.refresh]\nsilent_intervals = 0\n', 'oo.refresh.silent_intervals'),
      ('[oo.controls]\npoll = 0\n', 'oo.controls.poll'),
      ('[oo.pages]\naudit = 0\n', 'oo.pages.audit'),
      ('[oo.limits]\nreason_chars = -1\n', 'oo.limits.reason_chars'),
      ('[oo.routes]\ntext_bytes = 0\n', 'oo.routes.text_bytes'),
      ('[oo.art]\nmax_width = 0\n', 'oo.art.max_width'),
      ('[oo.appearance]\nlook = 7\n', 'oo.appearance.look'),
      ('[oo.appearance]\nmode = "dusk"\n', 'oo.appearance.mode'),
      ('[oo.assets]\ncdn = 7\n', 'oo.assets.cdn'),
      ('[oo.assets]\ncdn = "elsewhere"\n', 'oo.assets.cdn'),
      ('[oo.chat]\n$planted = 1\n', 'unknown key'),
      ('[oo.$planted]\nx = 1\n', 'unknown table'),
    ]) {
      test(name, () {
        expect(
          () => OoConfig.parse(toml),
          throwsA(
            isA<FormatException>().having(
              (error) => error.message,
              'message',
              name.startsWith('unknown')
                  ? contains(name)
                  : allOf(contains(name), isNot(contains(planted))),
            ),
          ),
        );
      });
    }
    test('what the schema allows reads, 0 where 0 means something', () {
      final read = OoConfig.parse(
        '[oo.refresh]\nruns = 0\n[oo.limits]\nreason_chars = 0\n'
        '[oo.controls]\nwait = 0\n[oo.chat]\ntransition_ms = 0\n',
      );
      expect(read.limits.refresh.runs, isNull);
      expect(read.limits.inputs.reasonChars, 0);
      expect(read.limits.controls.wait, Duration.zero);
      expect(read.chat.transitionMs, 0);
    });
  });

  group('saving personal settings', () {
    test('only what differs from its default is kept', () {
      expect(
        OoSchema.withoutDefaults({
          'chat': {
            'width': OoSchema.defaultOf('chat', 'width'),
            'text_width': 800.0,
          },
          'pages': {'audit': OoSchema.defaultOf('pages', 'audit')},
          'nothing': {'at': 1},
        }),
        {
          'chat': {'text_width': 800.0},
        },
      );
    });
  });

  group('the settings form', () {
    Future<void> show(WidgetTester tester, Widget section) async {
      tester.view.physicalSize = const Size(800, 1600);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.reset);
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: Padding(
              padding: const EdgeInsets.all(8),
              child: SingleChildScrollView(child: section),
            ),
          ),
        ),
      );
      await tester.tap(find.text('Outer Office settings'));
      await tester.pumpAndSettle();
    }

    test('fits its schema, judged by guatiao_intake, for every table', () {
      final model = ooFormModel(schema: OoSchema.schema, form: OoSchema.form);
      addTearDown(model.close);
      expect(model.schema.member('chat')?.title, "Moneypenny's chat");
      final fields = {for (final group in model.layout('')) ...group.fields};
      expect(fields, containsAll(OoSchema.tables));
    });

    testWidgets('shows the account settings and saves the form value', (
      tester,
    ) async {
      var value = <String, Object?>{
        'pages': {'audit': 40},
      };
      await show(
        tester,
        OoSettingsSection(
          load: () async => value,
          save: (settings) async => value = settings,
        ),
      );
      expect(find.text('How much a page asks for'), findsWidgets);
      await tester.ensureVisible(find.text('Save settings'));
      await tester.tap(find.text('Save settings'));
      await tester.pumpAndSettle();
      expect(find.textContaining('Not saved'), findsNothing);
      final read = OoConfig.fromDocument({'oo': value});
      expect(read.limits.pages.audit, 40);
      expect(read.limits.pages.search, const PageSettings().search);
    });

    testWidgets('deployment asset choices are shown as unavailable', (
      tester,
    ) async {
      await show(
        tester,
        OoSettingsSection(
          load: () async => {
            'assets': {'cdn': 'fonts'},
          },
          save: (_) async {},
        ),
      );
      expect(
        find.textContaining('Set by the deployment before sign-in'),
        findsOneWidget,
      );
      expect(find.text('Save settings'), findsOneWidget);
    });

    testWidgets('a concurrent save can reload the latest settings', (
      tester,
    ) async {
      var value = <String, Object?>{
        'pages': {'audit': 40},
      };
      await show(
        tester,
        OoSettingsSection(
          load: () async => value,
          save: (_) async {
            value = {
              'pages': {'audit': 55},
            };
            throw const OoPreferencesChanged();
          },
        ),
      );
      await tester.ensureVisible(find.text('Save settings'));
      await tester.tap(find.text('Save settings'));
      await tester.pumpAndSettle();
      expect(
        find.textContaining('Your settings changed elsewhere'),
        findsOneWidget,
      );
      await tester.ensureVisible(find.text('Reload settings'));
      await tester.tap(find.text('Reload settings'));
      await tester.pumpAndSettle();
      expect(find.text('55'), findsOneWidget);
      expect(find.text('Save settings'), findsOneWidget);
    });

    testWidgets(
      'settings follow the person to a second sign-in on either device',
      (tester) async {
        var signedIn = 'alice';
        final records = <String, Object?>{};
        final versions = <String, int>{};
        var refuseWrite = false;
        var race = false;
        var writes = 0;
        SharedPreferences.setMockInitialValues({});
        final appearance = AppearancePreferences.browser();
        final deployment = OoConfig.parse('''
[oo.appearance]
look = "dossier"
mode = "dark"
[oo.chat]
width = 430
[oo.pages]
audit = 40
[oo.routes]
text_bytes = 512
[oo.art]
max_width = 400
[oo.refresh]
runs = 0
[oo.assets]
cdn = "fonts"
''');
        final client = MockClient((request) async {
          final token = request.headers['authorization'];
          switch (request.url.path) {
            case '/v1/auth/resume':
              return http.Response(jsonEncode({'token': signedIn}), 201);
            case '/v1/auth/logout':
              return http.Response('', 204);
            case '/v1/user/profile':
              return http.Response(
                jsonEncode({
                  'person_id': signedIn,
                  'name': signedIn,
                  'groups': [],
                  'operations': [],
                  'expires_at': 0,
                }),
                200,
              );
            case '/v1/user/oo-preferences':
              expectSync(request.url.query, isEmpty);
              expectSync(token, 'Bearer $signedIn');
              if (request.method == 'PUT') {
                if (race) {
                  race = false;
                  records[signedIn] = {
                    'appearance': {'look': 'dossier', 'mode': 'light'},
                    'chat': {'width': 500},
                  };
                  versions[signedIn] = (versions[signedIn] ?? 0) + 1;
                  return http.Response('', 412);
                }
                expectSync(
                  request.headers['if-match'],
                  '"${versions[signedIn] ?? 0}"',
                );
                if (refuseWrite) {
                  return http.Response('Preferences unavailable', 503);
                }
                final settings = jsonDecode(request.body) as Map;
                expectSync(settings, isNot(contains('assets')));
                OoConfig.fromDocument({'oo': settings});
                records[signedIn] = settings;
                versions[signedIn] = (versions[signedIn] ?? 0) + 1;
                writes++;
              }
              return http.Response(
                jsonEncode({'settings': records[signedIn]}),
                200,
                headers: {'etag': '"${versions[signedIn] ?? 0}"'},
              );
            default:
              return http.Response('', 403);
          }
        });
        addTearDown(() {
          OoRouteLimits.current = const OoRouteLimits();
          OoArtLimits.current = const OoArtLimits();
        });

        MissionBoard newBoard([OoConfig? defaults]) {
          final config = defaults ?? deployment;
          return MissionBoard(
            apiOrigin: Uri.parse('https://gateway.example'),
            client: client,
            deploymentConfig: config,
            appearance: appearance,
            pollInterval: config.limits.refresh.runs,
            limits: config.limits,
          );
        }

        Future<void> resume(MissionBoard board) async {
          unawaited(board.resumeSignIn());
          await tester.pumpAndSettle();
          expect(board.accessToken, signedIn);
          expect(board.resuming, isFalse);
        }

        Future<void> changeField(String label, String value) async {
          final field = find.widgetWithText(TextField, label);
          await tester.ensureVisible(field);
          await tester.enterText(field, value);
          await tester.pumpAndSettle();
        }

        Future<void> pick(String field, String label) async {
          final box = find.byKey(Key('form-field-appearance.$field'));
          await tester.ensureVisible(box);
          await tester.tap(box);
          await tester.pumpAndSettle();
          await tester.tap(find.text(label).last);
          await tester.pumpAndSettle();
        }

        Future<void> save() async {
          final button = find.text('Save settings');
          await tester.ensureVisible(button);
          await tester.tap(button);
          await tester.pumpAndSettle();
        }

        final first = newBoard();
        addTearDown(first.dispose);
        await resume(first);
        expect(
          first.look,
          const AppearanceChoice(look: 'dossier', mode: 'dark'),
        );
        expect(first.limits.pages.audit, 40);
        first.looks.choose(look: 'black-ops');
        first.looks.choose(mode: ThemeMode.system);
        first.setBackdrop(false);
        await tester.pumpAndSettle();
        SharedPreferences.setMockInitialValues({});
        final secondDevice = newBoard();
        addTearDown(secondDevice.dispose);
        await resume(secondDevice);
        expect(
          secondDevice.look,
          const AppearanceChoice(look: 'black-ops', mode: 'system'),
        );
        expect(secondDevice.backdrop, isFalse);
        expect((await SharedPreferences.getInstance()).getKeys(), {
          AppearancePreferences.lookKey,
          AppearancePreferences.modeKey,
        });
        await show(tester, OperatorPreferences(board: first));
        await pick(
          'look',
          'Red File: restrained crimson, on white paper or in the dark.',
        );
        await changeField('Audit records shown', '55');
        refuseWrite = true;
        await save();
        expect(find.textContaining('Not saved'), findsOneWidget);
        expect((records['alice'] as Map)['appearance'], {
          'look': 'black-ops',
          'mode': 'system',
          'backdrop': false,
        });
        refuseWrite = false;
        await save();
        expect(find.textContaining('Not saved'), findsNothing);
        expect((records['alice'] as Map)['appearance'], {
          'look': 'red-file',
          'mode': 'system',
          'backdrop': false,
        });
        expect((records['alice'] as Map)['pages'], {'audit': 55});
        expect(
          first.look,
          const AppearanceChoice(look: 'red-file', mode: 'system'),
        );

        await tester.pumpWidget(const SizedBox.shrink());
        final reloaded = newBoard();
        addTearDown(reloaded.dispose);
        await resume(reloaded);
        expect(
          reloaded.look,
          const AppearanceChoice(look: 'red-file', mode: 'system'),
        );
        expect(reloaded.backdrop, isFalse);
        expect(reloaded.limits.pages.audit, 55);
        expect(reloaded.personalChatSettings?.width, 430);
        expect(reloaded.pollInterval, isNull);
        expect(OoRouteLimits.current.textBytes, 512);
        expect(OoArtLimits.current.maxWidth, 400);
        await show(tester, OperatorPreferences(board: reloaded));
        expect(find.text('55'), findsOneWidget);

        await tester.pumpWidget(const SizedBox.shrink());
        await reloaded.logout();
        expect(
          reloaded.look,
          const AppearanceChoice(look: 'red-file', mode: 'system'),
        );
        signedIn = 'bob';
        await resume(reloaded);
        expect(
          reloaded.look,
          const AppearanceChoice(look: 'dossier', mode: 'dark'),
        );
        expect(reloaded.limits.pages.audit, 40);
        expect(reloaded.backdrop, isTrue);
        await show(tester, OperatorPreferences(board: reloaded));
        await pick('look', 'Office: clear daylight, or navy and warm gold.');
        await changeField('Audit records shown', '60');
        await save();
        expect((records['alice'] as Map)['pages'], {'audit': 55});
        expect((records['bob'] as Map)['pages'], {'audit': 60});
        expect((records['bob'] as Map)['appearance'], {'look': 'office'});

        // A browser's prior per-person choices and the old desktop choices are transferred
        // once. A concurrent write on another device wins for the fields it supplied.
        await tester.pumpWidget(const SizedBox.shrink());
        await reloaded.logout();
        signedIn = 'carol';
        SharedPreferences.setMockInitialValues({
          'oo.theme': 'light',
          'oo.theme.https://gateway.example|carol': 'red-file',
          'oo.backdrop.https://gateway.example|carol': false,
          'oo.chat.carol': '{"layout":"expanded","width":440}',
          'oo.chat.carol.follow': true,
          'oo.chat.carol.conversation': 'previous',
          'oo.table_density': 'compact',
          'oo.missions_table': true,
        });
        race = true;
        final priorWrites = writes;
        await resume(reloaded);
        expect(
          reloaded.look,
          const AppearanceChoice(look: 'dossier', mode: 'light'),
        );
        expect(reloaded.backdrop, isFalse);
        expect(reloaded.personalChatSettings?.width, 500);
        expect(reloaded.personalChatSettings?.layout, 'expanded');
        expect(reloaded.personalChatSettings?.followAtOnce, isTrue);
        expect(reloaded.personalChatSettings?.lastConversation, 'previous');
        expect(OoTablePreferences.density.value, OoDensity.compact);
        expect(OoTablePreferences.missionsAsTable.value, isTrue);
        expect((records['carol'] as Map)['appearance'], {
          'look': 'dossier',
          'mode': 'light',
          'backdrop': false,
          'table_density': 'compact',
          'missions_as_table': true,
        });
        expect(writes, priorWrites + 1);
        expect((await SharedPreferences.getInstance()).getKeys(), {
          AppearancePreferences.lookKey,
          AppearancePreferences.modeKey,
        });
        await reloaded.logout();
        await resume(reloaded);
        expect(writes, priorWrites + 1);
        expect(
          reloaded.look,
          const AppearanceChoice(look: 'dossier', mode: 'light'),
        );

        final chat = ChatPreferences(
          (_) => reloaded.personalChatSettings!,
          (_, changes) => reloaded.changeOoPreferences(changes),
        );
        final held = await chat.read('carol');
        expect(held?.layout, ChatLayout.expanded);
        expect(held?.width, 500.0);
        await chat.write(
          'carol',
          ChatPlace(
            layout: ChatLayout.docked,
            width: 460,
            side: held!.side,
            float: held.float,
          ),
        );
        await chat.writeFollow('carol', false);
        await chat.writeConversation('carol', 'new-conversation');
        await OoTablePreferences.choose(OoDensity.comfortable);
        await OoTablePreferences.chooseMissionsView(table: false);
        await tester.pumpAndSettle();
        await reloaded.logout();
        await resume(reloaded);
        expect(reloaded.personalChatSettings?.layout, 'docked');
        expect(reloaded.personalChatSettings?.width, 460);
        expect(reloaded.personalChatSettings?.followAtOnce, isFalse);
        expect(
          reloaded.personalChatSettings?.lastConversation,
          'new-conversation',
        );
        expect(OoTablePreferences.density.value, OoDensity.comfortable);
        expect(OoTablePreferences.missionsAsTable.value, isFalse);

        // A failed transfer preserves the old settings for another sign-in.
        await reloaded.logout();
        signedIn = 'dave';
        SharedPreferences.setMockInitialValues({
          'oo.theme': 'light',
          'oo.backdrop': false,
        });
        refuseWrite = true;
        await resume(reloaded);
        expect(records['dave'], isNull);
        expect(
          (await SharedPreferences.getInstance()).getString('oo.theme'),
          'light',
        );
        await reloaded.logout();
        refuseWrite = false;
        await resume(reloaded);
        expect(
          reloaded.look,
          const AppearanceChoice(look: 'office', mode: 'light'),
        );
        expect(reloaded.backdrop, isFalse);
        expect((await SharedPreferences.getInstance()).getKeys(), {
          AppearancePreferences.lookKey,
          AppearancePreferences.modeKey,
        });

        await reloaded.logout();
        signedIn = 'eve';
        SharedPreferences.setMockInitialValues({});
        final wide = OoConfig.parse(
          '[oo.chat]\nmin_width = 900\nmax_width = 1200\nwidth = 1000\n[oo.refresh]\nruns = 0\n',
        );
        final custom = newBoard(wide);
        addTearDown(custom.dispose);
        await resume(custom);
        await custom.changeOoPreferences({
          'chat': {'width': 1050},
        });
        expect((records['eve'] as Map)['chat'], {
          'min_width': 900,
          'max_width': 1200,
          'width': 1050,
        });
        final another = newBoard(wide);
        addTearDown(another.dispose);
        await resume(another);
        expect(another.personalChatSettings?.width, 1050);

        await another.logout();
        signedIn = 'frank';
        records['frank'] = {
          'appearance': {'look': 'dossier', 'mode': 'light'},
          'chat': {'width': 500},
        };
        await resume(another);
        expect(
          another.look,
          const AppearanceChoice(look: 'dossier', mode: 'light'),
        );
        expect(another.personalChatSettings?.width, 500);
        another.setBackdrop(false);
        await tester.pumpAndSettle();
        expect((records['frank'] as Map)['appearance'], {
          'look': 'dossier',
          'mode': 'light',
          'backdrop': false,
        });
        expect((records['frank'] as Map)['chat'], {'width': 500});
      },
    );

    testWidgets('a gateway that sends no version still saves the settings', (
      tester,
    ) async {
      Object? record;
      final conditional = <String?>[];
      SharedPreferences.setMockInitialValues({});
      final client = MockClient((request) async {
        switch (request.url.path) {
          case '/v1/auth/resume':
            return http.Response(jsonEncode({'token': 'gina'}), 201);
          case '/v1/user/profile':
            return http.Response(
              jsonEncode({
                'person_id': 'gina',
                'name': 'gina',
                'groups': [],
                'operations': [],
                'expires_at': 0,
              }),
              200,
            );
          case '/v1/user/oo-preferences':
            if (request.method == 'PUT') {
              conditional.add(request.headers['if-match']);
              record = jsonDecode(request.body);
            }
            return http.Response(jsonEncode({'settings': record}), 200);
          default:
            return http.Response('', 403);
        }
      });
      final config = OoConfig.parse('[oo.refresh]\nruns = 0\n');
      final board = MissionBoard(
        apiOrigin: Uri.parse('https://gateway.example'),
        client: client,
        deploymentConfig: config,
        appearance: AppearancePreferences.browser(),
        pollInterval: config.limits.refresh.runs,
        limits: config.limits,
      );
      addTearDown(board.dispose);
      unawaited(board.resumeSignIn());
      await tester.pumpAndSettle();
      await board.changeOoPreferences({
        'appearance': {'look': 'dossier'},
      });
      expect(conditional, [null]);
      expect(record, {
        'appearance': {'look': 'dossier'},
      });
    });

    testWidgets(
      'the theme an older gateway answers is drawn and stays its own',
      (tester) async {
        SharedPreferences.setMockInitialValues({});
        Object? record = {
          'appearance': {'theme': 'dusk'},
        };
        final client = MockClient((request) async {
          switch (request.url.path) {
            case '/v1/auth/resume':
              return http.Response(jsonEncode({'token': 'hana'}), 201);
            case '/v1/user/profile':
              return http.Response(
                jsonEncode({
                  'person_id': 'hana',
                  'name': 'hana',
                  'groups': [],
                  'operations': [],
                  'expires_at': 0,
                }),
                200,
              );
            case '/v1/user/oo-preferences':
              if (request.method == 'PUT') record = jsonDecode(request.body);
              return http.Response(jsonEncode({'settings': record}), 200);
            default:
              return http.Response('', 403);
          }
        });
        final config = OoConfig.parse('[oo.refresh]\nruns = 0\n');
        final board = MissionBoard(
          apiOrigin: Uri.parse('https://gateway.example'),
          client: client,
          deploymentConfig: config,
          appearance: AppearancePreferences.browser(),
          pollInterval: config.limits.refresh.runs,
          limits: config.limits,
        );
        addTearDown(board.dispose);
        unawaited(board.resumeSignIn());
        await tester.pumpAndSettle();
        expect(
          board.look,
          const AppearanceChoice(look: 'dossier', mode: 'dark'),
        );
        board.setBackdrop(false);
        await tester.pumpAndSettle();
        expect(board.appearanceError, isNull);
        expect(record, {
          'appearance': {'theme': 'dusk', 'backdrop': false},
        });
      },
    );

    testWidgets('a key a newer gateway sends costs that key and is sent back', (
      tester,
    ) async {
      SharedPreferences.setMockInitialValues({});
      Object? record = {
        'appearance': {'backdrop': false, 'table_density': 'cozy', 'hue': 7},
        'chat': {'width': 900, 'side': 'left'},
        'orbit': {'ring': 1},
        'pages': {'audit': 40},
      };
      final client = MockClient((request) async {
        switch (request.url.path) {
          case '/v1/auth/resume':
            return http.Response(jsonEncode({'token': 'hana'}), 201);
          case '/v1/user/profile':
            return http.Response(
              jsonEncode({
                'person_id': 'hana',
                'name': 'hana',
                'groups': [],
                'operations': [],
                'expires_at': 0,
              }),
              200,
            );
          case '/v1/user/oo-preferences':
            if (request.method == 'PUT') record = jsonDecode(request.body);
            return http.Response(jsonEncode({'settings': record}), 200);
          default:
            return http.Response('', 403);
        }
      });
      final config = OoConfig.parse('[oo.refresh]\nruns = 0\n');
      final board = MissionBoard(
        apiOrigin: Uri.parse('https://gateway.example'),
        client: client,
        deploymentConfig: config,
        appearance: AppearancePreferences.browser(),
        pollInterval: config.limits.refresh.runs,
        limits: config.limits,
      );
      addTearDown(board.dispose);
      unawaited(board.resumeSignIn());
      await tester.pumpAndSettle();
      expect(board.backdrop, isFalse);
      expect(board.limits.pages.audit, 40);
      expect(board.personalChatSettings?.side, 'left');
      expect(board.personalChatSettings?.width, const ChatSettings().width);

      await board.changeOoPreferences({
        'appearance': {'backdrop': true},
      });
      expect(record, {
        'appearance': {'backdrop': true, 'table_density': 'cozy', 'hue': 7},
        'chat': {'width': 900, 'side': 'left'},
        'orbit': {'ring': 1},
        'pages': {'audit': 40},
      });

      final form = await board.loadOoPreferences();
      expect(form, isNot(contains('orbit')));
      await board.saveOoPreferences({
        ...form,
        'pages': {'audit': 55},
      });
      expect(record, {
        'appearance': {'table_density': 'cozy', 'hue': 7},
        'chat': {'width': 900, 'side': 'left'},
        'orbit': {'ring': 1},
        'pages': {'audit': 55},
      });
    });

    testWidgets('says so when account settings cannot be read', (tester) async {
      await show(
        tester,
        OoSettingsSection(
          load: () async => throw StateError('Unavailable'),
          save: (_) async {},
        ),
      );
      expect(find.textContaining('cannot be shown'), findsOneWidget);
    });

    testWidgets('the editor refuses a key outside the settings schema', (
      tester,
    ) async {
      await show(
        tester,
        OoSettingsSection(
          load: () async => {
            'chat': {'unknown_setting': 1},
          },
          save: (_) async {},
        ),
      );
      expect(
        find.textContaining('unknown key oo.chat.unknown_setting'),
        findsOneWidget,
      );
      expect(find.text('Save settings'), findsNothing);
    });
  });
}
