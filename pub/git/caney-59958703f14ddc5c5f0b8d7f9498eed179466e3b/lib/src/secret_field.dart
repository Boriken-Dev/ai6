import 'dart:async';

import 'package:flutter/rendering.dart';
import 'package:flutter/scheduler.dart';
import 'package:material_ui/material_ui.dart';

import 'files/field_copies_io.dart'
    if (dart.library.js_interop) 'files/field_copies_web.dart';
import 'files/secret_copy.dart';

/// Around a field that shows a secret, as a password the person reveals: what is copied or cut from it, by keys, by its menu, by a screen
/// reader or by the browser, goes the way of [copySecret], private and taken off the clipboard after a while.
///
/// A cut takes the text out once the copy is on the clipboard. Where the system takes no private copy, as on a phone, nothing is copied.
///
/// In a browser with semantics on, a press on a button in the field's decoration leaves the typing in the field.
class SecretField extends StatefulWidget {
  const SecretField({
    super.key,
    this.clearAfter = const Duration(seconds: 30),
    required this.builder,
  });

  /// When a copy goes from the clipboard, as for [copySecret]; null: it stays.
  final Duration? clearAfter;

  /// Gives the field itself, a `TextField` or a `TextFormField`, whose `contextMenuBuilder` is `menu` or a menu of the app's own that calls
  /// it. Any other widget is a [FlutterError].
  final Widget Function(
    BuildContext context,
    EditableTextContextMenuBuilder menu,
  )
  builder;

  @override
  State<SecretField> createState() => _SecretFieldState();
}

class _SecretFieldState extends State<SecretField> {
  int? _view;
  void Function()? _deaf;
  void Function()? _letGo;

  EditableTextState? _watched;
  BuildContext? _shownMenu;
  bool _menuCheckPending = false;

  @override
  void initState() {
    super.initState();
    FocusManager.instance.addListener(_focusMoved);
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final view = View.maybeOf(context)?.viewId;
    if (view == _view) return;
    _deaf?.call();
    _letGo?.call();
    _view = view;
    _deaf = view == null
        ? null
        : hearFieldCopies(view, isSeen: _isSeen, copies: _browserCopies);
    _letGo = view == null ? null : keepFieldFocus(view, covers: _covers);
  }

  @override
  void dispose() {
    FocusManager.instance.removeListener(_focusMoved);
    _deaf?.call();
    _letGo?.call();
    super.dispose();
  }

  // Whether the point of the view is on the field, the buttons of its decoration with it.
  bool _covers(double x, double y) {
    final box = context.findRenderObject();
    return box is RenderBox &&
        box.hasSize &&
        box.size.contains(box.globalToLocal(Offset(x, y)));
  }

  void _focusMoved() {
    final field = _field;
    if (field == _watched) return;
    _watched = field;
    _shownMenu = null;
    if (field == null) return;
    final controls = field.widget.selectionControls;
    if (controls != null && controls is! TextSelectionHandleControls) {
      field.hideToolbar();
      field.widget.focusNode.unfocus();
      throw FlutterError(
        'Use TextSelectionHandleControls with SecretField so Flutter uses its supplied menu.',
      );
    }
    _watchMenu();
  }

  // The supplied menu must be mounted in each open toolbar.
  void _watchMenu() {
    if (_menuCheckPending) return;
    _menuCheckPending = true;
    SchedulerBinding.instance.addPostFrameCallback((_) {
      _menuCheckPending = false;
      final field = _watched;
      if (!mounted || field == null || !field.mounted) return;
      _watchMenu();
      // ignore: invalid_use_of_visible_for_testing_member
      final overlay = field.selectionOverlay;
      if (_shownMenu?.mounted != true &&
          overlay != null &&
          overlay.toolbarIsVisible &&
          !overlay.spellCheckToolbarIsVisible) {
        field.hideToolbar(false);
        throw _otherMenu();
      }
    });
  }

  FlutterError _otherMenu() => FlutterError(
    'Give the field in a SecretField "contextMenuBuilder: menu" or include that menu in your own context menu.',
  );

  Widget _menu(BuildContext context, EditableTextState field) => Builder(
    builder: (context) {
      _shownMenu = context;
      return _buildMenu(field);
    },
  );

  // The field's menu: copy and cut as a secret, paste and select all, and nothing that gives the text to another program.
  Widget _buildMenu(EditableTextState field) {
    // iOS pastes from its own menu without telling the person that the app read the clipboard.
    if (SystemContextMenu.isSupportedByField(field)) {
      return SystemContextMenu.editableText(
        editableTextState: field,
        items: [
          for (final item in SystemContextMenu.getDefaultItems(field))
            if (item is IOSSystemContextMenuItemPaste ||
                item is IOSSystemContextMenuItemSelectAll)
              item,
        ],
      );
    }
    VoidCallback copies({required bool cut}) => () {
      field.hideToolbar(cut);
      unawaited(_copy(field, field.textEditingValue, cut: cut));
    };
    final takes = takesSecrets(field.context);
    return AdaptiveTextSelectionToolbar.buttonItems(
      anchors: field.contextMenuAnchors,
      buttonItems: [
        for (final item in field.contextMenuButtonItems)
          ?switch (item.type) {
            ContextMenuButtonType.copy when takes => item.copyWith(
              onPressed: copies(cut: false),
            ),
            ContextMenuButtonType.cut when takes => item.copyWith(
              onPressed: copies(cut: true),
            ),
            ContextMenuButtonType.paste ||
            ContextMenuButtonType.selectAll => item,
            _ => null,
          },
      ],
    );
  }

  /// Copies what is selected in [shown], the text of [field].
  Future<void> _copy(
    EditableTextState field,
    TextEditingValue shown, {
    required bool cut,
  }) async {
    final chosen = shown.selection;
    if (!chosen.isValid ||
        chosen.isCollapsed ||
        field.widget.obscureText ||
        !field.widget.selectionEnabled ||
        (cut && field.widget.readOnly)) {
      return;
    }
    final text = chosen.textInside(shown.text);
    // Called before anything is awaited: a browser gives its clipboard to the press alone.
    final answer = await copySecret(
      field.context,
      () async => text,
      clearAfter: widget.clearAfter,
    );
    if (!field.mounted || answer is! SecretCopied) return;
    final now = field.textEditingValue;
    if (cut && !field.widget.readOnly && now.text == shown.text) {
      field.userUpdateTextEditingValue(
        now.replaced(chosen, ''),
        SelectionChangedCause.keyboard,
      );
    }
    unawaited(field.clipboardStatus.update());
  }

  static EditableTextState? get _focused =>
      primaryFocus?.context?.findAncestorStateOfType<EditableTextState>();

  // The field in here that has the focus.
  EditableTextState? get _field {
    final field = _focused;
    return field?.context.findAncestorStateOfType<_SecretFieldState>() == this
        ? field
        : null;
  }

  // The browser may be in a field before the app's focus is, as it comes back from a window of the app: that one is known by its [text].
  EditableTextState? _fieldWith(String text) {
    var found = _field;
    final focused = _focused;
    if (found == null &&
        focused != null &&
        focused.textEditingValue.text == text &&
        View.maybeOf(focused.context)?.viewId == _view) {
      return null;
    }
    void visit(Element element) {
      if (found != null) return;
      if (element case StatefulElement(:final EditableTextState state)
          when state.textEditingValue.text == text) {
        found = state;
      } else {
        element.visitChildren(visit);
      }
    }

    context.visitChildElements(visit);
    return found;
  }

  bool _isSeen(String text) => _fieldWith(text)?.widget.obscureText == false;

  void _copies({required bool cut}) {
    if (_field case final field?) {
      unawaited(_copy(field, field.textEditingValue, cut: cut));
    }
  }

  // The element's own text and selection are given: Flutter hears of a selection a moment later.
  bool _browserCopies(TextEditingValue shown, {required bool cut}) {
    final field = _fieldWith(shown.text);
    if (field == null) return false;
    unawaited(_copy(field, shown, cut: cut));
    return true;
  }

  @override
  Widget build(BuildContext context) {
    final field = widget.builder(context, _menu);
    // In a release build too: anything between here and the field may copy the text as any other.
    if (field is! TextField && field is! TextFormField) {
      throw FlutterError(
        "SecretField's builder must return the field itself, a TextField or a TextFormField, not a ${field.runtimeType}: put what goes "
        'around the field around the SecretField.',
      );
    }
    if (field is TextField &&
        field.contextMenuBuilder == const TextField().contextMenuBuilder) {
      throw _otherMenu();
    }
    return Actions(
      actions: {
        CopySelectionTextIntent: CallbackAction<CopySelectionTextIntent>(
          onInvoke: (intent) {
            _copies(cut: intent.collapseSelection);
            return null;
          },
        ),
      },
      child: _CopiesHeard(copies: _copies, child: field),
    );
  }
}

/// A screen reader's copy and cut of the field in [child] are [copies], since the field answers them by no intent.
class _CopiesHeard extends SingleChildRenderObjectWidget {
  const _CopiesHeard({required this.copies, required super.child});

  final void Function({required bool cut}) copies;

  @override
  RenderObject createRenderObject(BuildContext context) =>
      _RenderCopiesHeard(copies);

  @override
  void updateRenderObject(
    BuildContext context,
    _RenderCopiesHeard renderObject,
  ) => renderObject.copies = copies;
}

class _RenderCopiesHeard extends RenderProxyBox {
  _RenderCopiesHeard(this.copies);

  // Read as it is called: a change needs no new semantics.
  void Function({required bool cut}) copies;

  @override
  void describeSemanticsConfiguration(SemanticsConfiguration config) {
    super.describeSemanticsConfiguration(config);
    config
      // Says nothing, and makes this a part of the tree that takes the field's part in: what is changed in it below holds then.
      ..textDirection = null
      ..childConfigurationsDelegate = _hear;
  }

  ChildSemanticsConfigurationsResult _hear(List<SemanticsConfiguration> parts) {
    final all = ChildSemanticsConfigurationsResultBuilder();
    for (final part in parts) {
      if (part.getActionHandler(SemanticsAction.copy) != null) {
        part.onCopy = () => copies(cut: false);
      }
      if (part.getActionHandler(SemanticsAction.cut) != null) {
        part.onCut = () => copies(cut: true);
      }
      all.markAsMergeUp(part);
    }
    return all.build();
  }
}
