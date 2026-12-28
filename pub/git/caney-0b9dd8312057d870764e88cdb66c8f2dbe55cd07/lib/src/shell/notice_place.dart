import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import 'notices.dart';
import 'shell_words.dart';

/// The frame's [NoticeView]: in the frame while its route is on top, and in the app's root overlay, at
/// the same place of the window, while a page, a dialog or a menu covers the frame, or a sheet, a
/// full-screen panel or the drawer of the frame's own covers this place, so a notice is seen, read out
/// and pressed there. Where the app draws over the frame it is drawn above that, and follows this place.
class NoticePlace extends StatefulWidget {
  const NoticePlace({
    super.key,
    required this.notices,
    this.below = false,
    this.under = false,
  });

  final ShellNotices notices;

  /// Whether the app draws something over the frame, for as long as it likes: the notice keeps its place
  /// in the Tab order.
  final bool below;

  /// Whether something of the frame's own lies over this place.
  final bool under;

  @override
  State<NoticePlace> createState() => _NoticePlaceState();
}

class _NoticePlaceState extends State<NoticePlace> {
  OverlayEntry? _entry;
  bool _covered = false;
  late ShellWords _words;
  CapturedThemes? _themes;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _follow();
  }

  void _follow() {
    _words = ShellWords.of(context);
    final overlay = Overlay.maybeOf(context, rootOverlay: true);
    final covered =
        overlay != null &&
        (widget.under || !(ModalRoute.of(context)?.isCurrent ?? true));
    _themes = overlay == null
        ? null
        : InheritedTheme.capture(from: context, to: overlay.context);
    _covered = covered;
    _entryLater(overlay);
  }

  // An overlay is built above this widget and may not be told during its build.
  void _entryLater(OverlayState? overlay) =>
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (!mounted) return;
        if (!_covered) {
          _drop();
        } else if (_entry case final entry?) {
          entry.markNeedsBuild();
        } else if (overlay != null && overlay.mounted) {
          setState(() => _entry = OverlayEntry(builder: _overlaid));
          overlay.insert(_entry!);
        }
      });

  void _drop() {
    final entry = _entry;
    if (entry == null) return;
    entry
      ..remove()
      ..dispose();
    setState(() => _entry = null);
  }

  @override
  void didUpdateWidget(NoticePlace old) {
    super.didUpdateWidget(old);
    if (old.notices != widget.notices || old.under != widget.under) _follow();
  }

  @override
  void dispose() {
    _entry
      ?..remove()
      ..dispose();
    super.dispose();
  }

  Widget _overlaid(BuildContext context) {
    final view = ShellWordsScope(
      words: _words,
      child: NoticeView(notices: widget.notices),
    );
    final media = MediaQuery.of(context);
    final (:left, :right, :bottom) = _place(context);
    return Positioned(
      left: left,
      right: right,
      bottom: math.max(
        bottom,
        math.max(media.viewInsets.bottom, media.viewPadding.bottom),
      ),
      child: _themes?.wrap(view) ?? view,
    );
  }

  /// Where the frame has it, from the edges of the overlay; the overlay's bottom when the frame says
  /// nothing of use any more (a window made smaller while a page covered it).
  ({double left, double right, double bottom}) _place(BuildContext overlaid) {
    final here = context.findRenderObject();
    final overlay = Overlay.of(overlaid).context.findRenderObject();
    if (here is RenderBox &&
        here.hasSize &&
        overlay is RenderBox &&
        overlay.hasSize) {
      final at = here.localToGlobal(
        Offset(0, here.size.height),
        ancestor: overlay,
      );
      final place = (
        left: at.dx,
        right: overlay.size.width - at.dx - here.size.width,
        bottom: overlay.size.height - at.dy,
      );
      if (place.left >= 0 &&
          place.right >= 0 &&
          place.bottom >= 0 &&
          here.size.width >= 200 &&
          at.dy > overlay.size.height / 2) {
        return place;
      }
    }
    return (left: 0, right: 0, bottom: 0);
  }

  @override
  Widget build(BuildContext context) {
    if (_entry != null) return const SizedBox.shrink();
    if (!widget.below || Overlay.maybeOf(context, rootOverlay: true) == null) {
      return NoticeView(notices: widget.notices);
    }
    return _Above(notices: widget.notices);
  }
}

/// The notices drawn above the frame's own page, where this place is at each layout.
class _Above extends StatefulWidget {
  const _Above({required this.notices});

  final ShellNotices notices;

  @override
  State<_Above> createState() => _AboveState();
}

class _AboveState extends State<_Above> {
  // One for each time it is mounted: what is told to show is forgotten as its portal goes.
  final _portal = OverlayPortalController()..show();

  Widget _placed(BuildContext context, OverlayChildLayoutInfo info) {
    final at = MatrixUtils.transformPoint(
      info.childPaintTransform,
      Offset(0, info.childSize.height),
    );
    return Stack(
      children: [
        Positioned(
          left: at.dx,
          width: info.childSize.width,
          bottom: info.overlaySize.height - at.dy,
          child: NoticeView(notices: widget.notices),
        ),
      ],
    );
  }

  @override
  Widget build(BuildContext context) => OverlayPortal.overlayChildLayoutBuilder(
    controller: _portal,
    overlayLocation: OverlayChildLocation.rootOverlay,
    overlayChildBuilder: _placed,
    child: const SizedBox(width: double.infinity),
  );
}
