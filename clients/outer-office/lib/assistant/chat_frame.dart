import 'package:caney/shell.dart';
import 'package:flutter/scheduler.dart';
import 'package:material_ui/material_ui.dart';

import '../theme/oo_theme.dart' show ooDisplayFamily;
import 'assistant_panel.dart' show MoneypennyAvatar;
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
  final hers = chat.talking == null && !chat.listing;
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
    title: hers ? 'Moneypenny' : 'Chats',
    size: chat.width,
    minSize: settings.minWidth,
    maxSize: settings.maxWidth,
    maxShare: share,
    keep: false,
    // Her own window is the chat's: it keeps the person's sign-in alive from input there, says
    // why a window did not open and floats her instead.
    windowed: false,
    atStart: chat.side == ChatSide.left,
    // The frame's bar is hers: her portrait and name in our display face, her menu, the work
    // area and the close, with the keys that do each in their tooltips.
    leading: ExcludeSemantics(
      child: hers
          ? const MoneypennyAvatar(size: 28)
          : const Icon(Icons.forum_outlined, size: 24),
    ),
    titleStyle: const TextStyle(
      fontFamily: ooDisplayFamily,
      fontWeight: FontWeight.w700,
      letterSpacing: 1.4,
    ),
    shortcuts: {
      LayoutButton.fill: ChatShortcut.expand.label,
      LayoutButton.window: ChatShortcut.popOut.label,
      LayoutButton.close: ChatShortcut.toggle.label,
    },
    menu: () => chatFrameMenu(chat, null),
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
    framed: true,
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

  void _chatChanged() {
    if (!mounted) return;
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
