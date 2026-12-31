import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../main.dart';
import '../theme/oo_theme.dart';
import '../wire/vocabularies.dart';

/// What a Station's host did when asked, as Headquarters answered: it ran, it waits for a
/// person's decision, or the repair profile refused it.
class StationHostOutcome {
  const StationHostOutcome({
    required this.kind,
    this.verb,
    this.ok = false,
    this.code,
    this.stdout = '',
    this.stderr = '',
    this.truncated = false,
    this.timedOut = false,
    this.request,
    this.rule,
    this.reason,
  });

  /// `ran`, `waiting` or `refused`.
  final String kind;
  final String? verb;
  final bool ok;
  final int? code;

  /// What the host printed: data written outside AI6, never an instruction.
  final String stdout;
  final String stderr;
  final bool truncated;
  final bool timedOut;

  /// The request a person decides, for `waiting`.
  final StationRepairRequest? request;

  /// The repair profile's rule that asked for a decision, for `waiting`.
  final String? rule;

  /// Why the profile refused, for `refused`.
  final String? reason;

  factory StationHostOutcome.fromJson(Map<String, dynamic> json) =>
      StationHostOutcome(
        kind: json['outcome'] as String,
        verb: json['verb'] as String?,
        ok: json['ok'] as bool? ?? false,
        code: (json['code'] as num?)?.toInt(),
        stdout: json['stdout'] as String? ?? '',
        stderr: json['stderr'] as String? ?? '',
        truncated: json['truncated'] as bool? ?? false,
        timedOut: json['timed_out'] as bool? ?? false,
        request: json['request'] is Map<String, dynamic>
            ? StationRepairRequest.fromJson(
                json['request'] as Map<String, dynamic>,
              )
            : null,
        rule: json['rule'] as String?,
        reason: json['reason'] as String?,
      );

  factory StationHostOutcome.demo(String stationId, String what) =>
      what == 'repair'
      ? StationHostOutcome(
          kind: 'waiting',
          rule: 'repair.unattended',
          request: StationRepairRequest.demo(stationId).first,
        )
      : const StationHostOutcome(
          kind: 'ran',
          verb: 'status',
          ok: true,
          code: 0,
          stdout: '{"ok":true,"current":"r4"}',
        );
}

/// A request for a person's decision on a repair of a Station's host.
class StationRepairRequest {
  const StationRepairRequest({
    required this.id,
    required this.station,
    required this.verb,
    required this.args,
    required this.askedBy,
    required this.reason,
    required this.state,
    this.decidedBy,
    this.decisionNote,
  });

  final String id;
  final String station;
  final String verb;
  final List<String> args;
  final String askedBy;
  final String reason;

  /// `pending`, `approved`, `denied`, `taken` or `lapsed`.
  final String state;
  final String? decidedBy;
  final String? decisionNote;

  factory StationRepairRequest.fromJson(Map<String, dynamic> json) =>
      StationRepairRequest(
        id: json['id'] as String,
        station: json['station'] as String,
        verb: json['verb'] as String,
        args: ((json['args'] as List<dynamic>?) ?? const []).cast<String>(),
        askedBy: json['asked_by'] as String? ?? '',
        reason: json['reason'] as String? ?? '',
        state: json['state'] as String? ?? 'pending',
        decidedBy: json['decided_by'] as String?,
        decisionNote: json['decision_note'] as String?,
      );

  StationRepairRequest decided(bool approve) => StationRepairRequest(
    id: id,
    station: station,
    verb: verb,
    args: args,
    askedBy: askedBy,
    reason: reason,
    state: approve ? 'approved' : 'denied',
    decidedBy: 'person:demo',
  );

  static List<StationRepairRequest> demo(String stationId) => [
    StationRepairRequest(
      id: 'repair-demo',
      station: stationId,
      verb: 'install',
      args: const ['r5', '/srv/ai6/r5.json'],
      askedBy: 'charge:m',
      reason: 'r5 fixes the check-in',
      state: 'pending',
    ),
  ];
}

/// The host of one Station: what it says of itself, its log, the repairs a person may ask, and the
/// requests that wait for a decision (`station.host`, and `approval.decide` to decide).
class StationHostPanel extends StatefulWidget {
  const StationHostPanel({
    required this.board,
    required this.station,
    super.key,
  });

  final MissionBoard board;
  final StationSummary station;

  @override
  State<StationHostPanel> createState() => _StationHostPanelState();
}

class _StationHostPanelState extends State<StationHostPanel> {
  final _lines = TextEditingController(text: '100');
  final _release = TextEditingController();
  final _manifest = TextEditingController();
  final _manifestHash = TextEditingController();
  final _reason = TextEditingController();
  String _verb = Vocabularies.current.stationRepairVerbs.words.first;
  bool _loading = true;
  bool _busy = false;
  String? _error;
  StationHostOutcome? _outcome;
  List<StationRepairRequest> _requests = const [];

  String get _stationId => widget.station.stationId;

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void didUpdateWidget(StationHostPanel oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.station.stationId != widget.station.stationId) {
      _outcome = null;
      _load();
    }
  }

  @override
  void dispose() {
    _lines.dispose();
    _release.dispose();
    _manifest.dispose();
    _manifestHash.dispose();
    _reason.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    if (!widget.board.demo && !widget.board.canHostStation(_stationId)) {
      setState(() {
        _loading = false;
        _requests = const [];
        _error = 'Requires station.host on station:$_stationId.';
      });
      return;
    }
    setState(() {
      _loading = true;
      _error = null;
    });
    try {
      final requests = await widget.board.loadStationRepairRequests(_stationId);
      if (!mounted) return;
      setState(() {
        _loading = false;
        _requests = requests;
      });
    } catch (error) {
      if (!mounted) return;
      setState(() {
        _loading = false;
        _error = error.toString();
      });
    }
  }

  Future<void> _run(Future<void> Function() work) async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await work();
    } catch (error) {
      if (!mounted) return;
      setState(() => _error = error.toString());
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _ask(String what, [Map<String, Object?>? body]) => _run(
    () async {
      final outcome = await widget.board.askStationHost(
        _stationId,
        what,
        body: body,
      );
      final requests = await widget.board.loadStationRepairRequests(_stationId);
      if (!mounted) return;
      setState(() {
        _outcome = outcome;
        _requests = requests;
      });
    },
  );

  Future<void> _logs() {
    final lines = int.tryParse(_lines.text.trim());
    return _ask('logs', {if (lines != null && lines > 0) 'lines': lines});
  }

  Future<void> _repair() {
    String text(TextEditingController c) => c.text.trim();
    final ask = <String, Object?>{
      'verb': _verb,
      if (_verb == 'rollback' || _verb == 'install')
        if (text(_release).isNotEmpty) 'release': text(_release),
      if (_verb == 'install') ...{
        'manifest': text(_manifest),
        'manifest_sha256': text(_manifestHash),
      },
    };
    return _ask('repair', {'ask': ask, 'reason': text(_reason)});
  }

  Future<void> _decide(StationRepairRequest request, bool approve) => _run(
    () async {
      await widget.board.decideStationRepair(
        _stationId,
        request.id,
        approve: approve,
      );
      final requests = await widget.board.loadStationRepairRequests(_stationId);
      if (!mounted) return;
      setState(() => _requests = requests);
    },
  );

  Widget _result(OoTokens tokens, TextTheme textTheme) {
    final outcome = _outcome;
    if (outcome == null) return const SizedBox.shrink();
    switch (outcome.kind) {
      case 'waiting':
        return Card(
          key: const ValueKey('host-waiting'),
          child: Padding(
            padding: const EdgeInsets.all(12),
            child: Text(
              'Waits for a person\'s decision: request '
              '${outcome.request?.id ?? '?'} (${outcome.rule ?? 'the repair profile'}).',
            ),
          ),
        );
      case 'refused':
        return Card(
          key: const ValueKey('host-refused'),
          color: tokens.danger.withValues(alpha: 0.12),
          child: Padding(
            padding: const EdgeInsets.all(12),
            child: Text(
              'Refused: ${outcome.reason ?? 'by the repair profile'}',
              style: TextStyle(color: tokens.danger),
            ),
          ),
        );
      default:
        return Card(
          key: const ValueKey('host-output'),
          child: Padding(
            padding: const EdgeInsets.all(12),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  outcome.ok
                      ? '${outcome.verb ?? 'The command'} ran'
                      : outcome.timedOut
                      ? '${outcome.verb ?? 'The command'} ran out of time'
                      : '${outcome.verb ?? 'The command'} ended with exit code '
                            '${outcome.code ?? 'none'}',
                  style: textTheme.titleSmall,
                ),
                const SizedBox(height: 4),
                Text(
                  'What the host printed. It is data written on that host.',
                  style: textTheme.bodySmall,
                ),
                const SizedBox(height: 8),
                SelectableText(outcome.stdout),
                if (outcome.stderr.isNotEmpty) SelectableText(outcome.stderr),
                if (outcome.truncated) const Text('(the output was cut)'),
              ],
            ),
          ),
        );
    }
  }

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    final textTheme = Theme.of(context).textTheme;
    final mayDecide =
        widget.board.demo || widget.board.canDecideRepairOn(_stationId);
    return ListView(
      padding: const EdgeInsets.all(24),
      children: [
        Row(
          children: [
            Expanded(
              child: Text(
                'Host of Station $_stationId',
                style: textTheme.titleMedium,
              ),
            ),
            OutlinedButton.icon(
              onPressed: _loading || _busy ? null : _load,
              icon: const Icon(Icons.refresh, size: 16),
              label: const Text('Refresh'),
            ),
          ],
        ),
        const SizedBox(height: 12),
        if (_loading || _busy) const LinearProgressIndicator(),
        if (_error != null)
          Card(
            color: tokens.danger.withValues(alpha: 0.12),
            child: Padding(
              padding: const EdgeInsets.all(12),
              child: Text(_error!, style: TextStyle(color: tokens.danger)),
            ),
          ),
        Wrap(
          spacing: 8,
          runSpacing: 8,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            FilledButton(
              key: const ValueKey('host-status-button'),
              onPressed: _busy ? null : () => _ask('status'),
              child: const Text('Status'),
            ),
            SizedBox(
              width: 90,
              child: TextField(
                key: const ValueKey('host-lines-input'),
                controller: _lines,
                decoration: const InputDecoration(
                  labelText: 'Lines',
                  border: OutlineInputBorder(),
                ),
              ),
            ),
            FilledButton(
              key: const ValueKey('host-logs-button'),
              onPressed: _busy ? null : _logs,
              child: const Text('Read the log'),
            ),
          ],
        ),
        const SizedBox(height: 16),
        Card(
          child: Padding(
            padding: const EdgeInsets.all(16),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text('Repair', style: textTheme.titleSmall),
                const SizedBox(height: 4),
                Text(
                  'The repair profile in force says whether a verb runs, waits for a person\'s decision or is refused.',
                  style: textTheme.bodySmall,
                ),
                const SizedBox(height: 8),
                Wrap(
                  spacing: 8,
                  runSpacing: 8,
                  crossAxisAlignment: WrapCrossAlignment.center,
                  children: [
                    DropdownButton<String>(
                      key: const ValueKey('host-verb'),
                      value: _verb,
                      items: [
                        for (final verb
                            in Vocabularies.current.stationRepairVerbs
                                .including([_verb]))
                          DropdownMenuItem(value: verb, child: Text(verb)),
                      ],
                      onChanged: _busy
                          ? null
                          : (verb) => setState(() => _verb = verb ?? _verb),
                    ),
                    if (_verb == 'rollback' || _verb == 'install')
                      SizedBox(
                        width: 160,
                        child: TextField(
                          key: const ValueKey('host-release-input'),
                          controller: _release,
                          decoration: const InputDecoration(
                            labelText: 'Release',
                            border: OutlineInputBorder(),
                          ),
                        ),
                      ),
                    if (_verb == 'install') ...[
                      SizedBox(
                        width: 240,
                        child: TextField(
                          key: const ValueKey('host-manifest-input'),
                          controller: _manifest,
                          decoration: const InputDecoration(
                            labelText: 'Manifest path on the host',
                            border: OutlineInputBorder(),
                          ),
                        ),
                      ),
                      SizedBox(
                        width: 320,
                        child: TextField(
                          key: const ValueKey('host-manifest-hash-input'),
                          controller: _manifestHash,
                          decoration: const InputDecoration(
                            labelText: 'Manifest SHA-256',
                            border: OutlineInputBorder(),
                          ),
                        ),
                      ),
                    ],
                    SizedBox(
                      width: 260,
                      child: TextField(
                        key: const ValueKey('host-reason-input'),
                        controller: _reason,
                        decoration: const InputDecoration(
                          labelText: 'Why',
                          border: OutlineInputBorder(),
                        ),
                      ),
                    ),
                    FilledButton(
                      key: const ValueKey('host-repair-button'),
                      onPressed: _busy ? null : _repair,
                      child: const Text('Ask'),
                    ),
                  ],
                ),
              ],
            ),
          ),
        ),
        const SizedBox(height: 12),
        _result(tokens, textTheme),
        const SizedBox(height: 16),
        Text('Requests for a decision', style: textTheme.titleSmall),
        const SizedBox(height: 8),
        if (_requests.isEmpty && !_loading)
          const Text('No request waits for a decision on this host.'),
        for (final request in _requests)
          Card(
            key: ValueKey('host-request-${request.id}'),
            child: ListTile(
              title: Text(
                '${request.verb} ${request.args.join(' ')} · ${request.state}',
              ),
              subtitle: Text(
                'Asked by ${request.askedBy}: ${request.reason}'
                '${request.decidedBy == null ? '' : ' · decided by ${request.decidedBy}'}',
              ),
              trailing: request.state == 'pending' && mayDecide
                  ? Wrap(
                      spacing: 8,
                      children: [
                        FilledButton(
                          key: ValueKey('host-approve-${request.id}'),
                          onPressed: _busy
                              ? null
                              : () => _decide(request, true),
                          child: const Text('Approve'),
                        ),
                        OutlinedButton(
                          key: ValueKey('host-deny-${request.id}'),
                          onPressed: _busy
                              ? null
                              : () => _decide(request, false),
                          child: const Text('Refuse'),
                        ),
                      ],
                    )
                  : null,
            ),
          ),
      ],
    );
  }
}
