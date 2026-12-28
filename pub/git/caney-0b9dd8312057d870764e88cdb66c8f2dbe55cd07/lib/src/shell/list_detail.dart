import 'dart:async';

import 'package:flutter/scheduler.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'arrow_keys.dart';
import 'edges.dart';
import 'kept_alive.dart';
import 'layout.dart';
import 'menu_back.dart';
import 'moved.dart';
import 'reach.dart';
import 'selectable_text_area.dart';
import 'split.dart';

/// A list and what is chosen in it: beside each other where both have the room, else one at a time, the
/// detail over the list as a page.
///
/// It goes by the room it is given, not by the window: a panel that opens beside it may turn it into a page.
/// The app says what is chosen by giving [detail], or null, and is asked by [onClose] to give null: it adds
/// nothing to a browser's history, which is the address's.
///
/// The list keeps its state and its place while the detail is over it. The detail keeps its state between
/// the two forms, by its key: give each choice a key of its own, or two of them share one state. A detail
/// that goes elsewhere (a window, full screen) takes its state along only if the app moves it there.
class ListDetail extends StatefulWidget {
  const ListDetail({
    super.key,
    required this.list,
    required this.detail,
    required this.onClose,
    this.empty,
    this.sized = SplitPart.second,
    this.size = 480,
    this.listMin = 360,
    this.detailMin = 360,
    this.maxSize = double.infinity,
    this.layout,
    this.id,
    this.onResized,
    this.label,
    this.detailLabel,
  }) : assert(
         (layout == null) == (id == null),
         'a layout keeps the size by an id: give both or neither',
       );

  final Widget list;

  /// What is chosen in the list; null for nothing.
  final Widget? detail;

  /// The person leaves the detail while it is a page: back, or Escape when nothing in it took the key.
  final VoidCallback onClose;

  /// Beside the list while nothing is chosen: a word, or a page of its own. Without one the list has all
  /// the room.
  final Widget? empty;

  /// Which of the two has [size] and is resized by the person, the list first; the other takes the rest.
  final SplitPart sized;

  /// The size before the person changed it.
  final double size;

  /// The least width of each; with less room than both need, the detail is a page.
  final double listMin, detailMin;

  /// The most the sized one is resized to.
  final double maxSize;

  /// Where the size is remembered, under [id] ([ShellLayout.paneSize]).
  final ShellLayout? layout;
  final String? id;

  /// The size the person left the divider at: once, at the end of a drag.
  final ValueChanged<double>? onResized;

  /// What a screen reader calls the divider, and the detail as it opens as a page.
  final String? label, detailLabel;

  /// Whether the [ListDetail] around [context] shows both beside each other: a detail that is a page draws
  /// a button that goes back. True outside of one.
  static bool isBeside(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<_Beside>()?.beside ?? true;

  @override
  State<ListDetail> createState() => _ListDetailState();
}

class _ListDetailState extends State<ListDetail> {
  final _listKey = GlobalKey(debugLabel: 'list');
  final _detailKey = GlobalKey(debugLabel: 'detail');
  final _listScope = FocusScopeNode(debugLabel: 'list');
  final _detailScope = FocusScopeNode(debugLabel: 'detail');

  bool? _beside;
  bool _wasPage = false;

  /// What had the focus in the list as the detail went over it.
  FocusNode? _left;

  double? _kept;

  @override
  void initState() {
    super.initState();
    widget.layout?.addListener(_layoutChanged);
    _kept = _remembered;
  }

  @override
  void didUpdateWidget(ListDetail old) {
    super.didUpdateWidget(old);
    if (old.layout != widget.layout) {
      old.layout?.removeListener(_layoutChanged);
      widget.layout?.addListener(_layoutChanged);
    }
    _kept = _remembered;
  }

  @override
  void dispose() {
    widget.layout?.removeListener(_layoutChanged);
    _listScope.dispose();
    _detailScope.dispose();
    super.dispose();
  }

  /// The layout's, or without one what the person left the divider at.
  double? get _remembered => switch (widget.layout) {
    final layout? => layout.paneSize(widget.id!),
    null => _kept,
  };

  // The layout tells of much that is not this size.
  void _layoutChanged() {
    if (_remembered != _kept) setState(() => _kept = _remembered);
  }

  // Built again with the size it was left at: the size before the drag, given later, is another one then.
  void _resized(double size) {
    setState(() => _kept = size);
    widget.layout?.setPaneSize(widget.id!, size, keep: true);
    widget.onResized?.call(size);
  }

  void _reset() {
    widget.layout!.setPaneSize(widget.id!, null);
    widget.onResized?.call(widget.size);
  }

  /// The focus follows what is in front: to the detail as it becomes a page, back to where it was in the
  /// list as that ends. Beside each other it stays where the person has it, and goes to the list from a detail
  /// that is closed.
  void _focus({required bool beside, required bool page}) {
    final moved = _beside != null && _beside != beside;
    final opened = _beside != null && page && !_wasPage;
    final closed = _wasPage && !page && widget.detail == null;
    final left = !_wasPage && widget.detail == null && _detailScope.hasFocus;
    _beside = beside;
    _wasPage = page;
    if (!moved && !opened && !closed && !left) return;
    if (!KeptAlive.shownOf(context)) return;
    final had = FocusManager.instance.primaryFocus;
    final inList = _listScope.hasFocus;
    FocusNode? next;
    if (opened && !_detailScope.hasFocus) {
      _left = inList ? had : null;
      next = _detailScope;
    } else if (closed) {
      next = _left;
      _left = null;
    } else if (left) {
      // A pointer's keyboard on the screen is not to stay, or to come, for a field nobody pressed.
      final arrows = byArrows(context);
      next = entryOf(
        _listScope.traversalDescendants.where(
          (node) => arrows || fieldOf(node) == null,
        ),
        last: lastIn(_listScope),
      );
    } else if (inList || _detailScope.hasFocus) {
      next = had;
    }
    if (next == null) return;
    // What this build takes the focus from is told in a microtask after it.
    SchedulerBinding.instance.addPostFrameCallback((_) {
      scheduleMicrotask(() {
        if (!mounted || next!.hasFocus || !next.canRequestFocus) return;
        if (next == _detailScope ||
            _listScope.descendants.contains(next) ||
            _detailScope.descendants.contains(next)) {
          // Arrows come to it as to any field: it rests, and opens no keyboard.
          final keys = left ? ArrowKeys.of(context) : null;
          keys != null && keys.arrows ? keys.rest(next) : next.requestFocus();
        }
      });
    });
  }

  /// The arrow to the end of a line goes from the list to the detail beside it, and the one to its start back.
  bool _across(TraversalDirection direction) {
    if (_beside != true || widget.detail == null) return false;
    final to = switch (alongOf(context, direction)) {
      1 when _listScope.hasFocus => _detailScope,
      -1 when _detailScope.hasFocus => _listScope,
      _ => null,
    };
    final entry = to == null
        ? null
        : entryOf(to.traversalDescendants, last: lastIn(to));
    entry?.requestFocus();
    return entry != null;
  }

  @override
  Widget build(BuildContext context) {
    final front = KeptAlive.shownOf(context);
    return LayoutBuilder(
      builder: (context, box) {
        final beside =
            box.maxWidth >= widget.listMin + widget.detailMin + splitLine;
        final page = !beside && widget.detail != null;
        _focus(beside: beside, page: page);
        final list = Moved(
          key: _listKey,
          child: InFront(
            shown: !page,
            child: FocusScope.withExternalFocusNode(
              focusScopeNode: _listScope,
              child: FocusTraversalGroup(
                child: PartText(apart: true, child: widget.list),
              ),
            ),
          ),
        );
        final detail = widget.detail == null
            ? null
            : Moved(
                key: _detailKey,
                child: Semantics(
                  container: true,
                  explicitChildNodes: true,
                  scopesRoute: page,
                  namesRoute: page && widget.detailLabel != null,
                  label: page ? widget.detailLabel : null,
                  child: CallbackShortcuts(
                    bindings: {
                      if (page)
                        const SingleActivator(LogicalKeyboardKey.escape):
                            widget.onClose,
                    },
                    child: FocusScope.withExternalFocusNode(
                      focusScopeNode: _detailScope,
                      child: FocusTraversalGroup(
                        child: PartText(apart: true, child: widget.detail!),
                      ),
                    ),
                  ),
                ),
              );
        final second = detail ?? widget.empty;
        // Sections that are kept share one route: one that is hidden has no say in back.
        return PopScope<Object?>(
          canPop: !page || !front,
          onPopInvokedWithResult: (popped, _) {
            if (!popped && page && front && !menuTakesBack(context)) {
              widget.onClose();
            }
          },
          child: ArrowEdge(
            after: _across,
            child: _Beside(
              beside: beside,
              child: beside && second != null
                  ? SplitPane(
                      first: list,
                      second: second,
                      sized: widget.sized,
                      size: _kept ?? widget.size,
                      defaultSize: widget.size,
                      minSize: widget.sized == SplitPart.first
                          ? widget.listMin
                          : widget.detailMin,
                      otherMin: widget.sized == SplitPart.first
                          ? widget.detailMin
                          : widget.listMin,
                      maxSize: widget.maxSize,
                      label: widget.label,
                      onEnd: _resized,
                      onReset: widget.layout == null ? null : _reset,
                    )
                  : Stack(fit: StackFit.expand, children: [list, ?detail]),
            ),
          ),
        );
      },
    );
  }
}

class _Beside extends InheritedWidget {
  const _Beside({required this.beside, required super.child});

  final bool beside;

  @override
  bool updateShouldNotify(_Beside old) => beside != old.beside;
}
