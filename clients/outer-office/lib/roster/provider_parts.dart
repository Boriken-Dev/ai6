/// The settings of a provider a record chose, as parts of the record's own form.
///
/// A record names a provider in one field (`format: provider:<kind>`, a choice of the providers
/// the hosts report) and holds that provider's settings in another (`settings-of:<field>`, or
/// `flat-settings-of:<field>` when they are written beside the provider's name; the settings of an
/// account's kind name the kind's field and carry `account-kind:<field>` on it). The form asks
/// [ProviderParts.partFor] what stands in a settings field, and gets the chosen provider's own
/// schema and form, or why there is none.
library;

import 'dart:convert';

import 'package:guatiao/guatiao.dart' show Tag, absent;
import 'package:material_ui/material_ui.dart';

import '../forms/form_model.dart';
import '../pools/models_section.dart';
import 'provider_settings.dart';
import 'reported_providers.dart';
import '../wire/vocabularies.dart';

const _settingsFormat = 'settings-of:';
const flatSettingsFormat = 'flat-settings-of:';

/// What a settings field is: the field that names the provider, and what that field chooses.
class SettingsOf {
  const SettingsOf._({
    required this.owner,
    required this.sibling,
    required this.kind,
    required this.flat,
    this.section,
    this.providerField,
  });

  /// The path of the object that holds the settings field and the field that names the provider.
  final String owner;

  /// The field that names the provider (for an account's kind: the kind).
  final String sibling;

  /// The Guatiao kind the provider is chosen from.
  final String kind;

  /// Whether the settings stand beside the provider's name rather than under the field.
  final bool flat;

  /// Only the provider's settings marked with this `x-section` are the record's to set.
  final String? section;

  /// For the settings of an account kind: the field that names the account provider.
  final String? providerField;

  /// What `slot` is, or null when it is no settings field or the field it names is not one that
  /// chooses a provider.
  static SettingsOf? of(FormFieldSlot slot) {
    final format = slot.schema.format;
    if (format == null) return null;
    final flat = format.startsWith(flatSettingsFormat);
    if (!flat && !format.startsWith(_settingsFormat)) return null;
    final rest = format.substring(
      flat ? flatSettingsFormat.length : _settingsFormat.length,
    );
    final named = rest.split('#');
    final owner = parentOf(slot.path);
    final siblingFormat = slot.model
        .field(memberPath(owner, named.first))
        ?.format;
    if (siblingFormat == null) return null;
    if (siblingFormat.startsWith(accountKindFormat)) {
      return SettingsOf._(
        owner: owner,
        sibling: named.first,
        kind: accountProviderKind,
        flat: false,
        providerField: siblingFormat.substring(accountKindFormat.length),
      );
    }
    if (!siblingFormat.startsWith(providerFormat)) return null;
    return SettingsOf._(
      owner: owner,
      sibling: named.first,
      kind: siblingFormat.substring(providerFormat.length),
      flat: flat,
      section: named.length > 1 ? named[1] : null,
    );
  }

  /// The provider (or kind) the object that holds the settings names, read by `near` from its
  /// fields: the field's value, else for a Source the name of the entry it is in (an instance is
  /// then the provider its name says); null when none is chosen.
  String? chosenIn(Object? Function(String key) near) {
    final value = near(sibling);
    if (value is String && value.isNotEmpty) return value;
    if (kind == 'ai6_source' && owner.isNotEmpty) return lastKeyOf(owner);
    return null;
  }

  /// For the settings of an account kind, the account provider the record names ('' for none).
  String viaIn(Object? Function(String key) near) {
    final field = providerField;
    if (field == null) return '';
    final value = near(field);
    return value is String ? value : '';
  }

  /// Whose part the object that holds the settings has: the provider, and for an account's kind
  /// the account provider too; null when none is chosen.
  String? idIn(Object? Function(String key) near) {
    final chosen = chosenIn(near);
    if (chosen == null) return null;
    return providerField == null ? chosen : '${viaIn(near)}/$chosen';
  }

  /// The same for the field `slot`, as the form holds it now.
  String? chosen(FormFieldSlot slot) => chosenIn((key) => neighbour(slot, key));
  String via(FormFieldSlot slot) => viaIn((key) => neighbour(slot, key));
}

/// The key a path ends in: the name of the entry of a map, or of a field.
String? lastKeyOf(String path) {
  if (path.isEmpty) return null;
  if (path.endsWith(']')) {
    final quoted = path.lastIndexOf('["');
    if (quoted >= 0 && path.endsWith('"]')) {
      return jsonDecode('"${path.substring(quoted + 2, path.length - 2)}"')
          as String;
    }
    final open = path.lastIndexOf('[');
    return path.substring(open + 1, path.length - 1);
  }
  final dot = path.lastIndexOf('.');
  return path.substring(dot + 1);
}

/// Answers a form what stands in each field that holds a provider's settings.
class ProviderParts {
  /// `providers` is what the hosts report; null while it is being read.
  ProviderParts({
    required this.providers,
    this.discovered = const [],
    this.stored = const {},
  });

  ProvidersReport? providers;

  /// The record as it was stored: what the provider it is stored with holds back (the gateway's
  /// `<redacted>`) is the only held value there is.
  final Map<String, Object?> stored;

  /// What each handler starts with, as the Stations discovered it.
  List<DiscoveredModels> discovered;

  /// The `PartFor` of a form.
  FormPart? partFor(FormFieldSlot slot) {
    final settings = SettingsOf.of(slot);
    if (settings == null) return null;
    final chosen = settings.chosen(slot);
    // Nothing chosen is the one case that has no part: what the field holds is then no
    // provider's. A provider chosen is always one of the three kinds of part.
    if (chosen == null) return null;
    final via = settings.via(slot);
    final id = settings.providerField == null ? chosen : '$via/$chosen';
    final flat = settings.flat;
    final report = providers;
    if (report == null) return FormPartPending(id, beside: flat);
    if (settings.providerField != null) {
      return _accountKind(slot, settings, report, chosen, via, id);
    }
    final provider = report.find(settings.kind, chosen);
    if (provider == null) {
      return FormPartUnknown(
        id,
        'No Station reports $chosen, so what it takes is not known here. '
        'Its settings stay as stored.',
        beside: flat,
      );
    }
    final schema = provider.schema;
    if (schema == null) {
      return FormPartUnknown(
        id,
        provider.schemaOmitted
            ? 'A host left $chosen\'s settings out of its report. '
                  'They stay as stored.'
            : '$chosen takes no settings.',
        beside: flat,
      );
    }
    return _ready(
      slot,
      settings,
      id,
      forSection(schema, settings.section),
      provider.form,
    );
  }

  FormPart _accountKind(
    FormFieldSlot slot,
    SettingsOf settings,
    ProvidersReport report,
    String chosen,
    String via,
    String id,
  ) {
    // The harness's own kinds take no provider and no settings.
    if (Vocabularies.current.accountKinds.contains(chosen)) {
      return FormPartUnknown(id, '$chosen takes no settings.');
    }
    final offered = report.accountKind(via, chosen);
    if (offered == null) {
      return FormPartUnknown(
        id,
        'No Station reports $chosen, so what it takes is not known here. '
        'Its settings stay as stored.',
      );
    }
    final kindSchema = offered.settings;
    if (kindSchema == null) {
      return FormPartUnknown(
        id,
        'A host left $chosen\'s settings out of its report. '
        'They stay as stored.',
      );
    }
    final (drawn, form) = credentialsAsSecrets(kindSchema, offered.form);
    return _ready(slot, settings, id, drawn, form, held: kindSchema);
  }

  /// A part whose schema is known. Its members that the record's own form declares too are left
  /// out (the form refuses a clash): they were never the provider's to set. `held` is the schema
  /// whose secrets the stored values are judged by, when it is not `schema` itself.
  FormPart _ready(
    FormFieldSlot slot,
    SettingsOf settings,
    String id,
    Map<String, Object?> schema,
    Map<String, Object?>? form, {
    Map<String, Object?>? held,
  }) {
    var drawn = schema;
    if (settings.flat) {
      final declared = {
        ...?(settings.owner.isEmpty
                ? slot.model.schema
                : slot.model.field(settings.owner))
            ?.memberKeys,
      };
      drawn = _without(schema, declared);
    }
    return FormPartReady(
      id,
      schema: drawn,
      form: formFor(drawn, form),
      beside: settings.flat,
      held: _held(slot, settings, id, held ?? drawn),
    );
  }

  /// The secrets of the provider chosen that the gateway keeps back: those the form holds as the
  /// word it shows for them. A form that holds nothing of the provider's yet (another provider
  /// was chosen, or an entry is new) has none, so a placeholder never stands for a value another
  /// provider's record holds.
  List<String> _held(
    FormFieldSlot slot,
    SettingsOf settings,
    String id,
    Map<String, Object?> schema,
  ) {
    final at = FieldSchema(schema);
    final Object? content;
    if (settings.flat) {
      content = {for (final key in at.memberKeys) key: ?neighbour(slot, key)};
    } else {
      content = neighbour(slot, lastKeyOf(slot.path) ?? '');
    }
    // Held only for the provider the record is stored with, here: a form that names another
    // provider holds nothing of the stored one's.
    final holder = _storedAt(stored, settings.owner);
    if (holder == null || settings.idIn((key) => holder[key]) != id) {
      return const [];
    }
    return heldPaths(at, content);
  }

  /// Draws a settings field: the start options a Station discovered for a chosen handler under
  /// it, and above the settings that stand beside a provider's name the provider's name.
  Widget builder(BuildContext context, FormFieldSlot slot, Widget standard) {
    final settings = SettingsOf.of(slot);
    if (settings == null) return standard;
    final chosen = settings.chosen(slot);
    // No provider chosen: nothing of one's settings to draw, and no free table in its place.
    if (chosen == null) return const SizedBox.shrink();
    final theme = Theme.of(context);
    final small = theme.textTheme.bodySmall;
    final matching = settings.kind == 'ai6_agent_handler'
        ? [
            for (final entry in discovered)
              if (entry.handler == chosen) entry,
          ]
        : const <DiscoveredModels>[];
    return Padding(
      key: Key('provider-settings-${settingsKey(slot.path)}'),
      padding: const EdgeInsets.only(top: 16),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: 8,
        children: [
          if (settings.flat)
            Semantics(
              header: true,
              child: Text(
                '${slot.title}: $chosen',
                style: theme.textTheme.titleSmall,
              ),
            ),
          standard,
          if (settings.kind == 'ai6_agent_handler')
            Column(
              key: Key('start-options-${settingsKey(slot.path)}'),
              crossAxisAlignment: CrossAxisAlignment.start,
              spacing: 4,
              children: [
                if (matching.isEmpty)
                  Text(
                    'No Station has reported start options for $chosen yet.',
                    style: small,
                  )
                else
                  for (final entry in matching) ...[
                    Text(
                      '${entry.source} · ${entry.station}',
                      style: theme.textTheme.labelMedium,
                    ),
                    StartOptionsDetails(entry: entry, style: small),
                  ],
              ],
            ),
        ],
      ),
    );
  }
}

/// What names a settings field in a widget key: its path, a position after a dot (`route.0.x`).
String settingsKey(String path) =>
    path.replaceAllMapped(RegExp(r'\[(\d+)\]'), (match) => '.${match[1]}');

/// `schema` without the members `names`, and without them in `required`.
Map<String, Object?> _without(Map<String, Object?> schema, Set<String> names) {
  final properties = schema['properties'];
  if (properties is! Map || !properties.keys.any(names.contains)) {
    return schema;
  }
  return {
    ...schema,
    'properties': {
      for (final MapEntry(:key, :value) in properties.entries)
        if (!names.contains(key)) key: value,
    },
    if (schema['required'] is List)
      'required': [
        for (final name in schema['required'] as List)
          if (!names.contains(name)) name,
      ],
  };
}

/// What the object that holds the field `slot` has under `key`, as it stands now; null when it
/// has nothing there. The form's own read is not ready while the form is being made.
Object? neighbour(FormFieldSlot slot, String key) {
  final holder = slot.holder;
  if (holder == null || holder.tag != Tag.map) return null;
  final value = holder.asMap()[key]?.toDart();
  return identical(value, absent) ? null : value;
}

/// `schema` with the settings fields of a provider not advanced: what the provider a person chose
/// takes is shown with the choice, not behind More settings.
Object? settingsShown(Object? schema) {
  if (schema is List) return [for (final item in schema) settingsShown(item)];
  if (schema is! Map) return schema;
  final format = schema['format'];
  final settings =
      format is String &&
      (format.startsWith(flatSettingsFormat) ||
          format.startsWith(_settingsFormat));
  return <String, Object?>{
    for (final MapEntry(:key, :value) in schema.entries)
      if (!(settings && key == 'x-advanced'))
        key as String: settingsShown(value),
  };
}

/// The object `path` leads to in `record` (a position steps into a list); null when there is none.
Map<Object?, Object?>? _storedAt(Object? record, String path) {
  Object? at = record;
  var rest = path;
  while (rest.isNotEmpty) {
    final String step;
    if (rest.startsWith('["')) {
      var end = 2;
      while (end < rest.length &&
          !(rest[end] == '"' && rest[end - 1] != r'\')) {
        end++;
      }
      step = jsonDecode('"${rest.substring(2, end)}"') as String;
      rest = rest.substring(end + 2);
    } else if (rest.startsWith('[')) {
      final end = rest.indexOf(']');
      step = rest.substring(1, end);
      rest = rest.substring(end + 1);
    } else {
      if (rest.startsWith('.')) rest = rest.substring(1);
      final end = rest.indexOf(RegExp(r'[.\[]'));
      step = end < 0 ? rest : rest.substring(0, end);
      rest = end < 0 ? '' : rest.substring(end);
    }
    if (at is Map) {
      at = at[step];
    } else if (at is List) {
      final index = int.tryParse(step);
      at = index == null || index < 0 || index >= at.length ? null : at[index];
    } else {
      return null;
    }
  }
  return at is Map ? at : null;
}

/// The handler the neighbours of the field `slot` name: the one in the object that holds it (an
/// Agent's own, or a route's), when one is chosen. What a field offers that depends on it asks
/// here, not the record.
String? handlerNear(FormFieldSlot slot) {
  final handler = neighbour(slot, 'handler');
  return handler is String && handler.isNotEmpty ? handler : null;
}
