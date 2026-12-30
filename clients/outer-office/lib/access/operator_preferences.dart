import 'package:caney/appearance.dart' show AppearanceSettings;
import 'package:caney/shell.dart' show SettingsSwitch;
import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:material_ui/material_ui.dart';

import '../main.dart';
import '../settings/connection_settings.dart';
import '../settings/oo_settings_section.dart';
import '../theme/oo_tokens.dart';
import '../platform/oo_platform.dart';

/// The appearance choices, applied and stored at once, and the note that says Moneypenny is off
/// on a deployment that does not serve her.
class OperatorAppearance extends StatelessWidget {
  const OperatorAppearance({required this.board, super.key});

  final MissionBoard board;

  /// What the Wallpaper switch is for, and why it is off while the system asks for high contrast.
  static const wallpaperHint =
      'Art behind sign-in, the Overview hero and empty pages';
  static const wallpaperOffHint = 'Off while high contrast is on';

  @override
  Widget build(BuildContext context) => Column(
    mainAxisSize: MainAxisSize.min,
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      AppearanceSettings(
        appearance: board.looks,
        children: [
          // The theme says it, not the system's setting: `contrast` has no wallpaper either.
          if (OoTokens.of(context).decorated)
            SettingsSwitch(
              title: 'Wallpaper',
              description: wallpaperHint,
              value: board.backdrop,
              onChanged: board.setBackdrop,
            )
          else
            const SettingsSwitch(
              title: 'Wallpaper',
              description: wallpaperHint,
              note: Text(wallpaperOffHint),
              value: false,
              onChanged: null,
            ),
        ],
      ),
      if (board.appearanceError case final error?) Text(error),
      if (board.userSession != null && !board.moneypennyServed) ...[
        const SizedBox(height: 18),
        Text(
          moneypennyOffNote,
          style: Theme.of(context).textTheme.bodySmall
              ?.copyWith(color: OoTokens.of(context).muted),
        ),
      ],
    ],
  );
}

/// What a person sets for themself: the appearance, the connection to the gateway (desktop) and
/// Outer Office's own `[oo]` settings.
class OperatorPreferences extends StatelessWidget {
  const OperatorPreferences({required this.board, super.key});

  final MissionBoard board;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      OperatorAppearance(board: board),
      if (!kIsWeb && !board.demo && OoPlatform.current.editsConfigFile) ...[
        const SizedBox(height: 18),
        ConnectionSettings(),
      ],
      if (!board.demo) ...[
        const SizedBox(height: 18),
        OoSettingsSection(
          key: ValueKey(board.userSession?.personId),
          load: board.loadOoPreferences,
          save: board.saveOoPreferences,
          away: board.away,
        ),
      ],
    ],
  );
}
