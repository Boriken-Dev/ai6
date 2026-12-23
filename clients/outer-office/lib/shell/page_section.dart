import 'package:caney/shell.dart' show KeptAlive;
import 'package:material_ui/material_ui.dart';

/// What a section of the frame holds: the page built by [builder] while it is shown, and, while
/// the frame keeps it out of sight, the page as it was last built.
///
/// A kept page is not built again for every change of the board while nobody sees it, and a
/// page that polls or can show a secret is not kept at all (`OoPage.keep`).
class PageSection extends StatefulWidget {
  const PageSection({required this.builder, super.key});

  final WidgetBuilder builder;

  @override
  State<PageSection> createState() => _PageSectionState();
}

class _PageSectionState extends State<PageSection> {
  Widget? _last;

  @override
  Widget build(BuildContext context) {
    final shown = KeptAlive.shownOf(context);
    final last = _last;
    if (!shown && last != null) return last;
    return _last = widget.builder(context);
  }
}
