import 'dart:async';

import 'package:flutter/foundation.dart' show defaultTargetPlatform;
import 'package:flutter/gestures.dart' show PointerDeviceKind;
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../look.dart';
import 'files/calls.dart';
import 'shell/focus_ring.dart';
import 'shell/notices.dart';
import 'shell/shell_words.dart';
import 'shell/tool_button.dart';
import 'web/browser_menu.dart';

/// [child] as a link: a press opens it here; the middle button, or a press with Ctrl (Cmd on a Mac), aside; the right button, a held
/// press or the menu key a menu of both, with its address to copy.
///
/// Buttons inside [child] keep their own presses.
class AppLink extends StatefulWidget {
  const AppLink({
    super.key,
    required this.onOpen,
    this.address,
    this.onOpenAside,
    this.menu,
    this.label,
    this.borderRadius,
    this.focusNode,
    required this.child,
  });

  final VoidCallback onOpen;

  /// Where what it opens is found from outside the app, whole (`pageLink` makes it of a route in a browser): what a new tab opens and
  /// what is copied. Null: neither is offered.
  final Uri? address;

  /// Opens it aside in the app's own way, a window for one, in place of a new tab at [address].
  final VoidCallback? onOpenAside;

  /// The app's own entries, after the link's.
  final ShellMenuItems? menu;

  /// What a screen reader says in place of the words in [child].
  final String? label;

  /// The corners of its focus ring and its ink; [LookTokens.controlRadius] when null.
  final BorderRadius? borderRadius;

  final FocusNode? focusNode;
  final Widget child;

  @override
  State<AppLink> createState() => _AppLinkState();
}

class _AppLinkState extends State<AppLink> {
  final _menu = GlobalKey<MenuAtState>();

  bool get _hasAside => widget.onOpenAside != null || widget.address != null;

  void _aside() {
    if (widget.onOpenAside case final aside?) {
      aside();
    } else if (widget.address case final address?) {
      unawaited(openLink(context, address));
    }
  }

  void _pressed() {
    final keys = HardwareKeyboard.instance;
    final aside = defaultTargetPlatform == TargetPlatform.macOS
        ? keys.isMetaPressed
        : keys.isControlPressed;
    aside && _hasAside ? _aside() : widget.onOpen();
  }

  Future<void> _copy(Uri address) async {
    final words = ShellWords.of(context);
    final notices = ShellNotices.maybeOf(context);
    final copied = await copyText(context, '$address');
    notices?.show(
      copied ? words.copied : '${words.linkNotCopied} $address',
      kind: copied ? NoticeKind.info : NoticeKind.error,
    );
  }

  FutureOr<List<ShellMenuItem>> _items() {
    final words = ShellWords.of(context);
    final own = [
      ShellMenuItem(label: words.linkOpen, onPressed: widget.onOpen),
      if (_hasAside)
        ShellMenuItem(
          label: widget.onOpenAside == null
              ? words.linkNewTab
              : words.linkNewWindow,
          onPressed: _aside,
        ),
      if (widget.address case final address?)
        ShellMenuItem(
          label: words.linkCopy,
          onPressed: () => unawaited(_copy(address)),
        ),
    ];
    List<ShellMenuItem> andMore(List<ShellMenuItem> more) => [
      ...own,
      if (more.isNotEmpty) const ShellMenuItem.divider(),
      ...more,
    ];
    return switch (widget.menu?.call()) {
      null => own,
      final Future<List<ShellMenuItem>> later => later.then(andMore),
      final List<ShellMenuItem> now => andMore(now),
    };
  }

  void _open([Offset? global]) {
    final box = context.findRenderObject();
    if (box is! RenderBox) return;
    _menu.currentState?.open(
      _items,
      position: global == null
          ? Offset(8, box.size.height)
          : box.globalToLocal(global),
    );
  }

  KeyEventResult _key(FocusNode node, KeyEvent event) {
    if (event is! KeyDownEvent || !node.hasPrimaryFocus) {
      return KeyEventResult.ignored;
    }
    final keys = HardwareKeyboard.instance;
    switch (event.logicalKey) {
      case LogicalKeyboardKey.contextMenu:
      case LogicalKeyboardKey.f10 when keys.isShiftPressed:
        _open();
      case LogicalKeyboardKey.enter || LogicalKeyboardKey.numpadEnter:
        _pressed();
      default:
        return KeyEventResult.ignored;
    }
    return KeyEventResult.handled;
  }

  @override
  Widget build(BuildContext context) {
    final corner =
        widget.borderRadius ??
        BorderRadius.circular(LookTokens.of(context).controlRadius);
    return MenuAt(
      key: _menu,
      builder: (context, _, _) => NoBrowserMenu(
        child: GestureDetector(
          excludeFromSemantics: true,
          supportedDevices: const {
            PointerDeviceKind.touch,
            PointerDeviceKind.stylus,
            PointerDeviceKind.invertedStylus,
          },
          onLongPressStart: (at) => _open(at.globalPosition),
          child: Semantics(
            container: true,
            link: true,
            label: widget.label,
            child: FocusRing(
              radius: corner,
              child: Material(
                type: MaterialType.transparency,
                child: Focus(
                  focusNode: widget.focusNode,
                  onKeyEvent: _key,
                  child: InkWell(
                    canRequestFocus: false,
                    borderRadius: corner,
                    onTap: _pressed,
                    onTertiaryTapUp: _hasAside ? (_) => _aside() : null,
                    onSecondaryTapUp: (at) => _open(at.globalPosition),
                    child: widget.label == null
                        ? widget.child
                        : ExcludeSemantics(child: widget.child),
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
