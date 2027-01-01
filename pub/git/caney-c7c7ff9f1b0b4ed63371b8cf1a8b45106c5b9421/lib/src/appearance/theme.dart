import 'package:material_ui/material_ui.dart';

import '../look/look_tokens.dart';
import '../shell/focus_mark.dart';
import '../shell/shell_look.dart';
import 'colors.dart';
import 'in_force.dart';
import 'look_side.dart';
import 'terminal_colors.dart';

/// The colour scheme the tokens make, so that a widget that reads it draws in the look and not in a seeded palette.
ColorScheme _scheme(LookTokens look, ShellLook shell, Brightness brightness) {
  Color wash(Color colour) =>
      Color.alphaBlend(colour.withValues(alpha: .16), look.surface);
  return ColorScheme.fromSeed(
    seedColor: look.accent,
    brightness: brightness,
  ).copyWith(
    primary: look.accent,
    onPrimary: look.onAccent,
    primaryContainer: shell.selected,
    onPrimaryContainer: look.text,
    secondary: look.accent,
    onSecondary: look.onAccent,
    secondaryContainer: shell.selected,
    onSecondaryContainer: look.text,
    tertiary: look.warning,
    onTertiary: readingOn(look.warning),
    tertiaryContainer: wash(look.warning),
    onTertiaryContainer: look.text,
    error: look.danger,
    onError: readingOn(look.danger),
    errorContainer: wash(look.danger),
    onErrorContainer: look.text,
    surface: look.bg,
    onSurface: look.text,
    onSurfaceVariant: look.muted,
    surfaceDim: look.bg,
    surfaceBright: look.raised,
    surfaceContainerLowest: look.bg,
    surfaceContainerLow: shell.rail,
    surfaceContainer: look.surface,
    surfaceContainerHigh: look.raised,
    surfaceContainerHighest: shell.selected,
    outline: look.muted,
    outlineVariant: look.border,
    inverseSurface: look.text,
    onInverseSurface: look.bg,
    surfaceTint: Colors.transparent,
  );
}

/// The theme of [side]: every component Flutter draws takes the tokens, so that it looks like caney's pieces. With
/// [componentThemes] false none has a theme of caney's: what is left follows the colour scheme.
ThemeData lookTheme(
  LookSide side,
  Brightness brightness, {
  bool strict = false,
  bool componentThemes = true,
}) {
  final look = side.tokens;
  final shell = side.shellLook;
  final scheme = _scheme(look, shell, brightness);
  final base = ThemeData(
    brightness: brightness,
    colorScheme: scheme,
    scaffoldBackgroundColor: look.bg,
    fontFamily: side.fontFamily,
    fontFamilyFallback: side.fontFamilyFallback,
    visualDensity: look.density,
    extensions: [
      look,
      shell,
      terminalColors(look, brightness, minimum: strict ? 7 : 4.5),
      ...side.extensions,
    ],
  );
  if (!componentThemes) return base;
  final text = base.textTheme;
  // What is off, everywhere: as faint as a `ToolButton` draws it.
  final faint = look.muted.withValues(alpha: .5);

  final control = RoundedRectangleBorder(
    borderRadius: BorderRadius.circular(look.controlRadius),
  );
  final card = RoundedRectangleBorder(
    borderRadius: BorderRadius.circular(look.radius),
    side: BorderSide(color: look.border),
  );
  final menu = RoundedRectangleBorder(
    borderRadius: BorderRadius.circular(look.controlRadius),
    side: BorderSide(color: look.border),
  );

  WidgetStateProperty<Color> states({
    required Color rest,
    Color? selected,
    Color? disabled,
  }) => WidgetStateProperty.resolveWith(
    (now) => now.contains(WidgetState.disabled)
        ? disabled ?? rest
        : now.contains(WidgetState.selected)
        ? selected ?? rest
        : rest,
  );

  // The ring of a button: of its own side where it has one, so that its outline gives way while it has the focus.
  // [apart] leaves a gap of the ground around a button filled in the accent, which the ring could be lost against.
  WidgetStateProperty<BorderSide?> ring(
    BorderSide? rest, {
    bool apart = false,
  }) => WidgetStateProperty.resolveWith(
    (now) =>
        focusSide(
          now,
          look.focus,
          2,
          strokeAlign: apart ? 3 : BorderSide.strokeAlignInside,
        ) ??
        rest,
  );

  ButtonStyle button({
    required Color foreground,
    Color? background,
    Color? disabledBackground,
    BorderSide? side,
    bool apart = false,
  }) => ButtonStyle(
    foregroundColor: states(rest: foreground, disabled: faint),
    iconColor: states(rest: foreground, disabled: faint),
    backgroundColor: background == null
        ? null
        : states(rest: background, disabled: disabledBackground),
    surfaceTintColor: const WidgetStatePropertyAll(Colors.transparent),
    shape: WidgetStatePropertyAll(control),
    side: ring(side, apart: apart),
    elevation: const WidgetStatePropertyAll(0),
  );

  OutlineInputBorder field(Color colour, [double width = 1]) =>
      OutlineInputBorder(
        borderRadius: BorderRadius.circular(look.controlRadius),
        borderSide: BorderSide(color: colour, width: width),
      );

  final menuStyle = MenuStyle(
    backgroundColor: WidgetStatePropertyAll(look.raised),
    surfaceTintColor: const WidgetStatePropertyAll(Colors.transparent),
    shape: WidgetStatePropertyAll(menu),
    elevation: const WidgetStatePropertyAll(3),
  );
  final quiet = WidgetStateTextStyle.resolveWith(
    (now) => TextStyle(
      color: now.contains(WidgetState.disabled) ? faint : look.muted,
    ),
  );
  final inputs = InputDecorationThemeData(
    filled: true,
    fillColor: look.raised,
    isDense: true,
    border: field(look.border),
    enabledBorder: field(look.border),
    focusedBorder: field(look.focus, 2),
    errorBorder: field(look.danger),
    focusedErrorBorder: field(look.danger, 2),
    disabledBorder: field(look.border),
    labelStyle: quiet,
    floatingLabelStyle: quiet,
    hintStyle: quiet,
    helperStyle: quiet,
    counterStyle: quiet,
    errorStyle: TextStyle(color: look.danger),
  );
  final selectedFill = states(rest: Colors.transparent, selected: look.accent);
  final dayText = states(
    rest: look.text,
    selected: look.onAccent,
    disabled: faint,
  );
  // A tick or a thumb on a faint fill.
  final onFaint = readingOn(Color.alphaBlend(faint, look.surface));
  WidgetStateColor chosen(Color rest, Color selected) =>
      WidgetStateColor.resolveWith(
        (now) => now.contains(WidgetState.selected) ? selected : rest,
      );

  return base.copyWith(
    disabledColor: faint,
    hintColor: look.muted,
    focusColor: look.focus.withValues(alpha: .18),
    iconTheme: IconThemeData(color: look.text),
    dividerColor: look.border,
    dividerTheme: DividerThemeData(color: look.border, space: 1, thickness: 1),
    inputDecorationTheme: inputs,
    filledButtonTheme: FilledButtonThemeData(
      style: button(
        foreground: look.onAccent,
        background: look.accent,
        disabledBackground: shell.selected,
        apart: true,
      ),
    ),
    elevatedButtonTheme: ElevatedButtonThemeData(
      style: button(
        foreground: look.text,
        background: look.raised,
        side: BorderSide(color: look.border),
      ),
    ),
    outlinedButtonTheme: OutlinedButtonThemeData(
      style: button(
        foreground: look.text,
        side: BorderSide(color: look.border),
      ),
    ),
    textButtonTheme: TextButtonThemeData(
      style: button(foreground: look.accent),
    ),
    iconButtonTheme: IconButtonThemeData(style: button(foreground: look.text)),
    segmentedButtonTheme: SegmentedButtonThemeData(
      style: ButtonStyle(
        shape: WidgetStatePropertyAll(control),
        side: ring(BorderSide(color: look.border)),
        backgroundColor: states(
          rest: Colors.transparent,
          selected: shell.selected,
        ),
        foregroundColor: states(
          rest: look.muted,
          selected: look.text,
          disabled: faint,
        ),
        iconColor: states(
          rest: look.muted,
          selected: look.accent,
          disabled: faint,
        ),
      ),
    ),
    floatingActionButtonTheme: FloatingActionButtonThemeData(
      backgroundColor: look.accent,
      foregroundColor: look.onAccent,
    ),
    tabBarTheme: TabBarThemeData(
      labelColor: look.text,
      unselectedLabelColor: look.muted,
      indicatorColor: look.accent,
      dividerColor: look.border,
    ),
    menuTheme: MenuThemeData(style: menuStyle),
    menuButtonTheme: MenuButtonThemeData(
      style: ButtonStyle(
        foregroundColor: states(rest: look.text, disabled: faint),
        iconColor: states(rest: look.muted, disabled: faint),
        overlayColor: WidgetStatePropertyAll(
          shell.selected.withValues(alpha: .6),
        ),
      ),
    ),
    popupMenuTheme: PopupMenuThemeData(
      color: look.raised,
      surfaceTintColor: Colors.transparent,
      shape: menu,
      elevation: 3,
      iconColor: look.muted,
      labelTextStyle: WidgetStateProperty.resolveWith(
        (now) => text.labelLarge?.copyWith(
          color: now.contains(WidgetState.disabled) ? faint : look.text,
        ),
      ),
    ),
    dropdownMenuTheme: DropdownMenuThemeData(
      menuStyle: menuStyle,
      inputDecorationTheme: inputs,
    ),
    dialogTheme: DialogThemeData(
      backgroundColor: look.surface,
      surfaceTintColor: Colors.transparent,
      shape: card,
      elevation: 6,
    ),
    bottomSheetTheme: BottomSheetThemeData(
      backgroundColor: look.surface,
      modalBackgroundColor: look.surface,
      surfaceTintColor: Colors.transparent,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(look.radius)),
      ),
    ),
    drawerTheme: DrawerThemeData(
      backgroundColor: shell.rail,
      surfaceTintColor: Colors.transparent,
    ),
    cardTheme: CardThemeData(
      color: look.surface,
      surfaceTintColor: Colors.transparent,
      shape: card,
      elevation: 0,
    ),
    listTileTheme: ListTileThemeData(
      shape: control,
      selectedColor: look.text,
      selectedTileColor: shell.selected,
      iconColor: look.muted,
      textColor: look.text,
    ),
    expansionTileTheme: ExpansionTileThemeData(
      iconColor: look.muted,
      collapsedIconColor: look.muted,
      textColor: look.text,
      collapsedTextColor: look.text,
    ),
    switchTheme: SwitchThemeData(
      thumbColor: WidgetStateProperty.resolveWith(
        (now) => switch ((
          now.contains(WidgetState.disabled),
          now.contains(WidgetState.selected),
        )) {
          (false, false) => look.text,
          (false, true) => look.onAccent,
          (true, false) => faint,
          (true, true) => onFaint,
        },
      ),
      trackColor: WidgetStateProperty.resolveWith(
        (now) => switch ((
          now.contains(WidgetState.disabled),
          now.contains(WidgetState.selected),
        )) {
          (false, false) => shell.selected,
          (false, true) => look.accent,
          (true, false) => Colors.transparent,
          (true, true) => faint,
        },
      ),
      trackOutlineColor: states(
        rest: look.text,
        selected: look.accent,
        disabled: faint,
      ),
    ),
    checkboxTheme: CheckboxThemeData(
      fillColor: WidgetStateProperty.resolveWith(
        (now) => !now.contains(WidgetState.selected)
            ? Colors.transparent
            : now.contains(WidgetState.disabled)
            ? faint
            : look.accent,
      ),
      checkColor: states(rest: look.onAccent, disabled: onFaint),
      // None once it is ticked: the fill is its shape.
      side: WidgetStateBorderSide.resolveWith(
        (now) => now.contains(WidgetState.selected)
            ? null
            : BorderSide(
                color: now.contains(WidgetState.disabled) ? faint : look.text,
                width: 1.5,
              ),
      ),
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(look.controlRadius / 2),
      ),
    ),
    radioTheme: RadioThemeData(
      fillColor: states(
        rest: look.text,
        selected: look.accent,
        disabled: faint,
      ),
    ),
    chipTheme: ChipThemeData(
      backgroundColor: Colors.transparent,
      selectedColor: shell.selected,
      side: BorderSide(color: look.border),
      shape: control,
      labelStyle: text.labelLarge?.copyWith(color: look.text),
      checkmarkColor: look.accent,
      iconTheme: IconThemeData(color: look.muted),
    ),
    tooltipTheme: TooltipThemeData(
      decoration: BoxDecoration(
        color: look.raised,
        borderRadius: BorderRadius.circular(look.controlRadius),
        border: Border.all(color: look.border),
      ),
      textStyle: text.bodySmall?.copyWith(color: look.text),
    ),
    progressIndicatorTheme: ProgressIndicatorThemeData(
      color: look.accent,
      linearTrackColor: shell.selected,
    ),
    textSelectionTheme: TextSelectionThemeData(
      cursorColor: look.accent,
      selectionColor: look.accent.withValues(alpha: .3),
      selectionHandleColor: look.accent,
    ),
    scrollbarTheme: ScrollbarThemeData(
      thumbColor: WidgetStatePropertyAll(look.muted.withValues(alpha: .5)),
    ),
    appBarTheme: AppBarThemeData(
      backgroundColor: shell.bar,
      foregroundColor: look.text,
      surfaceTintColor: Colors.transparent,
      elevation: 0,
      scrolledUnderElevation: 0,
      systemOverlayStyle: systemMarksOver(shell.bar),
    ),
    datePickerTheme: DatePickerThemeData(
      backgroundColor: look.surface,
      surfaceTintColor: Colors.transparent,
      shape: card,
      headerBackgroundColor: look.surface,
      headerForegroundColor: look.text,
      weekdayStyle: text.bodyLarge?.copyWith(color: look.muted),
      dayForegroundColor: dayText,
      dayBackgroundColor: selectedFill,
      todayForegroundColor: states(
        rest: look.accent,
        selected: look.onAccent,
        disabled: faint,
      ),
      todayBackgroundColor: selectedFill,
      todayBorder: BorderSide(color: look.accent),
      yearForegroundColor: dayText,
      yearBackgroundColor: selectedFill,
      dividerColor: look.border,
    ),
    timePickerTheme: TimePickerThemeData(
      backgroundColor: look.surface,
      shape: card,
      hourMinuteColor: chosen(look.raised, shell.selected),
      hourMinuteTextColor: chosen(look.text, shell.onSelected),
      dayPeriodColor: chosen(Colors.transparent, shell.selected),
      dayPeriodTextColor: chosen(look.text, shell.onSelected),
      dayPeriodBorderSide: BorderSide(color: look.border),
      dialBackgroundColor: look.raised,
      dialHandColor: look.accent,
      dialTextColor: WidgetStateColor.resolveWith(
        (now) => now.contains(WidgetState.selected) ? look.onAccent : look.text,
      ),
      entryModeIconColor: look.muted,
      helpTextStyle: text.labelMedium?.copyWith(color: look.muted),
    ),
    sliderTheme: SliderThemeData(
      activeTrackColor: look.accent,
      inactiveTrackColor: shell.selected,
      thumbColor: look.accent,
      overlayColor: look.accent.withValues(alpha: .12),
      valueIndicatorColor: look.raised,
      valueIndicatorTextStyle: text.labelLarge?.copyWith(color: look.text),
    ),
    snackBarTheme: SnackBarThemeData(
      backgroundColor: look.raised,
      contentTextStyle: text.bodyMedium?.copyWith(color: look.text),
      actionTextColor: look.accent,
      disabledActionTextColor: faint,
      closeIconColor: look.muted,
      shape: menu,
    ),
    dataTableTheme: DataTableThemeData(
      headingTextStyle: text.labelLarge?.copyWith(color: look.muted),
      dataTextStyle: text.bodyMedium?.copyWith(color: look.text),
      headingRowColor: WidgetStatePropertyAll(look.surface),
      dataRowColor: states(rest: Colors.transparent, selected: shell.selected),
      dividerThickness: 1,
    ),
  );
}
