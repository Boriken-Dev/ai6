import 'package:caney_forms/caney_forms.dart' show CaneyForm;
import 'package:material_ui/material_ui.dart';

import '../forms/form_model.dart';
import 'access_api.dart';
import 'access_words.dart';

/// What the role editor saves.
@immutable
class RoleDraft {
  const RoleDraft(this.name, this.fields);

  final String name;
  final Map<String, Object?> fields;
}

/// What the form of `role` begins with; a new one's for null.
Map<String, Object?> roleValue(AccessRole? role) => {
  ...?role?.fields,
  'description': ?role?.description,
  'name': role?.name ?? '',
  'actions': role?.actions ?? const <String>[],
};

/// The form of one role. Each action the person cannot give is greyed with the reason.
class RoleEditor extends StatelessWidget {
  const RoleEditor({
    required this.model,
    required this.universe,
    required this.held,
    required this.operationScope,
    required this.cap,
    required this.onSave,
    this.role,
    super.key,
  });

  /// A draft over [roleValue] of [role].
  final OoFormModel model;

  /// A role being edited, or `null` for a new one.
  final AccessRole? role;

  /// Every action a role may list here.
  final List<String> universe;

  /// What the person holds.
  final Set<String> held;

  /// Whether this is an Operation's own role: Operation actions within [cap] only.
  final bool operationScope;
  final Set<String> cap;

  /// Saves the role; answers why it was refused, or null once saved.
  final Future<String?> Function(RoleDraft draft) onSave;

  Future<Map<String, String>> _save() async {
    final name = model.text('name')?.trim() ?? '';
    final chosen = (model.read('actions') as List).cast<String>();
    final missing = {
      if (name.isEmpty) 'name': 'This is needed.',
      if (chosen.isEmpty) 'actions': 'Choose at least one action.',
    };
    if (missing.isNotEmpty) return missing;
    final reason = await onSave(
      RoleDraft(name, {
        ...(model.value()..remove('name')),
        'actions': universe.where(chosen.contains).toList(),
      }),
    );
    return reason == null ? const {} : refusedAt(model, reason);
  }

  @override
  Widget build(BuildContext context) {
    final existing = role != null;
    final choices = FieldChoices(
      universe,
      labels: accessActionLabels(universe),
    );
    return ListenableBuilder(
      listenable: model,
      builder: (context, _) {
        final chosen = (model.read('actions') as List).cast<String>();
        final blocks = <String, String>{};
        for (final action in universe) {
          if (existing && chosen.contains(action)) continue;
          final reason = actionBlock(
            action,
            held: held,
            operationScope: operationScope,
            cap: cap,
          );
          if (reason != null) blocks[action] = reason;
        }
        return CaneyForm(
          model: model,
          placeholder: OoFormModel.redacted,
          localPathPickers: false,
          choicesFor: (slot) =>
              slot.format == 'access:actions' ? choices : null,
          unavailable: {
            if (existing)
              'name': 'The name of an existing role cannot be changed.',
          },
          unavailableChoices: {'actions': blocks},
          onSave: (_) => _save(),
        );
      },
    );
  }
}
