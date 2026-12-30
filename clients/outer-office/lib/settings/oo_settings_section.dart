import 'dart:convert';

import 'package:caney/notify.dart' show NotifyLeave;
import 'package:caney_forms/caney_forms.dart' show CaneyForm;
import 'package:flutter/foundation.dart'
    show TargetPlatform, defaultTargetPlatform, kIsWeb;
import 'package:material_ui/material_ui.dart';

import '../forms/form_model.dart';
import '../notices/away_notices.dart';
import 'oo_config.dart';
import 'oo_schema.dart';

/// `[oo]` as a form, from its declaration. The person's record supplies and saves the settings.
class OoSettingsSection extends StatefulWidget {
  const OoSettingsSection({
    required Future<Map<String, Object?>> Function() load,
    required Future<void> Function(Map<String, Object?>) save,
    this.away,
    super.key,
  }) : loadPreferences = load,
       savePreferences = save;

  final Future<Map<String, Object?>> Function() loadPreferences;
  final Future<void> Function(Map<String, Object?>) savePreferences;

  /// The notices of this device: Save settings asks it to allow them when a kind is turned on.
  final AwayNotices? away;

  @override
  State<OoSettingsSection> createState() => _OoSettingsSectionState();
}

/// What a device that does not allow notices says beside the switch, with what to do; null when
/// it allows them or has not been asked. The switch stays on: the choice is the person's, for
/// every device they sign in on, so the words say it is on for them and not on this one.
String? deviceSaid(NotifyLeave leave, String? problem) => switch (leave) {
  NotifyLeave.refused =>
    'On for you, not on this device. '
        '${problem ?? 'This device does not allow notices from Outer Office.'} '
        '${kIsWeb ? 'Allow notices for this site in the browser\'s site settings' : 'Allow notices for Outer Office in ${_settingsOf(defaultTargetPlatform)}'}'
        ', then save again.',
  NotifyLeave.unavailable =>
    'On for you, not on this device. '
        '${problem ?? 'This device cannot show notices.'} Your choice is kept '
        'for the devices that can.',
  _ => null,
};

/// Where this desktop keeps the person's choice of which programs may show notices.
String _settingsOf(TargetPlatform platform) => switch (platform) {
  TargetPlatform.linux =>
    'the desktop\'s notification settings (on GNOME, Settings, Notifications)',
  TargetPlatform.macOS => 'System Settings, Notifications',
  _ => 'Windows Settings, System, Notifications',
};

class _OoSettingsSectionState extends State<OoSettingsSection> {
  OoFormModel? _model;
  // What this device says of a kind of notice, by the field's path.
  Map<String, String> _device = const {};
  String? _message;
  // What the record held when it was opened or last saved, the notices aside: they follow the
  // record at once, and a save of them alone asks for no new sign-in.
  String? _held;
  bool _loading = false;
  bool _stale = false;

  Future<void> _open() async {
    if (_model != null || _loading) return;
    setState(() {
      _loading = true;
      _message = null;
      _stale = false;
      _device = const {};
    });
    try {
      final config = OoConfig.fromDocument({
        'oo': await widget.loadPreferences(),
      });
      if (!mounted) return;
      final model = ooFormModel(
        schema: OoSchema.schema,
        form: OoSchema.form,
        value: config.settings,
      );
      _held = _besideNotices(model.value(issues: {}));
      setState(() => _model = model);
    } on Object catch (error) {
      if (mounted) {
        setState(() => _message = 'These settings cannot be shown: $error');
      }
    } finally {
      if (mounted) setState(() => _loading = false);
    }
  }

  @override
  void dispose() {
    _model?.close();
    super.dispose();
  }

  static String _besideNotices(Map<String, Object?> value) =>
      jsonEncode({...value}..remove('notices'));

  void _reload() {
    final model = _model;
    setState(() => _model = null);
    // The form draws the old draft until the next frame.
    WidgetsBinding.instance.addPostFrameCallback((_) => model?.close());
    _open();
  }

  Future<Map<String, String>?> _save(OoFormModel model) async {
    final value = model.value();
    // The question to the browser is put here, in the click, before anything is awaited.
    final held = value['notices'];
    final kinds = held is Map
        ? [
            for (final kind in const ['approvals', 'answers'])
              if (held[kind] == true) kind,
          ]
        : const <String>[];
    final away = widget.away;
    Future<NotifyLeave>? asked;
    if (away != null &&
        kinds.isNotEmpty &&
        away.leave == NotifyLeave.notAsked) {
      asked = away.ask();
    }
    setState(() {
      _device = const {};
      _message = null;
    });
    String? message;
    String? refused;
    var stale = false;
    try {
      await widget.savePreferences(value);
      final now = _besideNotices(value);
      // The form's own notice says that it is saved.
      message = now == _held ? null : 'Sign in again to apply all settings.';
      _held = now;
    } on FormatException catch (error) {
      refused = error.message;
    } on OoPreferencesChanged catch (error) {
      message = 'Not saved: $error';
      stale = true;
    } on Object catch (error) {
      refused = '$error';
    }
    final leave = await asked ?? away?.leave;
    if (!mounted) return refused == null ? null : {'': 'Not saved: $refused'};
    setState(() {
      _message = message;
      _stale = stale;
    });
    if (away != null && !stale && leave != null) {
      final said = deviceSaid(leave, away.problem);
      if (said != null) {
        // After the form has given its own judgement of this save.
        WidgetsBinding.instance.addPostFrameCallback((_) {
          if (mounted) {
            setState(
              () => _device = {for (final kind in kinds) 'notices.$kind': said},
            );
          }
        });
      }
    }
    if (refused != null) {
      return {model.fieldNamedIn(refused) ?? '': 'Not saved: $refused'};
    }
    return stale ? null : const {};
  }

  @override
  Widget build(BuildContext context) {
    final model = _model;
    return ExpansionTile(
      tilePadding: EdgeInsets.zero,
      title: const Text('Outer Office settings'),
      subtitle: const Text('Saved to your account.'),
      onExpansionChanged: (open) {
        if (open) _open();
      },
      children: [
        if (_loading) const LinearProgressIndicator(),
        if (model != null)
          CaneyForm(
            key: ObjectKey(model),
            model: model,
            // Another person's change has to be read before this one can be made.
            onSave: _stale ? null : (_) => _save(model),
            saveLabel: 'Save settings',
            problems: _device,
            localPathPickers: false,
            unavailable: const {
              'assets.cdn': 'Set by the deployment before sign-in.',
            },
          ),
        if (_message case final message?)
          Padding(
            padding: const EdgeInsets.symmetric(vertical: 8),
            child: Text(message),
          ),
        if (!_loading && model == null && _message != null)
          TextButton(onPressed: _open, child: const Text('Retry')),
        if (_stale)
          TextButton(onPressed: _reload, child: const Text('Reload settings')),
      ],
    );
  }
}
