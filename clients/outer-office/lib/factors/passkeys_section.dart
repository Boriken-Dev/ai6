import 'dart:async';
import 'dart:convert';

import 'package:http/http.dart' as http;
import 'package:material_ui/material_ui.dart';

import '../access/passkey_credentials.dart';
import '../main.dart';
import '../shell/oo_freshness.dart';
import '../theme/oo_theme.dart';

/// One passkey of the signed-in person, as `GET /v1/user/passkeys` lists it.
class PasskeyEntry {
  const PasskeyEntry({
    required this.id,
    required this.label,
    required this.madeUnix,
    required this.usedUnix,
    required this.disabled,
    required this.synced,
    this.openedThisSignIn = false,
  });

  final String id;
  final String? label;
  final int? madeUnix;
  final int? usedUnix;
  final bool disabled;
  final bool? synced;

  /// Whether this sign-in was opened with it: removing it ends this sign-in too.
  final bool openedThisSignIn;

  factory PasskeyEntry.fromJson(Map<String, dynamic> json) => PasskeyEntry(
    id: json['id'] as String,
    label: json['label'] as String?,
    madeUnix: (json['made_unix'] as num?)?.toInt(),
    usedUnix: (json['used_unix'] as num?)?.toInt(),
    disabled: json['disabled'] == true,
    synced: json['synced'] as bool?,
    openedThisSignIn: json['opened_this_sign_in'] == true,
  );
}

/// The sign-ins a removed passkey ended, as the gateway counted them.
class PasskeyEnded {
  const PasskeyEnded({
    required this.opened,
    required this.unknown,
    required this.thisSignIn,
  });

  final int opened;

  /// Sign-ins of a passkey nothing says which, ended because they may be this one.
  final int unknown;
  final bool thisSignIn;

  factory PasskeyEnded.fromJson(Map<String, dynamic> json) => PasskeyEnded(
    opened: (json['opened'] as num?)?.toInt() ?? 0,
    unknown: (json['unknown'] as num?)?.toInt() ?? 0,
    thisSignIn: json['this_sign_in'] == true,
  );

  /// What the person is told after the removal.
  String get words {
    final total = opened + unknown;
    final signIns = total == 1 ? '1 sign-in' : '$total sign-ins';
    final unsure = unknown == 0
        ? ''
        : ' $unknown of them used a passkey the gateway could not tell apart, so they ended too.';
    final here = thisSignIn ? ' This sign-in ended: sign in again.' : '';
    return 'Removed. $signIns ended.$unsure$here';
  }
}

/// What the gateway says of the signed-in person's passkeys.
class PasskeyState {
  const PasskeyState({
    required this.configured,
    required this.passkeys,
    required this.mayRegister,
    this.ended,
  });

  final bool configured;
  final List<PasskeyEntry> passkeys;
  final bool mayRegister;

  /// Set in the answer to a removal: the sign-ins it ended.
  final PasskeyEnded? ended;

  factory PasskeyState.fromJson(Map<String, dynamic> json) => PasskeyState(
    configured: json['configured'] == true,
    passkeys: [
      for (final entry in (json['passkeys'] as List<dynamic>? ?? const []))
        PasskeyEntry.fromJson(entry as Map<String, dynamic>),
    ],
    mayRegister: json['may_register'] == true,
    ended: json['ended'] is Map<String, dynamic>
        ? PasskeyEnded.fromJson(json['ended'] as Map<String, dynamic>)
        : null,
  );
}

/// A change the gateway or the device refused, in words.
class PasskeyChangeRefused implements Exception {
  const PasskeyChangeRefused(this.reason);

  final String reason;

  @override
  String toString() => reason;
}

/// The signed-in person's own passkeys, through `/v1/user/passkeys`.
class PasskeysApi {
  const PasskeysApi(this.board);

  final MissionBoard board;

  PasskeyChangeRefused _refused(http.Response response) {
    var reason = 'The gateway refused it (HTTP ${response.statusCode}).';
    try {
      final body = jsonDecode(response.body);
      if (body is Map && body['error'] is String) {
        reason = body['error'] as String;
      }
    } on FormatException {
      // The gateway's plain refusals have no body.
    }
    return PasskeyChangeRefused(reason);
  }

  PasskeyState _state(http.Response response) {
    if (response.statusCode != 200) throw _refused(response);
    return PasskeyState.fromJson(
      jsonDecode(response.body) as Map<String, dynamic>,
    );
  }

  Future<PasskeyState> list() async =>
      _state(await board.accessRequest('GET', '/v1/user/passkeys'));

  /// Makes a passkey on this device: the gateway's options go to the device as they came, and
  /// the device's answer goes back as text, with the [label] the person chose.
  Future<PasskeyState> add(String? label) async {
    final begun = await board.accessRequest('POST', '/v1/user/passkeys/begin');
    if (begun.statusCode != 200) throw _refused(begun);
    final options =
        (jsonDecode(begun.body) as Map<String, dynamic>)['options'] as String;
    final String answer;
    try {
      answer = await board.passkeyCredentials.create(options);
    } on PasskeyRefused catch (error) {
      throw PasskeyChangeRefused(error.reason);
    }
    return _state(
      await board.accessRequest(
        'POST',
        '/v1/user/passkeys/finish',
        body: {
          'answer': answer,
          if (label != null && label.isNotEmpty) 'label': label,
        },
      ),
    );
  }

  Future<PasskeyState> rename(String id, String label) async => _state(
    await board.accessRequest(
      'PATCH',
      '/v1/user/passkeys/${Uri.encodeComponent(id)}',
      body: {'label': label},
    ),
  );

  Future<PasskeyState> remove(String id) async => _state(
    await board.accessRequest(
      'DELETE',
      '/v1/user/passkeys/${Uri.encodeComponent(id)}',
    ),
  );
}

/// The Passkeys section of the person's own profile: the passkeys they hold, with add, rename
/// and remove. Only a browser has WebAuthn, so a desktop build says passkeys are a web sign-in
/// and shows nothing to press.
class PasskeysSection extends StatefulWidget {
  const PasskeysSection({required this.board, super.key});

  final MissionBoard board;

  @override
  State<PasskeysSection> createState() => _PasskeysSectionState();
}

class _PasskeysSectionState extends State<PasskeysSection> {
  PasskeyState? _state;
  String? _error;
  String? _note;
  bool _busy = false;

  PasskeysApi get _api => PasskeysApi(widget.board);

  bool get _here => widget.board.passkeyCredentials.available;

  @override
  void initState() {
    super.initState();
    if (_here) unawaited(_load());
  }

  Future<void> _load() async {
    await _run(_api.list);
  }

  /// Runs one request and takes the list it answers; its refusal is shown in the gateway's words.
  Future<void> _run(Future<PasskeyState> Function() change) async {
    setState(() {
      _busy = true;
      _error = null;
      _note = null;
    });
    try {
      final state = await change();
      if (mounted) setState(() => _state = state);
    } on PasskeyChangeRefused catch (error) {
      if (mounted) setState(() => _error = error.reason);
    } on Object {
      if (mounted) setState(() => _error = 'Passkeys are unavailable.');
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<String?> _ask({
    required String title,
    required String action,
    String initial = '',
  }) => showDialog<String>(
    context: context,
    builder: (context) =>
        _NameDialog(title: title, action: action, initial: initial),
  );

  Future<void> _add() async {
    final label = await _ask(title: 'Add a passkey', action: 'Add');
    if (label == null) return;
    await _run(() => _api.add(label.trim()));
  }

  Future<void> _rename(PasskeyEntry entry) async {
    final label = await _ask(
      title: 'Rename passkey',
      action: 'Rename',
      initial: entry.label ?? '',
    );
    if (label == null || label.trim().isEmpty) return;
    await _run(() => _api.rename(entry.id, label.trim()));
  }

  Future<void> _remove(PasskeyEntry entry) async {
    final sure = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Remove this passkey?'),
        content: Text(
          key: const ValueKey('passkey-remove-warning'),
          '${entry.label ?? 'This passkey'} will no longer sign you in, and '
          'every sign-in it opened ends, on every device and gateway'
          '${entry.openedThisSignIn ? ', this one included: you will have to sign in again' : ''}. '
          'A sign-in by a passkey the gateway cannot tell apart (one made '
          'before it kept which) ends too. '
          'Sign-ins made another way, and API keys you made, stay.',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context, false),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(context, true),
            child: const Text('Remove'),
          ),
        ],
      ),
    );
    if (sure != true) return;
    await _run(() => _api.remove(entry.id));
    final ended = _state?.ended;
    if (mounted && ended != null && _error == null) {
      setState(() => _note = ended.words);
    }
  }

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    final muted = Theme.of(context).textTheme.bodySmall
        ?.copyWith(color: tokens.muted);
    final state = _state;
    if (_here && state != null && !state.configured) {
      return const SizedBox.shrink();
    }
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Semantics(
          header: true,
          child: Text(
            'Passkeys',
            style: Theme.of(context).textTheme.titleSmall,
          ),
        ),
        const SizedBox(height: 4),
        if (!_here)
          Text(
            'Passkeys are a web sign-in. Open Outer Office in a browser to '
            'add or remove one.',
            key: const ValueKey('passkeys-web-only'),
            style: muted,
          )
        else ...[
          if (_error != null)
            Semantics(
              liveRegion: true,
              child: Text(_error!, style: TextStyle(color: tokens.danger)),
            ),
          if (_note != null)
            Semantics(
              liveRegion: true,
              child: Text(
                _note!,
                key: const ValueKey('passkeys-ended'),
                style: muted,
              ),
            ),
          if (state == null && _error == null)
            const Padding(
              padding: EdgeInsets.symmetric(vertical: 8),
              child: LinearProgressIndicator(),
            ),
          if (state != null) ...[
            if (state.passkeys.isEmpty)
              Text('No passkeys yet.', style: muted)
            else
              for (final entry in state.passkeys)
                _PasskeyRow(
                  entry: entry,
                  busy: _busy,
                  onRename: () => _rename(entry),
                  onRemove: () => _remove(entry),
                ),
            const SizedBox(height: 8),
            if (state.mayRegister)
              Align(
                alignment: Alignment.centerLeft,
                child: OutlinedButton(
                  onPressed: _busy ? null : _add,
                  child: const Text('Add a passkey'),
                ),
              )
            else
              Text(
                'Your sign-in policy does not let this sign-in add a passkey.',
                style: muted,
              ),
          ],
        ],
      ],
    );
  }
}

class _PasskeyRow extends StatelessWidget {
  const _PasskeyRow({
    required this.entry,
    required this.busy,
    required this.onRename,
    required this.onRemove,
  });

  final PasskeyEntry entry;
  final bool busy;
  final VoidCallback onRename;
  final VoidCallback onRemove;

  @override
  Widget build(BuildContext context) {
    final muted = Theme.of(context).textTheme.bodySmall
        ?.copyWith(color: OoTokens.of(context).muted);
    final name = entry.label ?? 'Passkey';
    final used = entry.usedUnix;
    return Padding(
      padding: const EdgeInsets.only(top: 8),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(name),
                OoTime(entry.madeUnix?.toDouble(), prefix: 'Made '),
                used == null
                    ? Text('Last used: never used', style: muted)
                    : OoTime(used.toDouble(), prefix: 'Last used '),
                if (entry.synced == true) Text('Synced', style: muted),
                if (entry.disabled) Text('Disabled', style: muted),
              ],
            ),
          ),
          IconButton(
            tooltip: 'Rename $name',
            icon: const Icon(Icons.edit_outlined),
            onPressed: busy ? null : onRename,
          ),
          IconButton(
            tooltip: 'Remove $name',
            icon: const Icon(Icons.delete_outline),
            onPressed: busy ? null : onRemove,
          ),
        ],
      ),
    );
  }
}

/// Asks for a name for a passkey; answers the text, or `null` when cancelled.
class _NameDialog extends StatefulWidget {
  const _NameDialog({
    required this.title,
    required this.action,
    required this.initial,
  });

  final String title;
  final String action;
  final String initial;

  @override
  State<_NameDialog> createState() => _NameDialogState();
}

class _NameDialogState extends State<_NameDialog> {
  late final _name = TextEditingController(text: widget.initial);

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: Text(widget.title),
    content: TextField(
      controller: _name,
      autofocus: true,
      decoration: const InputDecoration(labelText: 'Name'),
      onSubmitted: (_) => Navigator.pop(context, _name.text),
    ),
    actions: [
      TextButton(
        onPressed: () => Navigator.pop(context),
        child: const Text('Cancel'),
      ),
      FilledButton(
        onPressed: () => Navigator.pop(context, _name.text),
        child: Text(widget.action),
      ),
    ],
  );
}
