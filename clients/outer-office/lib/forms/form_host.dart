import 'package:guatiao_flutter/guatiao_flutter.dart';
import 'package:material_ui/material_ui.dart';

import 'form_tools.dart';

export 'form_tools.dart' show OoFormModel;

export 'package:guatiao_flutter/guatiao_flutter.dart'
    show ChoicesFor, FieldChoices, FieldSchema, FormModel;

/// [IntakeFormView] in the app's own theme, on a transparent Material for the fields to draw on.
class OoFormView extends StatelessWidget {
  const OoFormView({
    required this.model,
    this.choicesFor,
    this.problems = const {},
    this.enabled = true,
    this.unavailable = const {},
    this.unavailableChoices = const {},
    super.key,
  });

  final FormModel model;
  final ChoicesFor? choicesFor;
  final Map<String, String> problems;
  final bool enabled;

  /// A field the person's access does not allow, by path, with the reason shown on it.
  final Map<String, String> unavailable;

  /// A choice the person's access does not allow: path, then choice, to the reason.
  final Map<String, Map<String, String>> unavailableChoices;

  @override
  Widget build(BuildContext context) => Material(
    type: MaterialType.transparency,
    child: IntakeFormView(
      model: model,
      choicesFor: choicesFor,
      problems: problems,
      enabled: enabled,
      unavailable: unavailable,
      unavailableChoices: unavailableChoices,
    ),
  );
}

/// A [FormModel] over what the gateway sent.
///
/// A lifted bound ("No limit") may be stored as `null`; the form shows the one word its schema
/// offers, so a save writes that word. A number whose schema `format` is `seconds` or `bytes`
/// shows that unit: the gateway's schemas say it by format, and the shared form reads a unit
/// only from the form. A choice that takes one name or a list applied in order is drawn as the
/// list ([oneOrInOrderAsList]).
OoFormModel ooFormModel({
  required Map<String, Object?> schema,
  Map<String, Object?>? form,
  Map<String, Object?> value = const {},
}) {
  final drawn = oneOrInOrderAsList(schema)! as Map<String, Object?>;
  final at = FieldSchema(drawn);
  return OoFormModel(
    schema: drawn,
    form: form == null ? null : _withUnits(at, form),
    value: _liftedBounds(at, value) as Map<String, Object?>,
  );
}

Object? _liftedBounds(FieldSchema at, Object? value) {
  if (value is String && isOneOrInOrder(at)) return [value];
  if (value == null) {
    final words = at.wordArm?.choices;
    return words != null && words.length == 1 ? words.single : null;
  }
  if (value is Map) {
    final entries = <String, Object?>{};
    for (final MapEntry(:key, value: held) in value.entries) {
      final field = at.member(key as String) ?? at.values;
      entries[key] = field == null ? held : _liftedBounds(field, held);
    }
    return entries;
  }
  if (value is List) {
    final items = at.items;
    return items == null
        ? value
        : [for (final item in value) _liftedBounds(items, item)];
  }
  return value;
}

/// A copy of `form` with a `unit` hint on each field the schema gives a unit by its format,
/// at any depth of groups, lists and maps of groups.
Map<String, Object?> _withUnits(FieldSchema at, Map<String, Object?> form) {
  final fields = <String, Object?>{
    for (final MapEntry(:key, :value)
        in ((form['fields'] as Map?) ?? const {}).entries)
      key as String: value is Map ? {...value.cast<String, Object?>()} : value,
  };
  for (final key in at.memberKeys) {
    final member = at.member(key);
    if (member == null) continue;
    final hint = (fields[key] ??= <String, Object?>{}) as Map<String, Object?>;
    final unit = switch (member.format) {
      'seconds' => 'seconds',
      'bytes' => 'bytes',
      _ => null,
    };
    if (unit != null && hint['unit'] == null) hint['unit'] = unit;
    final inner = member.hasMembers ? member : (member.items ?? member.values);
    if (inner != null && inner.hasMembers) {
      final nested = hint['form'];
      hint['form'] = _withUnits(
        inner,
        nested is Map ? nested.cast<String, Object?>() : <String, Object?>{},
      );
    }
  }
  return {...form, 'fields': fields};
}

/// What the gateway says about one kind of record, for a form and a summary.
@immutable
class RecordFormSpec {
  const RecordFormSpec({
    required this.schema,
    required this.form,
    required this.keyTitle,
    required this.keyDescription,
    this.fixedKey,
  });

  final Map<String, Object?> schema;
  final Map<String, Object?> form;

  /// What a record's key is called, and what it is for.
  final String keyTitle;
  final String keyDescription;

  /// The one key of a family with one record; a person does not choose it.
  final String? fixedKey;

  factory RecordFormSpec.fromJson(Map<String, dynamic> json) {
    final key = json['key'] as Map<String, dynamic>;
    return RecordFormSpec(
      schema: json['schema'] as Map<String, Object?>,
      form: json['form'] as Map<String, Object?>,
      keyTitle: key['title'] as String,
      keyDescription: key['description'] as String? ?? '',
      fixedKey: key['fixed'] as String?,
    );
  }

  OoFormModel model([Map<String, Object?> value = const {}]) =>
      ooFormModel(schema: schema, form: form, value: value);
}

/// Opens an editor once the gateway's form has arrived.
Future<T?> showOoFormEditor<T>({
  required BuildContext context,
  required Future<RecordFormSpec> Function() form,
  required String title,
  required Widget Function(RecordFormSpec) editor,
}) {
  Future<RecordFormSpec>? pending;
  return showDialog<T>(
    context: context,
    builder: (context) => FutureBuilder<RecordFormSpec>(
      future: pending ??= form(),
      builder: (context, snapshot) {
        if (snapshot.data case final spec?) return editor(spec);
        return AlertDialog(
          title: Text(title),
          content: snapshot.hasError
              ? Text(snapshot.error.toString())
              : const Center(
                  heightFactor: 1,
                  child: CircularProgressIndicator(),
                ),
          actions: [
            TextButton(
              onPressed: () => Navigator.of(context).pop(),
              child: const Text('Cancel'),
            ),
          ],
        );
      },
    ),
  );
}
