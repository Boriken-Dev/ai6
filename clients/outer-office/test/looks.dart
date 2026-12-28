import 'package:caney/appearance.dart' show AppLook, AppearanceChoice;
import 'package:material_ui/material_ui.dart' show Brightness, ThemeData;
import 'package:outer_office/theme/oo_looks.dart';
import 'package:outer_office/theme/oo_tokens.dart';
import 'package:outer_office/widgets/oo_data_table.dart' show OoDensity;

/// The sides of Outer Office's own looks, by the name a test gives them.
enum OoSide {
  officeDark('office', Brightness.dark, ooOfficeDark),
  officeLight('office', Brightness.light, ooOfficeLight),
  dossierDark('dossier', Brightness.dark, ooDossierDark),
  dossierLight('dossier', Brightness.light, ooDossierLight),
  blackOpsDark('black-ops', Brightness.dark, ooBlackOpsDark),
  blackOpsLight('black-ops', Brightness.light, ooBlackOpsLight),
  redFileDark('red-file', Brightness.dark, ooRedFileDark),
  redFileLight('red-file', Brightness.light, ooRedFileLight);

  const OoSide(this.look, this.brightness, this.tokens);

  final String look;
  final Brightness brightness;
  final OoTokens tokens;

  String get label => '$look, ${brightness.name}';

  /// What a person who chose this side stores.
  AppearanceChoice get choice =>
      AppearanceChoice(look: look, mode: brightness.name);
}

/// The look with [id].
AppLook ooLook(
  String id, {
  OoDensity density = OoDensity.comfortable,
  bool wallpaper = true,
}) => ooLooks(
  density: density,
  wallpaper: wallpaper,
).singleWhere((look) => look.id == id);

/// The theme of a side, as the app draws it.
ThemeData ooTheme(
  OoSide side, {
  bool highContrast = false,
  bool backdrop = true,
  OoDensity density = OoDensity.comfortable,
}) => ooLook(
  side.look,
  density: density,
  wallpaper: backdrop,
).theme(side.brightness, highContrast: highContrast);

/// What an app of a test draws with: [side] chosen, with or without the wallpaper.
OoAppearance ooAppearance(OoSide side, {bool wallpaper = true}) =>
    _appearances[(side, wallpaper)] ??= OoAppearance(
      choice: side.choice,
      wallpaper: wallpaper,
    );

final _appearances = <(OoSide, bool), OoAppearance>{};
