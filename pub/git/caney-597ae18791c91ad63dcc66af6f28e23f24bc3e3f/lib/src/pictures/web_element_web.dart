import 'dart:js_interop';

import 'package:flutter/rendering.dart' show PlatformViewHitTestBehavior;
import 'package:flutter/widgets.dart';
import 'package:web/web.dart' as web;

import 'checks.dart';
import 'limits.dart';

/// Builds a transparent-hit-test `<img>` platform view for cross-origin web pictures whose server omits CORS headers.
///
/// Never exposes [address] in `toString` or diagnostics, checks `naturalWidth`/`naturalHeight` against [limits] once
/// loaded, and clears `src` on dispose so the browser can reclaim decoded buffers.
Widget buildWebPictureElement({
  required String address,
  required Size box,
  required BoxFit fit,
  required AlignmentGeometry alignment,
  required bool matchTextDirection,
  required PictureLimits limits,
  required VoidCallback onLoaded,
  required ValueChanged<PictureFailure> onFailed,
}) => _WebPictureElement(
  address: address,
  box: box,
  fit: fit,
  alignment: alignment,
  matchTextDirection: matchTextDirection,
  limits: limits,
  onLoaded: onLoaded,
  onFailed: onFailed,
);

class _WebPictureElement extends StatefulWidget {
  const _WebPictureElement({
    required this.address,
    required this.box,
    required this.fit,
    required this.alignment,
    required this.matchTextDirection,
    required this.limits,
    required this.onLoaded,
    required this.onFailed,
  });

  final String address;

  /// What it stands in, for the fits that depend on its shape.
  final Size box;
  final BoxFit fit;
  final AlignmentGeometry alignment;
  final bool matchTextDirection;
  final PictureLimits limits;
  final VoidCallback onLoaded;
  final ValueChanged<PictureFailure> onFailed;

  @override
  State<_WebPictureElement> createState() => _WebPictureElementState();
}

class _WebPictureElementState extends State<_WebPictureElement> {
  web.HTMLImageElement? _img;
  bool _ready = false;

  late final JSFunction _onLoad = ((web.Event _) => _handleLoad()).toJS;
  late final JSFunction _onError = ((web.Event _) => _handleError()).toJS;

  void _handleLoad() {
    final img = _img;
    if (!mounted || img == null) return;
    final w = img.naturalWidth;
    final h = img.naturalHeight;
    final over = widget.limits.check(width: w, height: h);
    if (over != null) {
      img.src = '';
      widget.onFailed(over);
      return;
    }
    _ready = true;
    _applyStyle();
    widget.onLoaded();
  }

  void _handleError() {
    final img = _img;
    if (!mounted || img == null) return;
    if (img.getAttribute('src')?.isEmpty ?? true) return;
    img.src = '';
    widget.onFailed(const PictureFailure(kind: PictureFailureKind.loadFailed));
  }

  void _attach(web.HTMLImageElement img) {
    _detach();
    _img = img;
    _ready = false;
    img
      ..alt = ''
      // Another server is not told the page's address.
      ..referrerPolicy = 'no-referrer'
      ..draggable = false
      ..setAttribute('aria-hidden', 'true')
      ..setAttribute('decoding', 'async')
      ..addEventListener('load', _onLoad)
      ..addEventListener('error', _onError);
    _applyStyle();
    img.src = widget.address;
    // Cached images may already be complete synchronously after setting `src`.
    if (img.complete && img.naturalWidth > 0) _handleLoad();
  }

  void _detach() {
    final img = _img;
    if (img == null) return;
    _img = null;
    img
      ..removeEventListener('load', _onLoad)
      ..removeEventListener('error', _onError)
      ..src = '';
  }

  void _applyStyle() {
    final img = _img;
    if (img == null || !mounted) return;
    final dir = Directionality.maybeOf(context) ?? TextDirection.ltr;
    final resolved = widget.alignment.resolve(dir);
    final flip = widget.matchTextDirection && dir == TextDirection.rtl;
    final xPct = ((flip ? -resolved.x : resolved.x) + 1) * 50;
    final yPct = (resolved.y + 1) * 50;
    final style = img.style;
    style
      ..setProperty('display', 'block')
      ..setProperty('width', '100%')
      ..setProperty('height', '100%')
      ..setProperty('object-fit', _objectFit(img))
      ..setProperty(
        'object-position',
        '${xPct.toStringAsFixed(1)}% ${yPct.toStringAsFixed(1)}%',
      )
      ..setProperty('pointer-events', 'none')
      ..setProperty('user-select', 'none')
      ..setProperty('transform', flip ? 'scaleX(-1)' : '')
      ..setProperty('visibility', _ready ? 'visible' : 'hidden');
  }

  String _objectFit(web.HTMLImageElement img) {
    switch (widget.fit) {
      case BoxFit.contain:
        return 'contain';
      case BoxFit.cover:
        return 'cover';
      case BoxFit.fill:
        return 'fill';
      case BoxFit.none:
        return 'none';
      case BoxFit.scaleDown:
        return 'scale-down';
      case BoxFit.fitWidth || BoxFit.fitHeight:
        final w = img.naturalWidth.toDouble();
        final h = img.naturalHeight.toDouble();
        if (w <= 0 || h <= 0 || widget.box.isEmpty) return 'contain';
        final wider = w / h >= widget.box.width / widget.box.height;
        return (widget.fit == BoxFit.fitWidth) == wider ? 'contain' : 'cover';
    }
  }

  @override
  void didUpdateWidget(_WebPictureElement oldWidget) {
    super.didUpdateWidget(oldWidget);
    final img = _img;
    if (img == null) return;
    // The address stays: another source takes the element away first.
    if (oldWidget.box != widget.box ||
        oldWidget.fit != widget.fit ||
        oldWidget.alignment != widget.alignment ||
        oldWidget.matchTextDirection != widget.matchTextDirection) {
      _applyStyle();
    }
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _applyStyle();
  }

  @override
  void dispose() {
    _detach();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => HtmlElementView.fromTagName(
    tagName: 'img',
    hitTestBehavior: PlatformViewHitTestBehavior.transparent,
    onElementCreated: (element) {
      if (!mounted) {
        (element as web.HTMLImageElement).src = '';
        return;
      }
      _attach(element as web.HTMLImageElement);
    },
  );
}
