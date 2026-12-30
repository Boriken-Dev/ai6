// The roster: records, libraries, loadouts and providers a person manages.
part of '../main.dart';

// ignore_for_file: invalid_use_of_protected_member, invalid_use_of_visible_for_testing_member

extension MissionBoardBoardRoster on MissionBoard {
  String _gatewayErrorMessage(http.Response response, String fallback) {
    try {
      final body = jsonDecode(response.body);
      if (body is Map<String, dynamic> && body['error'] is String) {
        return body['error'] as String;
      }
    } on FormatException {
      final text = response.body.trim();
      if (text.isNotEmpty && text.length < 512) return text;
    }
    return fallback;
  }

  /// The provider libraries [stationId] found on its plugin paths and did not load. Needs
  /// `station.read` on the Station.
  Future<List<FoundLibrary>> loadFoundLibraries(String stationId) async {
    if (demo) return const [];
    final response = await _userRequest(
      'GET',
      '/v1/user/stations/${Uri.encodeComponent(stationId)}/libraries',
    );
    if (response.statusCode != 200) {
      throw StateError('The gateway refused the libraries of $stationId.');
    }
    return (((jsonDecode(response.body) as Map<String, dynamic>)['libraries']
                as List<dynamic>?) ??
            const [])
        .map((item) => FoundLibrary.fromJson(item as Map<String, dynamic>))
        .toList();
  }

  /// Approves [library] for [stationId]: its `plugin` record pins these bytes, or with
  /// [byPublisher] trusts the key that signed them. Without [confirm] the gateway stores nothing
  /// and says what would change; with it the record is stored, as [previewed] (the answer
  /// without it) showed. Throws [RosterRefused] with the
  /// gateway's reason and [RosterChanged] when the record changed meanwhile.
  Future<LibraryApproval> approveLibrary(
    String stationId,
    FoundLibrary library, {
    bool byPublisher = false,
    bool confirm = false,
    LibraryApproval? previewed,
  }) async {
    if (demo) {
      throw StateError('Approving a library is unavailable in preview.');
    }
    final response = await _userRequest(
      'POST',
      '/v1/user/stations/${Uri.encodeComponent(stationId)}/libraries/approve',
      body: {
        'file': library.file,
        'digest': library.digest,
        'trust': byPublisher ? 'publisher' : 'pin',
        'confirm': confirm,
        // What the preview showed, so a confirmation is for exactly that.
        'record_revision': ?previewed?.recordRevision,
        if (byPublisher) 'publisher': ?previewed?.publisher,
      },
    );
    switch (response.statusCode) {
      case 200:
        return LibraryApproval.fromJson(
          jsonDecode(response.body) as Map<String, dynamic>,
        );
      case 422:
        throw RosterRefused.fromJson(
          jsonDecode(response.body) as Map<String, dynamic>,
        );
      case 409:
        throw const RosterChanged();
      case 403:
        throw StateError('Approving a library takes the plugin.manage action.');
      default:
        throw StateError('The gateway refused the approval.');
    }
  }

  /// Sends one request of the Access page; a write names the `revision` it read, which the
  /// gateway checks (`If-Match`).
  Future<http.Response> accessRequest(
    String method,
    String path, {
    Object? body,
    String? revision,
  }) => _userRequest(
    method,
    path,
    body: body,
    headers: {if (revision != null) 'if-match': '"$revision"'},
  );

  /// A request of the secret-prompt routes, whose body is JSON text the caller wrote: it is sent
  /// as it is, so the numbers a signature covers are not rewritten on the way.
  Future<http.Response> secretPromptRequest(
    String method,
    String path, {
    String? body,
  }) async {
    final token = accessToken;
    if (token == null) throw StateError('Sign in first.');
    final request = http.Request(method, apiOrigin.resolve(path))
      ..headers['authorization'] = 'Bearer $token';
    if (body != null) {
      request.headers['content-type'] = 'application/json';
      request.body = body;
    }
    return http.Response.fromStream(await _client.send(request));
  }

  /// What MCP server [name] gives an Agent: a Station starts it and lists its tools on request.
  /// A refusal or a failure throws [QmRefused] in the gateway's own words.
  Future<McpTools> listMcpTools(String name, {String? station}) async {
    if (demo) return McpToolsDemo.of(name);
    final response = await _userRequest(
      'POST',
      '/v1/user/mcp/${Uri.encodeComponent(name)}/tools',
      body: station == null ? <String, Object?>{} : {'station_id': station},
    );
    if (response.statusCode != 200) {
      String? words;
      try {
        words =
            (jsonDecode(response.body) as Map<String, dynamic>)['error']
                as String?;
      } on Object {
        words = null;
      }
      throw QmRefused(
        words ??
            (response.statusCode == 403
                ? 'This account may not list the tools of $name.'
                : 'The gateway could not list the tools of $name '
                      '(HTTP ${response.statusCode}).'),
      );
    }
    return McpTools.fromJson(jsonDecode(response.body) as Map<String, dynamic>);
  }

  /// The overlays each Station fetched, as it reported them at check-in.
  Future<List<OverlayStore>> loadOverlayStores() async {
    if (demo) return demoOverlayStores;
    final response = await _userRequest('GET', '/v1/user/overlays');
    if (response.statusCode != 200) {
      throw _readRefused(response.statusCode, 'the fetched overlays');
    }
    final answer = jsonDecode(response.body) as Map<String, dynamic>;
    return [
      for (final store in (answer['stations'] as List<dynamic>?) ?? const [])
        OverlayStore.fromJson(store as Map<String, dynamic>),
    ];
  }

  /// The loadout catalog and its uses, including the equipment preview of assigned work.
  Future<LoadoutsCatalog> loadLoadouts() async {
    if (demo) {
      const equipment = CatalogEquipment(
        sandbox: 'tight',
        mcp: [CatalogMcpGrant('filesystem')],
        overlays: ['engineering'],
        secrets: [CatalogSecretReference('litellm')],
      );
      return const LoadoutsCatalog(
        [CatalogLoadout('review-tools', equipment)],
        [
          CatalogUse(
            kind: 'mission',
            id: 'demo-review',
            label: 'Review',
            operation: 'operation-alpha',
            agent: '007',
            loadouts: ['review-tools'],
            preview: CatalogPreview('field', false, equipment),
          ),
        ],
      );
    }
    final response = await _userRequest('GET', '/v1/loadouts');
    if (response.statusCode != 200) {
      throw _readRefused(response.statusCode, 'the loadout catalog');
    }
    return LoadoutsCatalog.fromJson(
      jsonDecode(response.body) as Map<String, dynamic>,
    );
  }

  /// What [loadRecordForm] has already read for `kind`; null before that.
  RecordFormSpec? knownRecordForm(String kind) => _recordForms[kind];

  /// How records of one kind are shown, from the type that declares them; read once.
  Future<RecordFormSpec> loadRecordForm(String kind, {String? path}) async {
    final cacheKey = path ?? kind;
    final known = _recordForms[cacheKey];
    if (known != null) return known;
    final Map<String, dynamic> answer;
    if (demo) {
      answer =
          (jsonDecode(await rootBundle.loadString('assets/record_forms.json'))
                  as Map<String, dynamic>)[kind]
              as Map<String, dynamic>;
    } else {
      final response = await _userRequest(
        'GET',
        path ?? '/v1/user/roster/${Uri.encodeComponent(kind)}/schema',
      );
      if (response.statusCode != 200) {
        throw StateError('The gateway refused the form of these records.');
      }
      answer = jsonDecode(response.body) as Map<String, dynamic>;
    }
    return _recordForms[cacheKey] = RecordFormSpec.fromJson(answer);
  }

  /// Every provider the Stations and the gateway report, with the schema and form of each one's
  /// configuration. A person who may read no host's providers gets an empty report, and a form
  /// then lets provider choices be typed.
  Future<ProvidersReport> loadProviders() async {
    if (demo) return demoProviders();
    try {
      final response = await _userRequest('GET', '/v1/user/providers');
      if (response.statusCode != 200) return const ProvidersReport();
      return ProvidersReport.fromJson(
        jsonDecode(response.body) as Map<String, dynamic>,
      );
    } on Object {
      return const ProvidersReport();
    }
  }

  /// One Operation as its Stations resolve it: its definition with its ancestors' keys and
  /// the Operation that wrote each. Needs `roster.read`.
  Future<EffectiveOperationSummary> effectiveOperation(
    String operationId,
  ) async {
    if (demo) {
      throw StateError('The effective policy is unavailable in preview.');
    }
    final response = await _userRequest(
      'GET',
      '/v1/user/roster/operation/${Uri.encodeComponent(operationId)}/effective',
    );
    if (response.statusCode != 200) {
      throw StateError('The gateway refused the effective policy.');
    }
    return EffectiveOperationSummary.fromJson(
      jsonDecode(response.body) as Map<String, dynamic>,
    );
  }

  RosterChange _rosterChange(http.Response response) {
    switch (response.statusCode) {
      case 200:
        final answer = jsonDecode(response.body) as Map<String, dynamic>;
        // A change that goes past what is in force, or approves what stood in the record, is held
        // until it is sent again with the confirmation.
        if (answer['applied'] == false) {
          throw RosterHeld(
            findings: SettingFinding.listFromJson(answer['findings']),
            changes: ((answer['changes'] as List<dynamic>?) ?? const [])
                .cast<String>(),
            approves: answer['approves'] as String?,
          );
        }
        return RosterChange.fromJson(answer);
      case 422:
        throw RosterRefused.fromJson(
          jsonDecode(response.body) as Map<String, dynamic>,
        );
      case 409:
        final answer = jsonDecode(response.body.isEmpty ? '{}' : response.body);
        if (answer is Map && answer.containsKey('changed')) {
          throw const RosterChanged();
        }
        throw StateError('This roster is read-only; edit its files instead.');
      case 404:
        throw StateError('There is no such roster record.');
      default:
        throw StateError('The gateway refused the roster change.');
    }
  }
}
