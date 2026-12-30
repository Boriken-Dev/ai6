import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import 'open_menus.dart';

/// Whether a menu of caney on the route of [context] is open. A Back refused there is that menu's, and whatever else of caney
/// is told of it leaves it alone. Asked while the route tells of the pop, before the menu has closed.
bool menuTakesBack(BuildContext context) {
  if (openMenus.isEmpty) return false;
  final route = ModalRoute.of(context);
  return route != null &&
      openMenus.any((menu) => menu.route == route && !menu.yields);
}

/// A [MenuAnchor] whose open menu the system's Back closes: of one opened from within another, the inner first. A menu
/// outside any route does not have the app take Back.
class BackMenuAnchor extends StatefulWidget {
  const BackMenuAnchor({
    super.key,
    this.controller,
    this.childFocusNode,
    required this.menuChildren,
    this.onOpen,
    this.onClose,
    required this.builder,
  });

  final MenuController? controller;
  final FocusNode? childFocusNode;
  final List<Widget> menuChildren;
  final VoidCallback? onOpen, onClose;
  final RawMenuAnchorChildBuilder builder;

  @override
  State<BackMenuAnchor> createState() => _BackMenuAnchorState();
}

class _BackMenuAnchorState extends State<BackMenuAnchor> implements OpenMenu {
  final _own = MenuController();
  late final _entry = _BackEntry(_back);
  // The route that has [_entry], only while the menu is open: a route tells the system of each entry it gets or loses.
  ModalRoute<Object?>? _route;

  MenuController get _menu => widget.controller ?? _own;

  @override
  ModalRoute<Object?>? get route => _route;

  @override
  bool get yields => false;

  @override
  void close() => _menu.close();

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    // Open, it may have been moved to another route.
    if (openMenus.contains(this)) _enter(ModalRoute.of(context));
  }

  @override
  void dispose() {
    openMenus.remove(this);
    _enter(null);
    super.dispose();
  }

  void _enter(ModalRoute<Object?>? route) {
    if (route == _route) return;
    _route?.unregisterPopEntry(_entry);
    _route = route;
    route?.registerPopEntry(_entry);
  }

  void _shown(bool open) {
    openMenus.remove(this);
    if (open) openMenus.add(this);
    _enter(open ? ModalRoute.of(context) : null);
  }

  // The route tells every entry of a refused pop. The menu closes after all have been told, as they ask [menuTakesBack]
  // meanwhile.
  void _back() {
    final last = openMenus.lastIndexWhere((menu) => menu.route == _route);
    if (last < 0 || openMenus[last] != this) return;
    scheduleMicrotask(() {
      if (mounted) close();
    });
  }

  @override
  Widget build(BuildContext context) => MenuAnchor(
    // The dialog's colour and edge, whatever themes the app has.
    style: MenuStyle(
      backgroundColor: WidgetStatePropertyAll(LookTokens.of(context).raised),
      surfaceTintColor: const WidgetStatePropertyAll(Colors.transparent),
      side: WidgetStatePropertyAll(
        BorderSide(color: LookTokens.of(context).border),
      ),
    ),
    controller: _menu,
    childFocusNode: widget.childFocusNode,
    menuChildren: widget.menuChildren,
    onOpen: () {
      _shown(true);
      widget.onOpen?.call();
    },
    onClose: () {
      _shown(false);
      widget.onClose?.call();
    },
    builder: widget.builder,
  );
}

/// What a route asks before it pops: always refused, as the route has it only while the menu is open.
final class _BackEntry extends PopEntry<Object?> {
  _BackEntry(this.back);

  final VoidCallback back;

  @override
  final ValueListenable<bool> canPopNotifier = const _Never();

  @override
  void onPopInvokedWithResult(bool didPop, Object? result) {
    if (!didPop) back();
  }
}

final class _Never implements ValueListenable<bool> {
  const _Never();

  @override
  bool get value => false;

  @override
  void addListener(VoidCallback listener) {}

  @override
  void removeListener(VoidCallback listener) {}
}
