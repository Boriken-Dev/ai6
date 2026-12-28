// The board's appearance and personal preferences: reading, migrating and saving them.
part of '../main.dart';

// ignore_for_file: invalid_use_of_protected_member, invalid_use_of_visible_for_testing_member

extension MissionBoardBoardPreferences on MissionBoard {
  /// Keeps what the person chose of the look and mode, `[oo.appearance]`'s own keys.
  void _keepLook(Map<String, String> chosen) {
    _look = looks.choice;
    notifyListeners();
    _cacheLook();
    if (deploymentConfig != null && accessToken != null) {
      _storeChoice({'appearance': chosen});
    }
  }

  void _cacheLook() => unawaited(
    appearance?.saveLook(_look).catchError((Object _) {}) ?? Future.value(),
  );

  /// Applies a look and mode chosen before without storing them again.
  void restoreLook(AppearanceChoice choice) {
    if (choice == _look) return;
    _setLook(choice);
    notifyListeners();
  }

  void _setLook(AppearanceChoice choice) {
    _look = choice;
    _looks?.choice = choice;
  }

  /// Turns the wallpaper on or off and stores the choice for the person.
  void setBackdrop(bool backdrop) {
    restoreBackdrop(backdrop);
    if (deploymentConfig != null && accessToken != null) {
      _storeChoice({
        'appearance': {'backdrop': backdrop},
      });
    }
  }

  /// Applies a stored wallpaper preference without storing it again.
  void restoreBackdrop(bool? backdrop) {
    if ((backdrop ?? true) == this.backdrop) return;
    this.backdrop = backdrop ?? true;
    _looks?.wallpaper = this.backdrop;
    notifyListeners();
  }

  /// Reads the deployment defaults with the person's settings applied for both app targets.
  Map<String, Object?> _effectivePreferences(Map<String, Object?>? saved) {
    final personal = {...?saved}..remove('assets');
    return OoSchema.overlay(deploymentConfig?.settings ?? const {}, personal);
  }

  OoConfig _readPersonalConfig(Map<String, Object?>? saved) {
    final effective = _effectivePreferences(saved);
    try {
      return OoConfig.fromDocument({'oo': effective});
    } on FormatException {
      if (saved == null || !saved.containsKey('chat')) rethrow;
      // A record saved against older defaults can have a valid chat width that no longer
      // fits the deployment's range. Keep its previous valid range and the other defaults.
      final previous = OoConfig.fromDocument({'oo': saved}).chat;
      return OoConfig.fromDocument({
        'oo': OoSchema.overlay(effective, {
          'chat': {
            'min_width': previous.minWidth,
            'max_width': previous.maxWidth,
            'width': previous.width,
          },
        }),
      });
    }
  }

  Future<Map<String, Object?>> loadOoPreferences() async {
    final saved = await _readOoPreferences();
    _editorVersion = saved.version;
    return _readPersonalConfig(saved.settings).settings;
  }

  ({Map<String, Object?>? settings, String? version}) _preferencesAnswer(
    http.Response response,
  ) {
    final value = (serde.parse(response.body) as Map)['settings'];
    final sorted = value == null
        ? null
        : OoConfig.sortSettings((value as Map).cast<String, Object?>());
    _unreadPreferences = sorted?.unread ?? const {};
    return (settings: sorted?.read, version: response.headers['etag']);
  }

  /// Serializes the writes of one sign-in, including the writes of an open settings form.
  Future<void> _queuePreferenceWrite(
    Future<void> Function(String token) write,
  ) {
    final token = accessToken;
    if (token == null) {
      return Future.error(StateError('Sign in to save your settings.'));
    }
    final next = _preferenceWrites.then((_) {
      if (accessToken != token) throw StateError('Sign-in changed.');
      return write(token);
    });
    _preferenceWrites = next.catchError((Object _) {});
    return next;
  }

  /// Updates the selected fields over the latest record. A concurrent save causes another read.
  Future<void> changeOoPreferences(Map<String, Object?> changes) =>
      _queuePreferenceWrite((token) async {
        for (var attempt = 0; ; attempt++) {
          final current = await _readOoPreferences();
          final settings = OoSchema.overlay(
            current.settings ?? const {},
            changes,
          );
          try {
            final saved = await _replaceOoPreferences(
              settings,
              current.version,
              token,
            );
            _applyPersonalConfig(saved.settings, showChoices: false);
            return;
          } on OoPreferencesChanged {
            if (attempt >= 2) rethrow;
          }
        }
      });

  void _storeChoice(Map<String, Object?> changes) {
    final token = accessToken;
    appearanceError = null;
    unawaited(
      changeOoPreferences(changes).catchError((Object error) {
        if (accessToken != token) return;
        appearanceError = error.toString();
        notifyListeners();
      }),
    );
  }

  /// Saves the form against the record it opened. A newer edit is reported so it can be reopened.
  Future<void> saveOoPreferences(Map<String, Object?> settings) =>
      _queuePreferenceWrite((token) async {
        OoConfig.fromDocument({'oo': settings});
        final personal = OoSchema.withoutDefaults(
          settings,
          baseline: deploymentConfig?.settings ?? const {},
        );
        personal.remove('assets');
        final saved = await _replaceOoPreferences(
          personal,
          _editorVersion,
          token,
        );
        _editorVersion = saved.version;
        _applyPersonalConfig(saved.settings);
        _cacheLook();
        notifyListeners();
      });

  /// Transfers any historical choices that the gateway does not already hold. The old keys are
  /// removed only after a successful read and, when needed, a conditional save.
  Future<void> _migrateOoPreferences(String token) async {
    final person = userSession?.personId;
    final device = appearance;
    if (person == null || device == null) return;
    final legacy = await device.legacy(
      apiOrigin,
      person,
      personalChatSettings ?? const ChatSettings(),
    );
    if (legacy.keys.isEmpty || accessToken != token) return;
    await _queuePreferenceWrite((token) async {
      for (var attempt = 0; ; attempt++) {
        final current = await _readOoPreferences();
        final saved = current.settings ?? const <String, Object?>{};
        final merged = OoSchema.overlay(legacy.values, saved);
        final needsSave = legacy.values.entries.any((entry) {
          final known = saved[entry.key] as Map?;
          return (entry.value as Map).keys.any(
            (key) => known == null || !known.containsKey(key),
          );
        });
        try {
          final stored = needsSave
              ? (await _replaceOoPreferences(
                  merged,
                  current.version,
                  token,
                )).settings
              : current.settings;
          if (accessToken != token) return;
          _applyPersonalConfig(stored);
          await device.saveLook(_look);
          await device.forgetLegacy(legacy.keys);
          return;
        } on OoPreferencesChanged {
          if (attempt >= 2) rethrow;
        }
      }
    });
  }

  void _applyPersonalConfig(
    Map<String, Object?>? personal, {
    bool showChoices = true,
  }) {
    final deployment = deploymentConfig;
    if (deployment == null) return;
    final previousInterval = pollInterval;
    final effective = _readPersonalConfig(personal);
    _personalConfig = personal == null ? null : effective;
    if (showChoices) {
      _chosenFontSize = null;
      // A gateway from before `look` and `mode` answers the `theme` it holds: it is drawn, and
      // stays that gateway's to keep.
      final appearance = _unreadPreferences['appearance'];
      _setLook(
        OoConfig.choiceOfTheme(
              appearance is Map ? appearance['theme'] : null,
            ) ??
            effective.choice,
      );
      backdrop = effective.backdrop;
      _looks?.wallpaper = backdrop;
      if (accessToken != null) {
        OoTablePreferences.bind(
          this,
          density: OoDensity.values.byName(effective.tableDensity),
          missions: effective.missionsAsTable,
          runs: effective.runsAsTable,
          save: _storeChoice,
        );
      }
    }
    OoRouteLimits.current = effective.routeLimits;
    OoArtLimits.current = effective.art;
    if (showChoices || previousInterval != pollInterval) _startPolling();
  }
}
