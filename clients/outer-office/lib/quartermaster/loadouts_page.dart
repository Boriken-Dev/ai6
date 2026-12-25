import 'package:material_ui/material_ui.dart';

import 'qm_record_list.dart';
import 'quartermaster_api.dart';
import '../widgets/oo_inline.dart';

/// The loadout catalog and the work and policy that name its entries.
class LoadoutsPage extends StatelessWidget {
  const LoadoutsPage({required this.api, this.focus, this.onFocus, super.key});

  final QuartermasterApi api;
  final String? focus;
  final ValueChanged<String?>? onFocus;

  @override
  Widget build(BuildContext context) => QmRecordList<LoadoutsCatalog>(
    api: api,
    kind: 'loadouts',
    noun: 'loadout',
    plural: 'Loadouts',
    focus: focus,
    onFocus: onFocus,
    loadRecords: (api) async {
      final catalog = await api.loadoutCatalog();
      return (
        [
          for (final entry in catalog.loadouts)
            QmRecord(
              key: entry.id,
              definition: const {},
              station: entry.station,
              revision: entry.revision,
            ),
        ],
        catalog,
      );
    },
    details: (context, record, catalog) {
      final entry = catalog!.loadouts.firstWhere(
        (entry) => entry.id == record.key && entry.station == record.station,
      );
      final uses = catalog.uses.where(
        (use) =>
            use.loadouts.contains(entry.id) &&
            (entry.station == null ||
                use.station == null ||
                use.station == entry.station),
      );
      return Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          QmLine(
            'Scope',
            entry.station == null ? 'Global' : 'Station ${entry.station}',
          ),
          EquipmentDetails(equipment: entry.equipment),
          const SizedBox(height: 8),
          Text('Where used', style: Theme.of(context).textTheme.titleSmall),
          if (uses.isEmpty) const Text('No recorded uses'),
          for (final use in uses)
            Padding(
              padding: const EdgeInsets.only(top: 6),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(use.heading),
                  AssignmentPreview(use: use),
                ],
              ),
            ),
        ],
      );
    },
  );
}

/// Equipment grants and secret scopes, without the secret material.
class EquipmentDetails extends StatelessWidget {
  const EquipmentDetails({required this.equipment, super.key});

  final CatalogEquipment equipment;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      QmLine('Sandbox', equipment.sandbox ?? 'none'),
      QmLine(
        'MCP servers',
        qmNames(
          equipment.mcp.map(
            (server) => server.deny.isEmpty
                ? server.name
                : '${server.name} (denied: ${qmNames(server.deny)})',
          ),
        ),
      ),
      QmLine('Overlays', qmNames(equipment.overlays)),
      if (equipment.secrets.isEmpty) const QmLine('Secrets', 'none'),
      for (final secret in equipment.secrets)
        QmLine(
          'Secret reference',
          '${secret.name} · Operations: ${secret.operations.isEmpty ? 'all' : qmNames(secret.operations)}${secret.greenInk ? ' · approval: ${secret.kinds.isEmpty ? 'all' : qmNames(secret.kinds)} · targets: ${secret.targets.isEmpty ? 'all' : qmNames(secret.targets)}' : ''}',
        ),
    ],
  );
}

/// Effective equipment for a particular assignment.
class AssignmentPreview extends StatelessWidget {
  const AssignmentPreview({required this.use, super.key});

  final CatalogUse use;

  @override
  Widget build(BuildContext context) {
    if (use.preview case final preview?) {
      return Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            'Effective tools · ${preview.clearance}${preview.exposed ? ' · exposed' : ''} · ${preview.station ?? 'Global catalog'}',
          ),
          if (use.kind == 'charge')
            const Text('Charge tools are provided by the Station and harness.'),
          EquipmentDetails(equipment: preview.equipment),
        ],
      );
    }
    if (use.previewError case final reason?) {
      return OoInline('Preview unavailable: $reason');
    }
    return const SizedBox.shrink();
  }
}
