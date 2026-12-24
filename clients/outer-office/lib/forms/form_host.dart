import 'package:guatiao_flutter/guatiao_flutter.dart';
import 'package:material_ui/material_ui.dart';

import 'form_tools.dart';

export 'form_tools.dart' show OoFormModel, parentOf;

export 'package:guatiao_flutter/guatiao_flutter.dart'
    show
        ChoicesFor,
        FieldBuilder,
        FieldChoices,
        FieldSchema,
        FormFieldSlot,
        FormModel,
        FormPart,
        FormPartPending,
        FormPartReady,
        FormPartUnknown,
        PartFor,
        entryPath,
        keyedPath,
        memberPath;

/// [IntakeFormView] in the app's own theme, on a transparent Material for the fields to draw on.
class OoFormView extends StatelessWidget {
  const OoFormView({
    required this.model,
    this.choicesFor,
    this.fieldBuilder,
    this.problems = const {},
    this.enabled = true,
    this.unavailable = const {},
    this.unavailableChoices = const {},
    super.key,
  });

  final FormModel model;
  final ChoicesFor? choicesFor;
  final FieldBuilder? fieldBuilder;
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
      fieldBuilder: fieldBuilder,
      problems: problems,
      enabled: enabled,
      unavailable: unavailable,
      unavailableChoices: unavailableChoices,
    ),
  );
}

/// A [FormModel] over what the gateway sent.
///
/// A number whose schema `format` is `seconds` or `bytes` shows that unit ([OoFormWords]): the
/// gateway's schemas say it by format. A choice that takes one name or a list applied in order is
/// drawn as the list ([oneOrInOrderAsList]). A value the gateway keeps back (`<redacted>`) is
/// held, never shown, and written back as it came ([OoFormModel.placeholder]). `partFor` answers
/// for the fields that hold another field's choice's own settings.
OoFormModel ooFormModel({
  required Map<String, Object?> schema,
  Map<String, Object?>? form,
  Map<String, Object?> value = const {},
  PartFor? partFor,
}) {
  final drawn = oneOrInOrderAsList(schema)! as Map<String, Object?>;
  final at = FieldSchema(drawn);
  final shown = _asList(at, value) as Map<String, Object?>;
  return OoFormModel(
    schema: drawn,
    form: form,
    value: shown,
    partFor: partFor,
    held: heldPaths(at, shown),
  );
}

/// The paths of `value` the gateway keeps back: a field the schema marks secret that holds the
/// word the gateway shows for what it keeps ([OoFormModel.redacted]).
List<String> heldPaths(FieldSchema at, Object? value, [String path = '']) {
  final found = <String>[];
  if (value is Map) {
    for (final MapEntry(:key, value: inner) in value.entries) {
      final named = at.member(key as String);
      final member = named ?? at.values;
      if (member == null) continue;
      // As the form writes it: a member of a group `a.b`, an entry of a map `a[b]`.
      final here = named != null ? memberPath(path, key) : keyedPath(path, key);
      if (member.sensitive && inner == OoFormModel.redacted) {
        found.add(here);
      } else {
        found.addAll(heldPaths(member, inner, here));
      }
    }
  } else if (value is List) {
    final items = at.items;
    if (items == null) return found;
    for (var i = 0; i < value.length; i++) {
      final here = entryPath(path, i);
      if (items.sensitive && value[i] == OoFormModel.redacted) {
        found.add(here);
      } else {
        found.addAll(heldPaths(items, value[i], here));
      }
    }
  }
  return found;
}

/// The schema keyword the gateway writes at a field that offers one word beside another choice,
/// naming the word a `null` stored there reads as, or saying `default` when it is a key not given.
/// The form shows a `null` that is not the word as not set, with the default, and a save leaves it
/// as it was.
const nullReadsAs = 'x-null-reads-as';

/// `value` with each name a field takes as one or a list drawn as the list, and a `null` that
/// reads as the field's one word, the word.
Object? _asList(FieldSchema at, Object? value) {
  if (value is String && isOneOrInOrder(at)) return [value];
  if (value == null) {
    final words = at.wordArm?.choices;
    final reads = at.node[nullReadsAs];
    return words != null && words.length == 1 && reads == words.single
        ? reads
        : null;
  }
  if (value is Map) {
    final entries = <String, Object?>{};
    for (final MapEntry(:key, value: held) in value.entries) {
      final field = at.member(key as String) ?? at.values;
      entries[key] = field == null ? held : _asList(field, held);
    }
    return entries;
  }
  if (value is List) {
    final items = at.items;
    return items == null
        ? value
        : [for (final item in value) _asList(items, item)];
  }
  return value;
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
