import 'package:flutter/rendering.dart' show PlatformViewHitTestBehavior;
import 'package:flutter/widgets.dart';
import 'package:web/web.dart' as web;

/// An empty element over a platform view that would keep the pointer: the events made on it come to Flutter. To
/// Flutter's hit test it is a plain box: nothing under it is hit, and it takes no part in a gesture.
/// A platform view brings a focus node, which here is no stop of the walk.
Widget pictureCatch() => MetaData(
  behavior: HitTestBehavior.opaque,
  child: ExcludeFocus(
    child: IgnorePointer(
      child: HtmlElementView.fromTagName(
        tagName: 'div',
        hitTestBehavior: PlatformViewHitTestBehavior.transparent,
        onElementCreated: (element) => (element as web.HTMLElement)
          ..setAttribute('data-caney', 'picture-catch')
          ..style.cssText = 'width:100%;height:100%',
      ),
    ),
  ),
);
