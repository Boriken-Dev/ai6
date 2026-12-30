// The board's sign-in: steps, tokens, idling and sign-out.
part of '../main.dart';

// ignore_for_file: invalid_use_of_protected_member, invalid_use_of_visible_for_testing_member

extension MissionBoardBoardSignIn on MissionBoard {
  /// Notes input: a key, a pointer or a scroll, in this page or in her window.
  void markActive() => _active = true;

  /// The person answered "Stay signed in": renews at once and closes the question.
  Future<void> staySignedIn() async {
    _endIdleQuestion();
    notifyListeners();
    await _renewToken();
    _active = false;
  }

  void _endIdleQuestion() {
    _idleTimer?.cancel();
    _idleTimer = null;
    idleEnds = null;
  }

  /// The renewal is due: silently when there was input, else the question.
  void _renewDue() {
    final deadline = _idleDeadline;
    if (_active || deadline == null) {
      _active = false;
      unawaited(_renewToken());
      return;
    }
    idleEnds = deadline;
    _idleTimer = Timer(deadline.difference(ooClock()), _idledOut);
    notifyListeners();
  }

  /// Nobody answered: signs out, telling the gateway so far as it can be reached.
  void _idledOut() {
    final token = accessToken;
    _signedOut('You were signed out because you were idle. Sign in again.');
    if (token != null) {
      unawaited(
        _client
            .post(
              apiOrigin.resolve('/v1/auth/logout'),
              headers: {'authorization': 'Bearer $token'},
            )
            .then<void>((_) {}, onError: (Object _) {}),
      );
    }
  }

  /// The person has read it; it does not come back in this sign-in.
  void dismissSignInEnding() {
    signInEnding = null;
    notifyListeners();
  }

  Future<UserSessionSummary> loadUserSession() async {
    final token = accessToken;
    if (token == null) {
      throw StateError('Sign in before viewing account details.');
    }
    final response = await _client.get(
      apiOrigin.resolve('/v1/user/profile'),
      headers: {'authorization': 'Bearer $token'},
    );
    if (response.statusCode != 200) {
      throw StateError('The gateway refused account details.');
    }
    final profile = UserSessionSummary.fromJson(
      jsonDecode(response.body) as Map<String, dynamic>,
    );
    userSession = profile;
    _live(BoardSource.profile);
    notifyListeners();
    return profile;
  }

  /// One password step of a sign-in: the page's backend and tests that start signed in.
  Future<void> login(String name, String secret) =>
      signInStep({'name': name, 'secret': secret});

  /// Sends one step of a sign-in to `POST /v1/auth/login` and keeps what the gateway answers:
  /// a `201` signs in, a `202` is the sign-in that waits for its next step. The answer comes
  /// back for the page's backend to say what became of it; this throws when the gateway cannot
  /// be reached.
  Future<http.Response> signInStep(Map<String, Object?> body) => _signInWith(
    () => _client.post(
      apiOrigin.resolve('/v1/auth/login'),
      headers: {'content-type': 'application/json'},
      body: jsonEncode(body),
    ),
  );

  /// One step of a sign-in by the ticket the person's computer holds, answered as
  /// [signInStep] is. Throws a [NegotiateFailure] too, when no ticket could be sent.
  Future<http.Response> ticketStep() => _signInWith(
    () => singleSignOn.negotiator.signIn(
      _client,
      apiOrigin,
      pending: pendingSignIn,
    ),
  );

  Future<http.Response> _signInWith(
    Future<http.Response> Function() send,
  ) async {
    loginError = null;
    notifyListeners();
    try {
      final response = await send();
      switch (response.statusCode) {
        case 201:
          _forgetPending();
          await _signedIn(jsonDecode(response.body) as Map<String, dynamic>);
        case 202:
          _waitForNextStep(response);
          notifyListeners();
        default:
          notifyListeners();
      }
      return response;
    } on Object {
      _tokenTimer?.cancel();
      accessToken = null;
      loading = false;
      notifyListeners();
      rethrow;
    }
  }

  /// Takes the sign-in a `202` says waits for its next step.
  void _waitForNextStep(http.Response response) {
    final body = jsonDecode(response.body) as Map<String, dynamic>;
    pendingSignIn = body['pending'] as String;
    pendingMethods = (body['methods'] as List<dynamic>).cast<String>();
    final seconds = (body['expires_in'] as num?)?.toDouble();
    pendingEnds = seconds == null
        ? null
        : ooClock().add(Duration(milliseconds: (seconds * 1000).round()));
  }

  /// Gives up the waiting sign-in, back to the password.
  void cancelPendingSignIn() {
    _forgetPending();
    loginError = null;
    notifyListeners();
  }

  void _forgetPending() {
    pendingSignIn = null;
    pendingMethods = const [];
    pendingEnds = null;
  }

  /// Comes back from a page reload: asks the gateway for a token on the strength of the run
  /// cookie, which the browser sends and this code cannot read. Anything but a token means
  /// nobody is signed in, which is no error to tell anyone about.
  Future<void> resumeSignIn() async {
    if (demo || accessToken != null) return;
    resuming = true;
    notifyListeners();
    try {
      final response = await _client.post(apiOrigin.resolve('/v1/auth/resume'));
      if (response.statusCode == 201) {
        await _signedIn(jsonDecode(response.body) as Map<String, dynamic>);
      }
    } on Object {
      _tokenTimer?.cancel();
      accessToken = null;
    } finally {
      resuming = false;
      notifyListeners();
    }
  }

  /// Writes to or clears the [tokenStore]. A store that fails leaves the sign-in in memory.
  void _keep(Future<void> Function(TokenStore store) change) {
    final store = tokenStore;
    if (store == null) return;
    unawaited(
      change(store).catchError((Object error) {
        debugPrint('Outer Office: the token store: ${error.runtimeType}');
      }),
    );
  }

  /// Comes back with the token the [tokenStore] kept: the gateway is asked to renew it, and only
  /// its `401` forgets it. A gateway that cannot be reached leaves it for the next start.
  Future<void> restoreSignIn() async {
    final store = tokenStore;
    if (store == null || demo || accessToken != null) return;
    resuming = true;
    notifyListeners();
    try {
      final token = await store.read(apiOrigin);
      if (token == null) return;
      final response = await _client
          .post(
            apiOrigin.resolve('/v1/auth/renew'),
            headers: {'authorization': 'Bearer $token'},
          )
          .timeout(limits.terminal.connectTimeout);
      if (response.statusCode == 200) {
        await _signedIn({
          ...jsonDecode(response.body) as Map<String, dynamic>,
          'token': token,
        });
      } else if (response.statusCode == 401) {
        await store.delete();
        loginError = 'Your sign-in ended. Sign in again.';
      }
    } on Object catch (error) {
      _tokenTimer?.cancel();
      accessToken = null;
      loading = false;
      if (isCertificateRefusal(error)) {
        loginError = certificateRefusedWords(
          await certificateIssuer(apiOrigin),
        );
      }
    } finally {
      resuming = false;
      notifyListeners();
    }
  }

  /// Takes the token of a gateway's answer and reads the board with it.
  Future<void> _signedIn(Map<String, dynamic> body) async {
    await runtimeReady;
    final token = accessToken = body['token'] as String;
    _keep((store) => store.write(apiOrigin, token));
    _preferencesReady = false;
    unawaited(_readDescriptions(token));
    if (deploymentConfig != null) {
      _poll?.cancel();
      try {
        final saved = await _readOoPreferences();
        if (accessToken != token) return;
        _applyPersonalConfig(saved.settings);
      } on Object {
        if (accessToken != token) return;
        _applyPersonalConfig(null);
      }
    }
    _active = true;
    _tokenTimes(body);
    loading = true;
    await refresh();
    if (accessToken != token) return;
    if (deploymentConfig != null) {
      try {
        await _migrateOoPreferences(token);
      } on Object {
        // Keep the historical keys for the next successful sign-in.
      }
      if (accessToken != token) return;
      _cacheLook();
    }
    _preferencesReady = true;
    notifyListeners();
  }

  /// Reads the gateway's word lists and its catalog of views. What it does not serve, being
  /// older than the app, or cannot answer stays as the app was built with.
  Future<void> _readDescriptions(String token) async {
    Future<Object?> read(String path) async {
      try {
        final response = await _client.get(
          apiOrigin.resolve(path),
          headers: {'authorization': 'Bearer $token'},
        );
        return response.statusCode == 200 ? jsonDecode(response.body) : null;
      } on Object {
        return null;
      }
    }

    final (words, catalog) = await (
      read('/v1/user/schemas'),
      read('/v1/user/view-catalog'),
    ).wait;
    if (accessToken != token) return;
    if (catalog != null) {
      try {
        ViewsCatalog.use(ViewsCatalog.parse(catalog));
      } on Object {
        // A catalog of a protocol the app does not read: its own draws what both have.
      }
    }
    if (words == null) return;
    Vocabularies.current = Vocabularies.parse(
      words,
      fallback: Vocabularies.bundled,
    );
    notifyListeners();
  }

  /// Takes the token's times from a gateway's answer and sets its next step.
  void _tokenTimes(Map<String, dynamic> body) {
    _tokenExpiresAt = (body['expires_at'] as num?)?.toDouble();
    _tokenEndsAt = (body['ends_at'] as num?)?.toDouble();
    _tokenTimer?.cancel();
    _tokenTimer = null;
    _endIdleQuestion();
    _idleDeadline = null;
    final before = limits.refresh.renewBefore;
    final expiresAt = _tokenExpiresAt;
    final seconds = (body['expires_in'] as num?)?.toDouble();
    if (before == null || expiresAt == null || seconds == null) return;
    // The idle limit is read off the gateway's own timeline, like `expires_in`, never off this
    // machine's clock.
    final idleAt = (body['idle_ends_at'] as num?)?.toDouble();
    final idleLeft = idleAt == null ? seconds : seconds + (idleAt - expiresAt);
    _idleDeadline = ooClock().add(
      Duration(milliseconds: (idleLeft * 1000).round()),
    );
    // From what the gateway says is left, not `expires_at`: this machine's clock may be hours
    // out, which would renew too late or ask again as soon as each answer came.
    final left = Duration(milliseconds: (seconds * 1000).round());
    final ends = ooClock().add(left);
    final wait = left - before;
    final endsAt = _tokenEndsAt;
    if (endsAt != null && expiresAt >= endsAt) {
      _tokenTimer = Timer(wait, () {
        signInEnding = ends;
        notifyListeners();
      });
      return;
    }
    // A lifetime shorter than `renew_before` is renewed halfway through: renewing at once would
    // ask again as soon as each answer came.
    _tokenTimer = Timer(
      left > Duration.zero
          ? (wait > Duration.zero ? wait : left ~/ 2)
          : limits.refresh.runs ?? limits.refresh.renewRetry,
      left > Duration.zero ? _renewDue : _renewToken,
    );
  }

  /// Asks for more time on the same token (`POST /v1/auth/renew`). Nothing bound to its value
  /// changes, so the chat keeps its socket. Only a 401 ends the sign-in; anything else is tried
  /// again, until the token has ended and the gateway says so.
  Future<void> _renewToken() async {
    final token = accessToken;
    if (token == null) return;
    http.Response? response;
    try {
      response = await _client.post(
        apiOrigin.resolve('/v1/auth/renew'),
        headers: {'authorization': 'Bearer $token'},
      );
    } on Object {
      // Tried again below.
    }
    if (accessToken != token) return;
    if (response?.statusCode == 401) {
      _signedOut('Your sign-in ended. Sign in again.');
      return;
    }
    if (response?.statusCode == 200) {
      try {
        _tokenTimes(jsonDecode(response!.body) as Map<String, dynamic>);
        // The gateway may have been replaced by a newer one since.
        unawaited(_readDescriptions(token));
        return;
      } on Object {
        // An unreadable answer counts as a failed one.
      }
    }
    _tokenTimer = Timer(
      limits.refresh.runs ?? limits.refresh.renewRetry,
      _renewToken,
    );
  }

  Future<void> logout() async {
    final token = accessToken;
    _clearBoard();
    loginError = null;
    notifyListeners();
    if (token != null) {
      try {
        await _client.post(
          apiOrigin.resolve('/v1/auth/logout'),
          headers: {'authorization': 'Bearer $token'},
        );
      } on Object {
        // The in-memory credential is cleared even when the gateway is offline.
      }
    }
  }
}
