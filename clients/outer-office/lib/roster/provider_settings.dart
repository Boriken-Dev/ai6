/// What a form needs to draw the settings of a provider a record chose: the formats that name a
/// provider and a kind of account, what a field of them offers, and the schema a part is drawn
/// from. Which fields hold a provider's settings, and what stands in them, is
/// `provider_parts.dart`.
library;

import '../forms/form_host.dart';
import 'reported_providers.dart';

const providerFormat = 'provider:';

/// The format of a field that chooses one of the kinds of account an account provider offers;
/// the rest names the sibling field that holds the provider.
const accountKindFormat = 'account-kind:';

/// The Guatiao kind of the providers an account's `provider` field chooses.
const accountProviderKind = 'account_provider';

/// The kinds of account the harness keeps itself: they take no provider and no settings.
const nativeAccountKinds = [
  'claude-oauth-token',
  'codex-access-token',
  'config-dir',
  'harness-login',
];

Map<Object?, Object?>? _properties(Map<Object?, Object?> node) {
  final direct = node['properties'];
  if (direct is Map) return direct;
  final any = node['anyOf'];
  if (any is List) {
    for (final arm in any) {
      if (arm is Map && arm['properties'] is Map) {
        return arm['properties'] as Map;
      }
    }
  }
  return null;
}

/// `schema` limited to the properties marked with `x-section == section`; whole when there is no
/// section.
Map<String, Object?> forSection(Map<String, Object?> schema, String? section) {
  if (section == null) return schema;
  final properties = schema['properties'];
  if (properties is! Map) return schema;
  final kept = {
    for (final MapEntry(:key, :value) in properties.entries)
      if (value is Map && value['x-section'] == section) key: value,
  };
  return {
    ...schema,
    'properties': kept,
    if (schema['required'] is List)
      'required': [
        for (final name in schema['required'] as List)
          if (kept.containsKey(name)) name,
      ],
  };
}

/// `form` without hints for fields `schema` no longer has.
Map<String, Object?>? formFor(
  Map<String, Object?> schema,
  Map<String, Object?>? form,
) {
  if (form == null) return null;
  final fields = form['fields'];
  final properties = schema['properties'];
  if (fields is! Map || properties is! Map) return form;
  return {
    ...form,
    'fields': {
      for (final MapEntry(:key, :value) in fields.entries)
        if (properties.containsKey(key)) key: value,
    },
  };
}

/// What `choicesFor` offers for a `provider:<kind>` format: the providers the hosts report that
/// serve the kind, by their names. The list is open when no host reports any, so a deployment
/// whose Stations have not published a catalog can still be configured by typing the ID.
FieldChoices? providerChoices(ProvidersReport providers, String format) {
  if (!format.startsWith(providerFormat)) return null;
  final found = providers.serving(format.substring(providerFormat.length));
  return FieldChoices(
    [for (final provider in found) provider.id],
    open: found.isEmpty,
    labels: {
      for (final provider in found)
        if (provider.name.isNotEmpty && provider.name != provider.id)
          provider.id: '${provider.name} (${provider.id})',
    },
  );
}

/// What `choicesFor` offers for an `account-kind:<field>` format: the harness's own kinds and
/// every kind the account providers report. The list is open, since the kinds of a provider the
/// hosts have not reported can still be typed.
FieldChoices? accountKindChoices(ProvidersReport providers, String format) {
  if (!format.startsWith(accountKindFormat)) return null;
  return FieldChoices([
    ...nativeAccountKinds,
    for (final id in providers.accountKindIds)
      if (!nativeAccountKinds.contains(id)) id,
  ], open: true);
}

/// The settings schema and form of an account kind with each credential (a property marked
/// `x-sensitive`) drawn as a reference to a named secret, `{ secret = "<name>" }`, chosen among
/// the records of `secrets`: a credential is never typed into the form.
(Map<String, Object?>, Map<String, Object?>?) credentialsAsSecrets(
  Map<String, Object?> schema,
  Map<String, Object?>? form,
) {
  final properties = schema['properties'];
  if (properties is! Map) return (schema, form);
  final credentials = <String>{
    for (final MapEntry(:key, :value) in properties.entries)
      if (value is Map && value['x-sensitive'] == true) key as String,
  };
  if (credentials.isEmpty) return (schema, form);
  Object? reference(Map<Object?, Object?> property) => {
    'type': 'object',
    'title': property['title'],
    if (property['description'] != null) 'description': property['description'],
    'properties': {
      'secret': {
        'type': 'string',
        'title': 'Secret',
        'format': 'record:secrets',
      },
    },
    'required': ['secret'],
  };
  final changed = {
    ...schema,
    'properties': {
      for (final MapEntry(:key, :value) in properties.entries)
        key as String: credentials.contains(key)
            ? reference(value as Map)
            : value,
    },
  };
  final fields = form?['fields'];
  return (
    changed,
    form == null || fields is! Map
        ? form
        : {
            ...form,
            'fields': {
              for (final MapEntry(:key, :value) in fields.entries)
                if (!credentials.contains(key)) key as String: value,
            },
          },
  );
}

/// A copy of `value` shaped as `schema` says: a group that holds a bare word (a unit variant
/// such as `"local"`) starts empty in the form.
Object? shaped(Map<Object?, Object?> schema, Object? value) {
  final properties = _properties(schema);
  if (properties == null) return value;
  if (value is! Map) {
    if (value == null) return null;
    // A bare word where a group is drawn names a provider (`access = "local"`): it is the
    // group that takes a provider, chosen.
    if (value is String) {
      for (final MapEntry(:key, value: member) in properties.entries) {
        final inner = member is Map ? _properties(member) : null;
        if (inner != null && inner.containsKey('provider')) {
          return <String, Object?>{
            key as String: <String, Object?>{'provider': value},
          };
        }
      }
    }
    return <String, Object?>{};
  }
  return <String, Object?>{
    for (final MapEntry(:key, value: held) in value.entries)
      key as String: properties[key] is Map
          ? shaped(properties[key] as Map, held)
          : held,
  };
}
