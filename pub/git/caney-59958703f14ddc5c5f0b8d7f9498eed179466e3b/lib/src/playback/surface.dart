import 'package:flutter/foundation.dart';
import 'package:flutter/scheduler.dart';
import 'package:flutter/widgets.dart';

import '../text_marks.dart';
import 'host.dart';
import 'picture.dart';
import 'stage.dart';
import 'widget_stage.dart';

/// Shows a [PictureHost]'s picture here, in whichever window this is drawn, filling the box it is given.
///
/// A texture shows in every surface at once, in the [fit], turned by its quarter turns, and the [placeholder] while there is no frame.
/// A widget and an element show in the newest surface of their host that is in the tree with its tickers on (a `KeptAlive` that
/// hides a surface turns them off); the others show the [placeholder]. Off the web an element shows the placeholder, and so does a
/// null or disposed host. A placeholder of null is an empty box.
///
/// [takesPointer] false (the default): widgets drawn over the picture and a gesture detector around it get every pointer, and the
/// widget or element gets none; a widget takes no focus either. True gives it the pointer as well (its own controls, for one).
class PictureSurface extends StatefulWidget {
  /// A surface of [host].
  const PictureSurface({
    super.key,
    required this.host,
    this.fit = BoxFit.contain,
    this.takesPointer = false,
    this.placeholder,
  });

  /// The host whose picture this shows; null shows the [placeholder].
  final PictureHost? host;

  /// How the picture fills the surface's box; what lies past the box is cut.
  final BoxFit fit;

  /// Whether the widget or element gets the pointer, and a widget the focus. Flutter's widgets over and around it get the
  /// pointer either way; a detector around the surface needs `HitTestBehavior.opaque` to get it in the bars beside the picture.
  final bool takesPointer;

  /// What shows while there is no picture here.
  final Widget? placeholder;

  @override
  State<PictureSurface> createState() => _PictureSurfaceState();
}

class _PictureSurfaceState extends State<PictureSurface> {
  PictureHost? _host;
  PictureSeats? _seats;
  PictureSeat? _seat;
  ValueListenable<TickerModeData>? _ticker;
  bool _inTree = true;

  @override
  void initState() {
    super.initState();
    _attach();
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _followTicker();
    _sync();
  }

  // Read without a dependency, so it is read again where the surface is moved to (as tickers of a State are).
  void _followTicker() {
    final ticker = TickerMode.getValuesNotifier(context);
    if (ticker == _ticker) return;
    _ticker?.removeListener(_sync);
    _ticker = ticker..addListener(_sync);
  }

  @override
  void didUpdateWidget(PictureSurface old) {
    super.didUpdateWidget(old);
    if (widget.host != _host) {
      _detach();
      _attach();
      _sync();
    }
  }

  @override
  void deactivate() {
    // Before the platform view below lets go of its nodes, so the element is never in a node that leaves the document.
    _inTree = false;
    _sync();
    super.deactivate();
  }

  @override
  void activate() {
    super.activate();
    _inTree = true;
    _followTicker();
    _sync();
  }

  @override
  void dispose() {
    _ticker?.removeListener(_sync);
    _detach();
    super.dispose();
  }

  void _attach() {
    final host = _host = widget.host;
    if (host == null) return;
    final state = hostState(host);
    state.alive.addListener(_changed);
    final seats = state.seats;
    if (seats == null || seats.disposed) return;
    _seats = seats;
    _seat = seats.take()
      ..shown.addListener(_changed)
      ..changed.addListener(_changed);
  }

  void _detach() {
    final host = _host;
    if (host != null) hostState(host).alive.removeListener(_changed);
    final seat = _seat;
    if (seat != null) {
      seat.shown.removeListener(_changed);
      seat.changed.removeListener(_changed);
      _seats?.leave(seat);
      seat.dispose();
    }
    _host = null;
    _seats = null;
    _seat = null;
  }

  void _sync() {
    final seat = _seat;
    if (seat == null) return;
    seat.inTree = _inTree;
    _seats!.setActive(seat, _inTree && (_ticker?.value.enabled ?? true));
  }

  // A seat can change while another surface leaves the tree, in the middle of a build that may not reach this one: the rebuild waits
  // for the end of the frame then.
  void _changed() {
    if (!mounted) return;
    if (SchedulerBinding.instance.schedulerPhase ==
        SchedulerPhase.persistentCallbacks) {
      SchedulerBinding.instance.addPostFrameCallback((_) {
        if (mounted) setState(() {});
      });
    } else {
      setState(() {});
    }
  }

  @override
  Widget build(BuildContext context) => NotSelectable(child: _picture(context));

  Widget _picture(BuildContext context) {
    final placeholder = widget.placeholder ?? const SizedBox.expand();
    final host = widget.host;
    if (host == null || !hostState(host).alive.value) return placeholder;
    switch (host.picture) {
      case TexturePicture(:final frame):
        return ValueListenableBuilder(
          valueListenable: frame,
          builder: (context, frame, _) => frame == null
              ? placeholder
              : ClipRect(
                  child: SizedBox.expand(
                    child: FittedBox(
                      fit: widget.fit,
                      child: RotatedBox(
                        quarterTurns: frame.quarterTurns,
                        child: SizedBox.fromSize(
                          size: frame.size,
                          child: Texture(textureId: frame.id),
                        ),
                      ),
                    ),
                  ),
                ),
        );
      case ElementPicture():
        final seat = _seat;
        if (seat == null || !seat.shown.value) return placeholder;
        return (_seats!.stage as ElementStage).build(
          context,
          seat,
          fit: widget.fit,
          takesPointer: widget.takesPointer,
        );
      case WidgetPicture():
        final seat = _seat;
        final stage = _seats?.stage as WidgetStage?;
        if (seat == null || stage == null || !stage.holds(seat)) {
          return placeholder;
        }
        return stage.build(
          seat,
          fit: widget.fit,
          takesPointer: widget.takesPointer,
          placeholder: placeholder,
        );
    }
  }
}
