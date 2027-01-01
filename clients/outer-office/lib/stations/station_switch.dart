import 'package:material_ui/material_ui.dart';

import '../main.dart';
import '../shell/oo_notices.dart';

/// Whether a Station is meant to be there: on, or off for a reason a person gives.
class StationSwitch extends StatefulWidget {
  const StationSwitch({required this.board, required this.station, super.key});

  final MissionBoard board;
  final StationSummary station;

  @override
  State<StationSwitch> createState() => _StationSwitchState();
}

class _StationSwitchState extends State<StationSwitch> {
  bool _busy = false;

  String get _id => widget.station.stationId;

  Future<void> _turn(bool on) async {
    final notices = OoNotice.of(context);
    final off = on
        ? null
        : await showDialog<_Off>(
            context: context,
            builder: (context) => _TurnOffDialog(stationId: _id),
          );
    if (!on && off == null || !mounted) return;
    setState(() => _busy = true);
    try {
      if (off != null) {
        await widget.board.turnStationOff(
          _id,
          reason: off.reason,
          time: off.time,
        );
      } else {
        await widget.board.turnStationOn(_id);
      }
      await widget.board.refresh();
    } on Object catch (error) {
      notices.error('$error');
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final on = widget.station.stopped == null;
    final may =
        !widget.board.demo && widget.board.canConfigureStation(_id) && !_busy;
    return Card(
      child: SwitchListTile(
        key: const ValueKey('station-switch'),
        value: on,
        onChanged: may ? _turn : null,
        title: Text(on ? 'On' : 'Off'),
        subtitle: Text(
          on
              ? 'It takes Missions, and its silence is reported and repaired.'
              : 'It takes no new Missions, and its silence is not reported.',
        ),
      ),
    );
  }
}

typedef _Off = ({String reason, Duration? time});

class _TurnOffDialog extends StatefulWidget {
  const _TurnOffDialog({required this.stationId});

  final String stationId;

  @override
  State<_TurnOffDialog> createState() => _TurnOffDialogState();
}

class _TurnOffDialogState extends State<_TurnOffDialog> {
  static const _times = <(String, Duration?)>[
    ('Until it is turned on', null),
    ('For 15 minutes', Duration(minutes: 15)),
    ('For 1 hour', Duration(hours: 1)),
    ('For 8 hours', Duration(hours: 8)),
  ];

  final _reason = TextEditingController();
  Duration? _time;

  @override
  void dispose() {
    _reason.dispose();
    super.dispose();
  }

  void _done() {
    final reason = _reason.text.trim();
    if (reason.isEmpty) return;
    Navigator.of(context).pop((reason: reason, time: _time));
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: Text('Turn ${widget.stationId} off?'),
    content: SingleChildScrollView(
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          const Text(
            'It takes no new Missions, and nobody repairs it or is told that '
            'it is silent. The Runs it has go on.',
          ),
          const SizedBox(height: 16),
          TextField(
            key: const ValueKey('station-off-reason'),
            controller: _reason,
            autofocus: true,
            decoration: const InputDecoration(
              labelText: 'Reason',
              border: OutlineInputBorder(),
            ),
            onChanged: (_) => setState(() {}),
            onSubmitted: (_) => _done(),
          ),
          const SizedBox(height: 12),
          DropdownButtonFormField<Duration?>(
            key: const ValueKey('station-off-time'),
            initialValue: _time,
            isExpanded: true,
            decoration: InputDecoration(
              labelText: 'How long',
              helperText: _time == null
                  ? null
                  : 'It is on before then when it was away and is back.',
              helperMaxLines: 2,
              border: const OutlineInputBorder(),
            ),
            items: [
              for (final (word, time) in _times)
                DropdownMenuItem(value: time, child: Text(word)),
            ],
            onChanged: (time) => setState(() => _time = time),
          ),
        ],
      ),
    ),
    actions: [
      TextButton(
        onPressed: () => Navigator.of(context).pop(),
        child: const Text('Cancel'),
      ),
      FilledButton(
        key: const ValueKey('station-off-confirm'),
        onPressed: _reason.text.trim().isEmpty ? null : _done,
        child: const Text('Turn off'),
      ),
    ],
  );
}
