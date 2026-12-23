import 'package:caney/shell.dart';
import 'package:caney/windows.dart';
import 'package:flutter/foundation.dart' show ValueListenable;
import 'package:flutter/scheduler.dart';
import 'package:material_ui/material_ui.dart';

import '../shell/oo_shell.dart'
    show OoBreakpoints, ooIconRailWidth, ooRailWidth;
import 'chat_float.dart';
import 'chat_layout.dart';
import 'chat_region.dart';

/// Moneypenny's chat as the right panel of the frame, at the start of the work area when the
/// person docked her on the left.
///
/// [windowWidth] is the window's, to keep the page [ChatSettings.minPageWidth] wide beside her.
/// A closed chat is not kept built: leaving it disposes what a secret prompt or a one-time code
/// in it held, as hiding her always did; her conversation, draft and pictures are the
/// [MoneypennyChat]'s and stay.
ShellPanel chatShellPanel(
  MoneypennyChat chat, {
  required String pageLabel,
  required double windowWidth,
}) {
  final settings = chat.settings;
  final rail = windowWidth >= OoBreakpoints.wide
      ? ooRailWidth
      : ooIconRailWidth;
  final share = windowWidth <= 0
      ? 1.0
      : ((windowWidth - rail - settings.minPageWidth) / windowWidth).clamp(
          0.2,
          1.0,
        );
  return ShellPanel(
    title: 'Moneypenny',
    size: chat.width,
    minSize: settings.minWidth,
    maxSize: settings.maxWidth,
    maxShare: share,
    keep: false,
    atStart: chat.side == ChatSide.left,
    // Her own header is the panel's; its buttons carry the frame's controls.
    header: (context, controls) => const SizedBox.shrink(),
    body: (context) => ChatInFrame(chat: chat, pageLabel: pageLabel),
  );
}

/// The chat as the frame places it now: beside the page, a sheet, the whole window, or (with
/// the work area taken) in the centre.
class ChatInFrame extends StatelessWidget {
  const ChatInFrame({required this.chat, required this.pageLabel, super.key});

  final MoneypennyChat chat;
  final String pageLabel;

  /// How the frame draws the right panel now, in the chat's words.
  static ChatPlacement placementOf(ShellFrameControl frame) {
    if (frame.focus == PanelFocus.right) return ChatPlacement.centre;
    return switch (frame.placement(PanelSlot.right)) {
      PanelPlacement.sheet => ChatPlacement.sheet,
      PanelPlacement.fullScreen => ChatPlacement.fullScreen,
      _ => ChatPlacement.side,
    };
  }

  @override
  Widget build(BuildContext context) => ChatPanel(
    chat: chat,
    placement: placementOf(ShellFrame.of(context)),
    pageLabel: pageLabel,
  );
}

/// Keeps the frame's panel and the chat in step, and draws what the frame has no place for:
/// the floating chat and the note that she is in her own window.
///
/// [MoneypennyChat] is the one store of where she is (`[oo.chat]` of the person, read after
/// sign-in); [layout] holds nothing of its own and is told what the chat says. The person's
/// own moves in the frame (closing the panel, dragging its divider, taking the work area) are
/// told to the chat, which saves them. Put it in the frame's `over` slot.
class ChatFrameBridge extends StatefulWidget {
  const ChatFrameBridge({required this.chat, required this.layout, super.key});

  final MoneypennyChat chat;
  final ShellLayout layout;

  @override
  State<ChatFrameBridge> createState() => _ChatFrameBridgeState();
}

class _ChatFrameBridgeState extends State<ChatFrameBridge> {
  bool _open = false;
  double? _size;
  PanelFocus _focus = PanelFocus.none;
  bool _started = false;

  @override
  void initState() {
    super.initState();
    widget.chat.addListener(_chatChanged);
    widget.layout.addListener(_layoutChanged);
    _later(() {
      // Another person's arrangement is never this one's.
      widget.layout.reset();
      _started = true;
      _toFrame();
    });
  }

  @override
  void didUpdateWidget(ChatFrameBridge old) {
    super.didUpdateWidget(old);
    if (old.chat != widget.chat) {
      old.chat.removeListener(_chatChanged);
      widget.chat.addListener(_chatChanged);
      _started = false;
      _later(() {
        widget.layout.reset();
        _open = false;
        _size = null;
        _focus = PanelFocus.none;
        _started = true;
        _toFrame();
      });
    }
    if (old.layout != widget.layout) {
      old.layout.removeListener(_layoutChanged);
      widget.layout.addListener(_layoutChanged);
    }
  }

  @override
  void dispose() {
    widget.chat.removeListener(_chatChanged);
    widget.layout.removeListener(_layoutChanged);
    super.dispose();
  }

  void _later(VoidCallback run) {
    if (SchedulerBinding.instance.schedulerPhase ==
        SchedulerPhase.persistentCallbacks) {
      SchedulerBinding.instance.addPostFrameCallback((_) {
        if (mounted) run();
      });
    } else {
      run();
    }
  }

  /// Whether the frame's panel holds her: not while she floats over a window that is wide enough,
  /// nor in her own window.
  bool _wantOpen() {
    if (!mounted) return false;
    final width = MediaQuery.sizeOf(context).width;
    return switch (chatPlacement(widget.chat.layout, width)) {
      ChatPlacement.hidden ||
      ChatPlacement.floating ||
      ChatPlacement.away => false,
      _ => true,
    };
  }

  /// Whether the composer had the keys before the frame moved her panel, which builds it anew.
  bool _hadFocus = false;

  void _chatChanged() {
    if (!mounted) return;
    _hadFocus = _hadFocus || widget.chat.composer.hasFocus;
    _later(_toFrame);
    // A rebuild reads the frame's focus.
    setState(() {});
  }

  /// What the chat says, put into the frame's layout.
  void _toFrame() {
    if (!mounted || !_started) return;
    final layout = widget.layout;
    final want = _wantOpen();
    _open = want;
    layout.setPanelOpen(PanelSlot.right, want);
    final width = widget.chat.width;
    _size = width;
    layout.setPanelSize(PanelSlot.right, width, keep: true);
  }

  /// What the person did in the frame, told to the chat.
  void _layoutChanged() {
    if (!mounted || !_started) return;
    final chat = widget.chat;
    final layout = widget.layout;
    final open = layout.panelOpen(PanelSlot.right);
    if (open != _open) {
      _open = open;
      if (!open && _wantOpen()) chat.collapse();
    }
    final size = layout.panelSize(PanelSlot.right);
    if (size != null && size != _size) {
      _size = size;
      chat.resize(size);
    }
  }

  /// The work area taken or given back, in both directions.
  void _reconcileFocus() {
    if (!mounted || !_started) return;
    final frame = ShellFrame.of(context);
    final chat = widget.chat;
    final now = frame.focus;
    if (now != _focus) {
      // The person took the work area (or gave it back) in the frame.
      _focus = now;
      if (now == PanelFocus.right && chat.layout == ChatLayout.docked) {
        chat.toggleExpanded();
      } else if (now != PanelFocus.right &&
          chat.layout == ChatLayout.expanded) {
        chat.dock();
      }
      return;
    }
    final want = chat.layout == ChatLayout.expanded
        ? PanelFocus.right
        : (now == PanelFocus.right ? PanelFocus.none : now);
    if (now != want) {
      frame.setFocus(want);
      _focus = frame.focus;
    }
    if (_hadFocus) {
      _hadFocus = false;
      // After the frame that builds her panel in its new place.
      SchedulerBinding.instance
        ..addPostFrameCallback((_) {
          if (mounted) chat.focusComposer();
        })
        ..scheduleFrame();
    }
  }

  @override
  Widget build(BuildContext context) {
    // A change of the frame builds this, and so reads its focus.
    ShellFrame.of(context);
    final chat = widget.chat;
    SchedulerBinding.instance.addPostFrameCallback((_) => _reconcileFocus());
    final area = ShellFrame.areaOf(context);
    final placement = chatPlacement(
      chat.layout,
      MediaQuery.sizeOf(context).width,
    );
    return Stack(
      children: [
        if (placement == ChatPlacement.floating)
          Positioned.fromRect(
            key: const ValueKey('chat-float-area'),
            rect: area,
            child: FloatingChat(
              chat: chat,
              area: area.size,
              child: ChatPanel(chat: chat, placement: placement),
            ),
          ),
        if (placement == ChatPlacement.away)
          Positioned.fromRect(
            key: const ValueKey('chat-away'),
            rect: area,
            child: Stack(
              children: [
                Positioned(
                  right: 16,
                  bottom: 16,
                  child: ChatAwayNote(chat: chat),
                ),
              ],
            ),
          ),
      ],
    );
  }
}

/// The app's [AppWindows] as the frame sees them: all of them but that a panel may go out to
/// one. Her own window is the chat's (it keeps the person's sign-in alive from input there, says
/// why a window did not open and floats her instead), so the frame's button that sends a panel
/// out is not offered.
class FramedWindows implements AppWindows {
  FramedWindows(this.inner);

  final AppWindows inner;

  @override
  bool get available => false;

  @override
  List<AppWindowHandle> get windows => inner.windows;

  @override
  WindowRefusal? get lastRefusal => inner.lastRefusal;

  @override
  WebWindowFallback? get webFallback => inner.webFallback;

  @override
  ValueListenable<bool> get attended => inner.attended;

  @override
  AppWindowHandle? open(WindowRequest request) => inner.open(request);

  @override
  Widget host(Widget app) => inner.host(app);

  @override
  void addListener(VoidCallback listener) => inner.addListener(listener);

  @override
  void removeListener(VoidCallback listener) => inner.removeListener(listener);

  @override
  void dispose() {}
}
