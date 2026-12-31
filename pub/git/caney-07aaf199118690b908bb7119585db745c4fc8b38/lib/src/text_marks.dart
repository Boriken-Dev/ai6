// What a widget tells the areas of selectable text around it (shell/selectable_text_area.dart), with nothing but Flutter's
// widgets, so that any library of caney can say it.
import 'package:flutter/widgets.dart';

/// What the render tree tells an area about the place a pointer came down.
enum TextMark {
  /// Nothing here is selected, and the area takes no pointer.
  none,

  /// Another area, which takes the pointer itself.
  area,

  /// The right button opens a menu of the app's.
  menu,

  /// Just outside a region of caney's own, which this tells from one of the app's.
  part,

  /// A line of words that a tap presses: a drag from it, or a finger held on it, selects them.
  line,
}

/// A list with keys of its own: they are its still after its words were selected.
@immutable
final class TakesKeys {
  const TakesKeys(this.take);

  final VoidCallback take;
}

/// What takes the pointer itself and has no text to select: a view of something else, a plot.
class NotSelectable extends StatelessWidget {
  const NotSelectable({super.key, required this.child});

  final Widget child;

  @override
  Widget build(BuildContext context) => SelectionContainer.disabled(
    child: MetaData(
      metaData: TextMark.none,
      behavior: HitTestBehavior.translucent,
      child: child,
    ),
  );
}
