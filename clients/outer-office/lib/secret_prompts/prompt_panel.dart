import 'dart:async';

import 'package:coqui_acp/secret.dart';
import 'package:coqui_acp_chat_ui/coqui_acp_chat_ui.dart';
import 'package:material_ui/material_ui.dart';

import 'chain.dart';
import 'service.dart';

/// What the person is asked when a chain ends outside this device's trust store: the
/// certificates it shows, "only this key" first, and one wider answer for each key that signs.
Future<TrustEntry?> askTrust(
  BuildContext context,
  List<TrustChoice> choices,
  String person,
) => showDialog<TrustEntry>(
  context: context,
  builder: (context) {
    TrustEntry entry(TrustChoice choice, TrustReach reach) =>
        TrustEntry(choice.key, reach, DateTime.now().toUtc(), person);
    return AlertDialog(
      key: const ValueKey('trust-dialog'),
      title: const Text('Trust this key?'),
      content: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            const Text(
              'This device does not know who certified it. Check the keys '
              'against what your deployment published.',
            ),
            const SizedBox(height: 12),
            for (final choice in choices)
              Padding(
                padding: const EdgeInsets.only(bottom: 8),
                child: SelectableText('${choice.subject}\n${choice.key}'),
              ),
          ],
        ),
      ),
      actions: [
        TextButton(
          key: const ValueKey('trust-refuse'),
          onPressed: () => Navigator.pop(context),
          child: const Text('Do not trust'),
        ),
        for (final choice in choices.skip(1))
          if (choice.canSign)
            TextButton(
              key: ValueKey('trust-signs-${choice.key}'),
              onPressed: () =>
                  Navigator.pop(context, entry(choice, TrustReach.whatItSigns)),
              child: Text('Trust what ${choice.subject} signs'),
            ),
        FilledButton(
          key: const ValueKey('trust-only'),
          onPressed: () => Navigator.pop(
            context,
            entry(choices.first, TrustReach.onlyThisKey),
          ),
          child: const Text('Trust only this key'),
        ),
      ],
    );
  },
);

class _Ready {
  _Ready(this.checked, this.environment);
  final CheckedIdentity checked;
  final SecretCardEnvironment environment;
}

class _Show {
  _Show(this.open, this.ready) : deliver = ValueNotifier(null);
  final PendingPrompt open;
  final _Ready ready;
  final ValueNotifier<AcpSecretShowDeliver?> deliver;
  PendingPrompt? delivery;
}

/// A Run's secret prompts on its page: whether an Agent waits, who holds the prompts, claim,
/// release and takeover, and each prompt drawn as a card once its chain has been checked. Draws
/// nothing for a Run with no prompts and no claim, or one the person may not answer.
class RunPromptsPanel extends StatefulWidget {
  const RunPromptsPanel({
    required this.service,
    required this.run,
    this.poll = const Duration(seconds: 3),
    this.ask,
    super.key,
  });

  final PromptService service;
  final String run;

  /// How often the prompts are read again; none reads them once.
  final Duration? poll;

  /// How trust is asked; the dialog of [askTrust] where unset.
  final Future<TrustEntry?> Function(BuildContext, List<TrustChoice>)? ask;

  @override
  State<RunPromptsPanel> createState() => _RunPromptsPanelState();
}

class _RunPromptsPanelState extends State<RunPromptsPanel> {
  RunPrompts? _view;
  String? _problem;
  Timer? _timer;
  bool _busy = false;
  final _checks = <String, Future<_Ready>>{};
  final _shows = <String, _Show>{};
  BigInt? _checkedGeneration;

  @override
  void initState() {
    super.initState();
    unawaited(_load());
    final poll = widget.poll;
    if (poll != null) _timer = Timer.periodic(poll, (_) => unawaited(_load()));
  }

  @override
  void dispose() {
    _timer?.cancel();
    for (final show in _shows.values) {
      show.deliver.dispose();
    }
    super.dispose();
  }

  Future<TrustEntry?> _approve(List<TrustChoice> choices) async {
    if (!mounted) return null;
    final ask = widget.ask;
    if (ask != null) return ask(context, choices);
    return askTrust(context, choices, widget.service.person());
  }

  String _words(Object error) => switch (error) {
    ChainRefused(:final reason) => reason,
    PromptHttpRefused(:final reason) => reason,
    _ => 'The prompts could not be read.',
  };

  Future<void> _load() async {
    if (_busy) return;
    try {
      final view = await widget.service.view(widget.run);
      if (!mounted) return;
      _absorb(view);
      setState(() => _view = view);
    } on Object {
      // No prompts, or none this person may read: the page shows nothing of them.
      if (mounted && _view != null) setState(() => _view = null);
    }
  }

  void _absorb(RunPrompts view) {
    if (_checkedGeneration != view.generation) {
      _checks.clear();
      for (final show in _shows.values) {
        show.deliver.dispose();
      }
      _shows.clear();
      _checkedGeneration = view.generation;
    }
    if (view.claim?.yours != true) return;
    for (final prompt in view.prompts) {
      _checks.putIfAbsent(prompt.id, () {
        final check = _check(prompt);
        // A refusal is drawn by the card that waits on it; no one else need listen.
        unawaited(check.then((_) {}, onError: (_) {}));
        return check;
      });
      switch (prompt.kind) {
        case PromptKind.request:
          break;
        case PromptKind.showOpen:
          final ready = _checks[prompt.id]!;
          unawaited(
            ready.then((ready) {
              if (!mounted) return;
              try {
                final request = AcpSecretShowOpen.fromJson(prompt.message);
                final key = request.context.requestId;
                if (!_shows.containsKey(key)) {
                  setState(() => _shows[key] = _Show(prompt, ready));
                }
              } on Object {
                // A malformed show is shown as refused by its own prompt below.
              }
            }, onError: (_) {}),
          );
        case PromptKind.showDeliver:
          unawaited(
            _checks[prompt.id]!.then((_) {
              if (!mounted) return;
              try {
                final deliver = AcpSecretShowDeliver.fromJson(prompt.message);
                final show = _shows[deliver.requestId];
                if (show != null && show.delivery == null) {
                  show.delivery = prompt;
                  show.deliver.value = deliver;
                }
              } on Object {
                // Nothing to show: the card says so when it times out.
              }
            }, onError: (_) {}),
          );
      }
    }
  }

  Future<_Ready> _check(PendingPrompt prompt) async {
    final checked = await widget.service.station(prompt, approve: _approve);
    final prover = (await widget.service.signer()).prover;
    return _Ready(
      checked,
      SecretCardEnvironment(
        prover: prover,
        verifier: AcpSecretVerifier(own: prover.id, known: [checked.id]),
        expected: checked.id,
        now: widget.service.seconds,
        host: prompt.station,
      ),
    );
  }

  Future<void> _act(Future<RunPrompts> Function() action) async {
    setState(() {
      _busy = true;
      _problem = null;
    });
    try {
      final view = await action();
      if (!mounted) return;
      _absorb(view);
      setState(() => _view = view);
    } on Object catch (error) {
      if (mounted) setState(() => _problem = _words(error));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _claim(RunPrompts view, {required bool takeOver}) async {
    if (takeOver) {
      final who = view.claim?.person ?? 'someone';
      final yes = await showDialog<bool>(
        context: context,
        builder: (context) => AlertDialog(
          key: const ValueKey('takeover-dialog'),
          title: const Text('Take over this Run\'s prompts?'),
          content: Text(
            '$who holds them now. They will no longer be able to answer, and '
            'what is waiting for them is asked again of this device.',
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(context, false),
              child: const Text('Keep it as it is'),
            ),
            FilledButton(
              key: const ValueKey('takeover-confirm'),
              onPressed: () => Navigator.pop(context, true),
              child: const Text('Take over'),
            ),
          ],
        ),
      );
      if (yes != true) return;
    }
    await _act(
      () => widget.service.claim(widget.run, view.generation, _approve),
    );
  }

  Future<void> _answer(PendingPrompt prompt, Map<String, Object?> reply) async {
    try {
      await widget.service.answer(widget.run, prompt, reply);
      await _load();
    } on Object catch (error) {
      if (mounted) setState(() => _problem = _words(error));
    }
  }

  Widget _prompt(PendingPrompt prompt) {
    final ready = _checks[prompt.id];
    if (ready == null || prompt.kind == PromptKind.showDeliver) {
      return const SizedBox.shrink();
    }
    return FutureBuilder<_Ready>(
      key: ValueKey('prompt-${prompt.id}'),
      future: ready,
      builder: (context, snapshot) {
        if (snapshot.hasError) {
          return Card(
            child: ListTile(
              key: ValueKey('refused-${prompt.id}'),
              leading: const Icon(Icons.gpp_bad_outlined),
              title: const Text(
                'This prompt was refused and nothing was sealed.',
              ),
              subtitle: Text(_words(snapshot.error!)),
            ),
          );
        }
        final done = snapshot.data;
        if (done == null) return const LinearProgressIndicator();
        if (prompt.kind == PromptKind.showOpen) return const SizedBox.shrink();
        try {
          final request = AcpSecretRequestParams.fromJson(prompt.message);
          return Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              _chain(done.checked, prompt.id),
              SecretRequestCard(
                request: request,
                environment: done.environment,
                onReply: (reply) => unawaited(_answer(prompt, reply.toJson())),
              ),
            ],
          );
        } on Object {
          return Card(
            child: ListTile(
              key: ValueKey('refused-${prompt.id}'),
              title: const Text(
                'This prompt is not a request this app can draw.',
              ),
            ),
          );
        }
      },
    );
  }

  Widget _chain(CheckedIdentity checked, String id) => Padding(
    padding: const EdgeInsets.fromLTRB(16, 4, 16, 0),
    child: Text(
      'Checked: ${checked.chain.map((c) => c.subject).join(' certified by ')}',
      key: ValueKey('chain-$id'),
      style: Theme.of(context).textTheme.labelSmall,
    ),
  );

  Widget _show(String key, _Show show) => Column(
    key: ValueKey('show-$key'),
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      _chain(show.ready.checked, show.open.id),
      SecretShowCard(
        open: AcpSecretShowOpen.fromJson(show.open.message),
        environment: show.ready.environment,
        deliver: show.deliver,
        agent: 'The Agent',
        onReady: (opened) => unawaited(_answer(show.open, opened.toJson())),
        onDone: (shown) {
          final delivery = show.delivery;
          if (delivery != null) {
            unawaited(_answer(delivery, acpSecretShowDone(shown: shown)));
          }
          setState(() => _shows.remove(key));
        },
      ),
    ],
  );

  @override
  Widget build(BuildContext context) {
    final view = _view;
    if (view == null) return const SizedBox.shrink();
    final claim = view.claim;
    final mine = claim?.yours == true;
    if (claim == null &&
        !view.wanted &&
        view.ended == null &&
        view.pending == 0) {
      return const SizedBox.shrink();
    }
    final text = Theme.of(context).textTheme;
    return Card(
      key: const ValueKey('run-prompts'),
      margin: const EdgeInsets.only(bottom: 12),
      child: Padding(
        padding: const EdgeInsets.all(12),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                const Icon(Icons.lock_outline),
                const SizedBox(width: 8),
                Text('Secret prompts', style: text.titleSmall),
                if (view.wanted && claim == null) ...[
                  const SizedBox(width: 8),
                  const Badge(
                    key: ValueKey('wanted-badge'),
                    label: Text('Waiting for you'),
                  ),
                ],
              ],
            ),
            const SizedBox(height: 8),
            if (claim == null)
              Text(
                view.ended == null
                    ? 'No device holds this Run\'s prompts.'
                    : 'Your hold on this Run\'s prompts ended (${view.ended}).',
              )
            else if (mine)
              Text('This device holds the prompts (${view.pending} waiting).')
            else
              Text('${claim.person} holds the prompts on another device.'),
            const SizedBox(height: 8),
            Wrap(
              spacing: 8,
              children: [
                if (!mine)
                  FilledButton(
                    key: const ValueKey('claim-prompts'),
                    onPressed: _busy
                        ? null
                        : () =>
                              unawaited(_claim(view, takeOver: claim != null)),
                    child: Text(
                      claim == null ? 'Answer on this device' : 'Take over',
                    ),
                  ),
                if (mine)
                  OutlinedButton(
                    key: const ValueKey('release-prompts'),
                    onPressed: _busy
                        ? null
                        : () => unawaited(
                            _act(() => widget.service.release(widget.run)),
                          ),
                    child: const Text('Release'),
                  ),
              ],
            ),
            if (_problem != null)
              Padding(
                padding: const EdgeInsets.only(top: 8),
                child: Text(
                  _problem!,
                  key: const ValueKey('prompts-problem'),
                  style: text.bodySmall?.copyWith(
                    color: Theme.of(context).colorScheme.error,
                  ),
                ),
              ),
            if (mine) ...[
              for (final prompt in view.prompts) _prompt(prompt),
              for (final MapEntry(:key, :value) in _shows.entries)
                _show(key, value),
            ],
          ],
        ),
      ),
    );
  }
}
