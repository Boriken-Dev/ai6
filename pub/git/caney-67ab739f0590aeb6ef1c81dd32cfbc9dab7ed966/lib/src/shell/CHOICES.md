# A line of choices that scrolls sideways

`package:caney/shell.dart` (also in `caney.dart`).

```dart
class ChoiceStrip<T> extends StatefulWidget {
  const ChoiceStrip({required String label, required List<SegmentOption<T>> options,
      required T? selected, required ValueChanged<T>? onChanged});
  const ChoiceStrip.several({required String label, required List<SegmentOption<T>> options,
      required Set<T> chosen, required ValueChanged<Set<T>>? onChanged});
}
```

- For up to some dozens of choices. Give the strip a width to scroll within. It takes the width it needs when the choices fit.
- Give each `SegmentOption` a distinct value. Its `label` is shown. Its `icon` and `tooltip` are optional.
- `selected` marks the option of its value, null too where an option has null. No such option marks none. Pressing the chosen one calls nothing.
- The colours are those of `SegmentedChoice`: the chosen one is filled with `ShellLook.selected` and written in `onSelected`; the others are not filled.
  An option with `enabled: false` stays in the line, is written faint and cannot be pressed. Null `onChanged` does so to every choice, and the line still scrolls.
- A button is 48 high for a finger and a remote, else as high as a `SegmentedChoice`.
- The ring of a focused chosen option stands apart from its button. Every option has the room for it, `2 * ShellReach.ring` on each side, so nothing moves.
- Drag with a finger or mouse, turn the mouse wheel, or press a chevron at the end of the line.
  A wheel at the end can scroll the surrounding page. The chevrons show only where the line overflows.
  The chosen option comes back into view when it or the options change.
- Tab stops once: on the chosen option, else on the first that can be pressed. Left, Right, Home and End move inside and bring the choice into view.
  An arrow from outside enters on the chosen one, and a `FirstFocus` begins there. OK or Enter chooses the focused one. Right to left mirrors the line and its chevrons.
- A screen reader hears the strip's `label`, each choice's label and position, which one is chosen and that only one is. It is not told of the chevrons.
  `ShellWords.choicePosition`, `choiceScrollBack` and `choiceScrollForward` supply the strip's words.

## Several at once

`ChoiceStrip.several` is the same line where each choice is on or off by itself: what to show of a list, which of its kinds. Those of `chosen` are filled,
and a press gives `chosen` with that one switched; the set given is not changed. A screen reader hears a button that is on or off. All else is as above;
where a rule says the chosen one, it is the first of them in the line. Switching one scrolls nothing.
