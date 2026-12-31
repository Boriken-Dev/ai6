import 'package:caney/appearance.dart';
import 'package:guatiao_flutter/guatiao_flutter.dart';
import 'package:material_ui/material_ui.dart';

AppWords formWords(BuildContext context) => _withForms(context.words);

AppWords _withForms(AppWords app) => AppWords(
  app.language,
  look: app.look,
  app: app.app,
  brand: app.brand,
  base: _pack,
);

class HostedWords extends FormWords {
  HostedWords(this.app, this.schemaWords, {this.entryName})
    : _say = _withForms(app);

  final AppWords app;
  final FormWords schemaWords;
  final AppWords _say;

  /// The form's name for an entry, where the app's words give none.
  final String? Function(String path, FieldSchema field)? entryName;

  @override
  String? entryOf(String path, String fieldPath, FieldSchema field) =>
      schemaWords.entryOf(path, fieldPath, field) ??
      entryName?.call(path, field);

  @override
  FieldText? textOf(String path, String fieldPath, FieldSchema field) =>
      schemaWords.textOf(path, fieldPath, field);

  @override
  SectionText? sectionOf(String path, String fieldPath, String id) =>
      schemaWords.sectionOf(path, fieldPath, id);

  @override
  ChoiceText? choiceOf(
    String path,
    String fieldPath,
    FieldSchema field,
    Object? value,
  ) => schemaWords.choiceOf(path, fieldPath, field, value);

  @override
  String? armOf(
    String path,
    String fieldPath,
    FieldSchema field,
    Object? name,
  ) => schemaWords.armOf(path, fieldPath, field, name);

  @override
  String deprecatedTitle(String title) => title.isEmpty
      ? _say('form.deprecated')
      : _say('form.deprecatedTitle', {'title': title});

  @override
  String invalid(FieldSchema field, FormRefusal refusal) {
    final limit = refusal.limit;
    if (limit is num || limit is BigInt) {
      final key = 'form.${refusal.keyword}';
      if (limit is int && _say.maybe('$key.other') != null) {
        return _say.count(key, limit, {'limit': limit});
      }
      final words = _say.maybe(key, {'limit': limit});
      if (words != null) return words;
    }
    // Caney's own English says less than the schema's refusal; any other words
    // for this, the app's or a translation, win over it.
    final english = _pack.strings['en']!;
    final general = _say('form.invalid');
    final translated = general != english['form.invalid'];
    if (refusal.keyword == 'pattern' &&
        (!translated || _say('form.pattern') != english['form.pattern'])) {
      // The pattern itself is for a program to read.
      final example = field.suggestions?.firstOrNull;
      return example == null
          ? _say('form.pattern')
          : _say('form.patternExample', {'example': example});
    }
    return translated ? general : schemaWords.invalid(field, refusal);
  }

  @override
  String get partPending => _say('form.partPending');

  @override
  String requiredTitle(String title) =>
      _say('form.requiredTitle', {'title': title});

  @override
  String defaultIs(String shown) => _say('form.defaultIs', {'shown': shown});

  @override
  String defaultChoice(String label) =>
      _say('form.defaultChoice', {'label': label});

  @override
  String get switchedOn => _say('form.switchedOn');

  @override
  String get switchedOff => _say('form.switchedOff');

  @override
  String get notSet => _say('form.notSet');

  @override
  String get trueChoice => _say('form.trueChoice');

  @override
  String get falseChoice => _say('form.falseChoice');

  @override
  String notOffered(String label) => _say('form.notOffered', {'label': label});

  @override
  String get none => _say('form.none');

  @override
  String get byDefault => _say('form.byDefault');

  @override
  String get custom => _say('form.custom');

  @override
  String get moreSettings => _say('form.moreSettings');

  @override
  String get secretHeld => _say('form.secretHeld');

  @override
  String get reveal => _say('form.reveal');

  @override
  String get conceal => _say('form.conceal');

  @override
  String get copy => _say('form.copy');

  @override
  String get clearSecret => _say('form.clearSecret');

  @override
  String get keepSecret => _say('form.keepSecret');

  @override
  String again(String title) => _say('form.again', {'title': title});

  @override
  String get notRepeated => _say('form.notRepeated');

  @override
  String get chooseFile => _say('form.chooseFile');

  @override
  String get chooseNewFile => _say('form.chooseNewFile');

  @override
  String get chooseFolder => _say('form.chooseFolder');

  @override
  String get empty => _say('form.empty');

  @override
  String get held => _say('form.held');

  @override
  String bytes(int count) =>
      _say.count('form.bytes', count, {'count': number(count)});

  @override
  String get choose => _say('form.choose');

  @override
  String get save => _say('form.save');

  @override
  String get clear => _say('form.clear');

  @override
  String get edit => _say('form.edit');

  @override
  String get view => _say('form.view');

  @override
  String get close => _say('form.close');

  @override
  String entry(String title, int position) =>
      _say('form.entry', {'title': title, 'position': position});

  @override
  String addTo(String title) => _say('form.addTo', {'title': title});

  @override
  String get add => _say('form.add');

  @override
  String remove(String what) => _say('form.remove', {'what': what});

  @override
  String removeEntry(int position) =>
      _say('form.removeEntry', {'position': position});

  @override
  String moveUp(String what) => _say('form.moveUp', {'what': what});

  @override
  String moveDown(String what) => _say('form.moveDown', {'what': what});

  @override
  String newKey(String title) => _say('form.newKey', {'title': title});

  @override
  String valueOf(String key) => _say('form.valueOf', {'key': key});

  @override
  String get notBoolean => _say('form.notBoolean');

  @override
  String get notWhole => _say('form.notWhole');

  @override
  String get notNumber => _say('form.notNumber');

  @override
  String get notBase64 => _say('form.notBase64');

  @override
  String needed(FieldSchema field) => _say('form.needed');

  @override
  String keyTaken(String key) => _say('form.keyTaken', {'key': key});

  @override
  String get entryRefused => _say('form.entryRefused');
}

const _pack = WordPack(
  strings: {
    'en': {
      'form.partPending': 'Being asked for; wait for it.',
      'form.requiredTitle': '{title} (required)',
      'form.defaultIs': 'Default: {shown}',
      'form.defaultChoice': '{label} (default)',
      'form.switchedOn': 'on',
      'form.switchedOff': 'off',
      'form.notSet': 'Not set',
      'form.trueChoice': 'On',
      'form.falseChoice': 'Off',
      'form.notOffered': '{label} (not offered now)',
      'form.none': 'None',
      'form.byDefault': 'Default',
      'form.custom': 'Custom',
      'form.moreSettings': 'More settings',
      'form.secretHeld': 'Set; type to replace it',
      'form.reveal': 'Show',
      'form.conceal': 'Hide',
      'form.copy': 'Copy',
      'form.clearSecret': 'Clear',
      'form.keepSecret': 'Keep the one held',
      'form.again': '{title}, once more',
      'form.notRepeated': 'Type the same in both boxes.',
      'form.chooseFile': 'Choose a file',
      'form.chooseNewFile': 'Choose where to make the file',
      'form.chooseFolder': 'Choose a folder',
      'form.empty': 'Empty',
      'form.held': 'Set',
      'form.bytes.one': '{count} byte',
      'form.bytes.other': '{count} bytes',
      'form.choose': 'Choose',
      'form.save': 'Save',
      'form.clear': 'Clear',
      'form.edit': 'Edit',
      'form.view': 'View',
      'form.close': 'Close',
      'form.entry': '{title} {position}',
      'form.addTo': 'Add to {title}',
      'form.add': 'Add',
      'form.remove': 'Remove {what}',
      'form.removeEntry': 'Remove entry {position}',
      'form.moveUp': 'Move {what} up',
      'form.moveDown': 'Move {what} down',
      'form.newKey': 'Add to {title}: name',
      'form.valueOf': 'Value of {key}',
      'form.notBoolean': 'true or false, please.',
      'form.notWhole': 'A whole number, please.',
      'form.notNumber': 'A number, please.',
      'form.notBase64': 'Not base64.',
      'form.needed': 'This is needed.',
      'form.keyTaken': '{key} is there already.',
      'form.entryRefused': 'This entry cannot be added.',
      'form.deprecated': 'Deprecated',
      'form.deprecatedTitle': '{title} (deprecated)',
      'form.discardTitle': 'Discard changes?',
      'form.discardBody': 'Your changes will be lost.',
      'form.keepEditing': 'Keep editing',
      'form.discard': 'Discard',
      'form.stillSavingTitle': 'Still saving',
      'form.stillSavingBody': 'Leave anyway? The changes may not be saved.',
      'form.leave': 'Leave',
      'form.keepWaiting': 'Keep waiting',
      'form.saving': 'Saving…',
      'form.saved': 'Saved',
      'form.saveRefused': 'The form could not be saved.',
      'form.pickRefused': 'The chooser could not give a path.',
      'form.typePath': 'Type the path.',
      'form.useProposed': 'Use the proposed path',
      'form.copyRefused': 'The secret could not be copied.',
      'form.invalid': 'This value does not meet the field’s requirements.',
      'form.minLength.one': 'Enter at least {limit} character.',
      'form.minLength.other': 'Enter at least {limit} characters.',
      'form.maxLength.one': 'Enter at most {limit} character.',
      'form.maxLength.other': 'Enter at most {limit} characters.',
      'form.pattern': 'This is not in the expected format.',
      'form.patternExample':
          'This is not in the expected format. Example: {example}',
      'form.minimum': 'Enter {limit} or more.',
      'form.maximum': 'Enter {limit} or less.',
      'form.exclusiveMinimum': 'Enter a number greater than {limit}.',
      'form.exclusiveMaximum': 'Enter a number less than {limit}.',
      'form.multipleOf': 'Enter a multiple of {limit}.',
      'form.minItems.one': 'Enter at least {limit} entry.',
      'form.minItems.other': 'Enter at least {limit} entries.',
      'form.maxItems.one': 'Enter at most {limit} entry.',
      'form.maxItems.other': 'Enter at most {limit} entries.',
      'form.back': 'Back',
      'form.entry.actions': 'Actions for {what}',
      'form.entry.up': 'Move up',
      'form.entry.down': 'Move down',
      'form.entry.remove': 'Remove',
      'form.entries.one': '{count} entry',
      'form.entries.other': '{count} entries',
      'form.hasProblem': 'Has a problem',
    },
    'es': {
      'form.partPending': 'Se está solicitando. Espera un momento.',
      'form.requiredTitle': '{title} (obligatorio)',
      'form.defaultIs': 'Valor predeterminado: {shown}',
      'form.defaultChoice': '{label} (predeterminado)',
      'form.switchedOn': 'activado',
      'form.switchedOff': 'desactivado',
      'form.notSet': 'Sin configurar',
      'form.trueChoice': 'Activado',
      'form.falseChoice': 'Desactivado',
      'form.notOffered': '{label} (ya no está disponible)',
      'form.none': 'Ninguno',
      'form.byDefault': 'Predeterminado',
      'form.custom': 'Personalizado',
      'form.moreSettings': 'Más ajustes',
      'form.secretHeld': 'Configurado. Escribe para reemplazarlo.',
      'form.reveal': 'Mostrar',
      'form.conceal': 'Ocultar',
      'form.copy': 'Copiar',
      'form.clearSecret': 'Borrar',
      'form.keepSecret': 'Conservar el actual',
      'form.again': 'Repite {title}',
      'form.notRepeated': 'Escribe lo mismo en ambos campos.',
      'form.chooseFile': 'Elegir un archivo',
      'form.chooseNewFile': 'Elegir dónde crear el archivo',
      'form.chooseFolder': 'Elegir una carpeta',
      'form.empty': 'Vacío',
      'form.held': 'Configurado',
      'form.bytes.one': '{count} byte',
      'form.bytes.other': '{count} bytes',
      'form.choose': 'Elegir',
      'form.save': 'Guardar',
      'form.clear': 'Borrar',
      'form.edit': 'Editar',
      'form.view': 'Ver',
      'form.close': 'Cerrar',
      'form.entry': '{title} {position}',
      'form.addTo': 'Añadir a {title}',
      'form.add': 'Añadir',
      'form.remove': 'Quitar {what}',
      'form.removeEntry': 'Quitar la entrada {position}',
      'form.moveUp': 'Subir {what}',
      'form.moveDown': 'Bajar {what}',
      'form.newKey': 'Añadir a {title}: nombre',
      'form.valueOf': 'Valor de {key}',
      'form.notBoolean': 'Escribe true o false.',
      'form.notWhole': 'Escribe un número entero.',
      'form.notNumber': 'Escribe un número.',
      'form.notBase64': 'El valor no está en base64.',
      'form.needed': 'Este campo es obligatorio.',
      'form.keyTaken': '{key} ya existe.',
      'form.entryRefused': 'No se puede añadir esta entrada.',
      'form.deprecated': 'En desuso',
      'form.deprecatedTitle': '{title} (en desuso)',
      'form.discardTitle': '¿Descartar los cambios?',
      'form.discardBody': 'Se perderán tus cambios.',
      'form.keepEditing': 'Seguir editando',
      'form.discard': 'Descartar',
      'form.stillSavingTitle': 'Todavía se está guardando',
      'form.stillSavingBody':
          '¿Salir de todos modos? Puede que los cambios no se guarden.',
      'form.leave': 'Salir',
      'form.keepWaiting': 'Seguir esperando',
      'form.saving': 'Guardando…',
      'form.saved': 'Guardado',
      'form.saveRefused': 'No se pudo guardar el formulario.',
      'form.pickRefused': 'El selector no pudo obtener una ruta.',
      'form.typePath': 'Escribe la ruta.',
      'form.useProposed': 'Usar la ruta propuesta',
      'form.copyRefused': 'No se pudo copiar el secreto.',
      'form.invalid': 'Este valor no cumple los requisitos del campo.',
      'form.minLength.one': 'Escribe al menos {limit} carácter.',
      'form.minLength.other': 'Escribe al menos {limit} caracteres.',
      'form.maxLength.one': 'Escribe como máximo {limit} carácter.',
      'form.maxLength.other': 'Escribe como máximo {limit} caracteres.',
      'form.pattern': 'No tiene el formato esperado.',
      'form.patternExample': 'No tiene el formato esperado. Ejemplo: {example}',
      'form.minimum': 'Escribe {limit} o más.',
      'form.maximum': 'Escribe {limit} o menos.',
      'form.exclusiveMinimum': 'Escribe un número mayor que {limit}.',
      'form.exclusiveMaximum': 'Escribe un número menor que {limit}.',
      'form.multipleOf': 'Escribe un múltiplo de {limit}.',
      'form.minItems.one': 'Añade al menos {limit} entrada.',
      'form.minItems.other': 'Añade al menos {limit} entradas.',
      'form.maxItems.one': 'Añade como máximo {limit} entrada.',
      'form.maxItems.other': 'Añade como máximo {limit} entradas.',
      'form.back': 'Atrás',
      'form.entry.actions': 'Acciones de {what}',
      'form.entry.up': 'Subir',
      'form.entry.down': 'Bajar',
      'form.entry.remove': 'Quitar',
      'form.entries.one': '{count} entrada',
      'form.entries.other': '{count} entradas',
      'form.hasProblem': 'Hay un problema',
    },
  },
);
