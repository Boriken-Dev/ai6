import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'chain.dart';
import 'service.dart';

/// The keys this device trusts to certify secret-prompt identities, kept on the device and never
/// sent to the gateway: each with how far it reaches, when it was added and by whom, and a way to
/// take it out. A key a deployment names in `[oo.secret_prompts]` is in from the start.
class TrustStoreSection extends StatefulWidget {
  const TrustStoreSection({required this.store, super.key});

  final PromptTrustStore store;

  @override
  State<TrustStoreSection> createState() => _TrustStoreSectionState();
}

class _TrustStoreSectionState extends State<TrustStoreSection> {
  List<TrustEntry>? _entries;
  String? _problem;

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  Future<void> _load() async {
    try {
      final entries = await widget.store.entries();
      if (mounted) setState(() => _entries = entries);
    } on Object {
      if (mounted) {
        setState(
          () => _problem = 'This device\'s trust store could not be read.',
        );
      }
    }
  }

  Future<void> _remove(TrustEntry entry) async {
    try {
      await widget.store.remove(entry.key);
    } on Object {
      if (mounted) setState(() => _problem = 'The key could not be removed.');
    }
    await _load();
  }

  @override
  Widget build(BuildContext context) {
    final text = Theme.of(context).textTheme;
    final entries = _entries;
    return Column(
      key: const ValueKey('trust-store'),
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text('Secret prompt trust', style: text.titleMedium),
        const SizedBox(height: 4),
        Text(
          'Keys this device trusts to certify who may ask it for a secret. '
          'They are kept on this device only.',
          style: text.bodySmall,
        ),
        if (_problem != null)
          Text(_problem!, key: const ValueKey('trust-problem')),
        if (entries != null && entries.isEmpty)
          const Padding(
            padding: EdgeInsets.only(top: 8),
            child: Text(
              'No key is trusted yet; you are asked when one is needed.',
            ),
          ),
        for (final entry in entries ?? const <TrustEntry>[])
          ListTile(
            key: ValueKey('trust-${entry.key}'),
            contentPadding: EdgeInsets.zero,
            title: SelectableText(entry.key),
            subtitle: Text(
              '${entry.reach == TrustReach.onlyThisKey ? 'Only this key' : 'This key and what it signs'}'
              ' · added ${entry.added.toLocal().toString().split('.').first} by ${entry.by}',
            ),
            trailing: IconButton(
              key: ValueKey('trust-remove-${entry.key}'),
              tooltip: 'Stop trusting this key',
              icon: const Icon(Icons.delete_outline),
              onPressed: () => unawaited(_remove(entry)),
            ),
          ),
      ],
    );
  }
}
