import 'package:material_ui/material_ui.dart';

import '../forms/form_host.dart' show FieldSchema, OoFormModel;
import '../settings/oo_config.dart' show ConfigFormat, writeConfig;
import '../widgets/in_one_piece.dart';

import 'package:caney/shell.dart' show SegmentOption, SegmentedChoice;

/// A way to read a record as configuration text. `cfg` is what a `.cfg` file holds, which is TOML
/// unless its first line names another format, as `ai6ctl get -o cfg` writes it.
enum RecordTextFormat {
  cfg('cfg', ConfigFormat.toml),
  toml('TOML', ConfigFormat.toml),
  json('JSON', ConfigFormat.json),
  yaml('YAML', ConfigFormat.yaml);

  const RecordTextFormat(this.label, this.format);

  /// What a person calls it.
  final String label;

  /// The syntax the text is written in.
  final ConfigFormat format;
}

/// The word the roster's files file a kind's table under.
const recordTables = {
  'operations': 'operation',
  'agents': 'agent',
  'roles': 'role',
  'assistant': 'assistant',
  'covers': 'cover',
  'roster': 'roster',
  'compartments': 'compartment',
  'reviews': 'review',
  'charges': 'charge',
  'theaters': 'theater',
  'loadouts': 'loadout',
  'sandboxes': 'sandbox',
  'mcps': 'mcp',
  'overlays': 'overlay',
  'secrets': 'secret',
  'secret_providers': 'secret_provider',
  'pools': 'pool',
  'plugins': 'plugin',
  'tls': 'tls',
  'cables': 'cables',
  'station': 'station',
  'registry': 'registry',
  'cache': 'cache',
  'unex': 'unex',
};

/// `value` without the keys that hold nothing (a null is a key a document leaves out) and without
/// the secrets, at any depth.
Object? _shown(
  Object? value,
  List<String> steps,
  bool Function(List<String> steps) secret,
) => switch (value) {
  Map() => {
    for (final MapEntry(:key, value: held) in value.entries)
      if (held != null && !secret([...steps, key as String]))
        key: _shown(held, [...steps, key], secret),
  },
  List() => [
    for (final (at, item) in value.indexed)
      if (!secret([...steps, '$at'])) _shown(item, [...steps, '$at'], secret),
  ],
  _ => value,
};

/// The secrets `value` holds that [_shown] leaves out, each as the keys down to it, `a.b`.
void _secretsIn(
  Object? value,
  List<String> steps,
  bool Function(List<String> steps) secret,
  List<String> found,
) {
  switch (value) {
    case Map():
      for (final MapEntry(:key, value: held) in value.entries) {
        if (held == null) continue;
        final here = [...steps, key as String];
        if (secret(here)) {
          found.add(here.join('.'));
        } else {
          _secretsIn(held, here, secret, found);
        }
      }
    case List():
      for (final (at, item) in value.indexed) {
        final here = [...steps, '$at'];
        if (secret(here)) {
          found.add(here.join('.'));
        } else {
          _secretsIn(item, here, secret, found);
        }
      }
    default:
  }
}

/// What [recordDocument] leaves out of `definition` because it is a secret, named by its keys
/// (`session`, `account.password`): a key with no value is not named, a document leaves those out
/// as a matter of course.
List<String> recordLeftOut({
  required Map<String, Object?> definition,
  required FieldSchema schema,
  bool Function(List<String> steps)? secret,
}) {
  final found = <String>[];
  _secretsIn(
    definition,
    const [],
    (steps) =>
        _marked(schema, steps) ||
        _kept(definition, steps) ||
        (secret?.call(steps) ?? false),
    found,
  );
  return found;
}

/// Whether the value at the keys `steps` of `definition` is what the gateway shows for a credential
/// it keeps ([OoFormModel.redacted]): such a value is a secret whatever the schema says, as a
/// provider's own settings are not in the record's schema.
bool _kept(Object? definition, List<String> steps) {
  Object? at = definition;
  for (final step in steps) {
    final index = int.tryParse(step);
    at = switch (at) {
      Map() => at[step],
      List() when index != null && index < at.length => at[index],
      _ => null,
    };
  }
  return at == OoFormModel.redacted;
}

/// Whether the keys `steps` lead to a field `schema` marks as a secret.
bool _marked(FieldSchema schema, List<String> steps) {
  FieldSchema? at = schema;
  for (final step in steps) {
    at = at?.member(step) ?? at?.values ?? at?.items;
  }
  return at?.sensitive ?? false;
}

/// The document the configuration files hold for the record: the table of its family, a
/// singleton's whole table, a provider library as a `[[library]]` entry. A secret is left out, one
/// the schema marks or one `secret` knows by the keys down to it, and so is a key with no value.
Map<String, Object?> recordDocument({
  required String kind,
  required String recordKey,
  required Map<String, Object?> definition,
  required FieldSchema schema,
  bool Function(List<String> steps)? secret,
  bool singleton = false,
}) {
  final shown =
      _shown(
            definition,
            const [],
            (steps) =>
                _marked(schema, steps) ||
                _kept(definition, steps) ||
                (secret?.call(steps) ?? false),
          )!
          as Map<String, Object?>;
  final table = recordTables[kind];
  if (kind == 'plugins') {
    return {
      'library': [
        {'file': recordKey, ...shown},
      ],
    };
  }
  if (table == null) return {kind: shown};
  if (singleton) return {table: shown};
  return {
    table: {recordKey: shown},
  };
}

/// The record as the configuration files hold it, in [format]. A record no format of this kind can
/// hold is told so in words rather than shown wrongly.
String recordConfigurationText({
  required String kind,
  required String recordKey,
  required Map<String, Object?> definition,
  required FieldSchema schema,
  bool Function(List<String> steps)? secret,
  bool singleton = false,
  RecordTextFormat format = RecordTextFormat.cfg,
}) {
  final document = recordDocument(
    kind: kind,
    recordKey: recordKey,
    definition: definition,
    schema: schema,
    secret: secret,
    singleton: singleton,
  );
  try {
    return writeConfig(document, format.format);
  } on FormatException catch (error) {
    return 'This record has no ${format.label} form: ${error.message}';
  }
}

/// A record as configuration text with a choice of the format it is written in.
class RecordTextView extends StatefulWidget {
  const RecordTextView({
    required this.text,
    this.style,
    this.leftOut = const [],
    this.initial = RecordTextFormat.cfg,
    super.key,
  });

  /// The record in a format; asked again whenever the person picks another.
  final String Function(RecordTextFormat format) text;
  final TextStyle? style;

  /// What the text leaves out, said under it and not part of what is copied.
  final List<String> leftOut;
  final RecordTextFormat initial;

  @override
  State<RecordTextView> createState() => _RecordTextViewState();
}

class _RecordTextViewState extends State<RecordTextView> {
  late RecordTextFormat _format = widget.initial;

  @override
  Widget build(BuildContext context) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      mainAxisSize: MainAxisSize.min,
      spacing: 8,
      children: [
        InOnePiece(
          child: SegmentedChoice<RecordTextFormat>(
            key: const Key('record-text-formats'),
            label: 'Format',
            compact: false,
            options: [
              for (final format in RecordTextFormat.values)
                SegmentOption(
                  value: format,
                  label: format.label,
                  tooltip: format == RecordTextFormat.cfg
                      ? 'A .cfg file: TOML unless its first line names another format'
                      : null,
                ),
            ],
            selected: _format,
            onChanged: (chosen) => setState(() => _format = chosen),
          ),
        ),
        SelectableText(
          widget.text(_format),
          key: const Key('record-text'),
          style: widget.style,
        ),
        if (widget.leftOut.isNotEmpty)
          Text(
            'Left out: ${widget.leftOut.map((name) => '$name (hidden)').join(', ')}',
            key: const Key('record-left-out'),
            style: Theme.of(context).textTheme.bodySmall,
          ),
      ],
    );
  }
}
