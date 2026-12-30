import 'dart:async';

import 'package:caney/shell.dart' show ShellMenuItem, ToolButton;
import 'package:flutter/semantics.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../charges/attach_view.dart';
import '../routes/oo_route.dart';
import '../shell/oo_shell.dart';
import '../theme/oo_icon.dart';
import '../theme/oo_theme.dart';
import 'assistant_controller.dart';
import 'assistant_panel.dart';
import 'chat_layout.dart';
import 'chat_menu.dart';
import 'export.dart' as exporting;
import 'chat_scope.dart';
import 'chat_people.dart';
import 'chat_parts.dart' show ChatAvatar;
import 'entry_kind.dart' show holdsMarks;
import 'navigation_card.dart';

/// How long [chat] takes to move, unless the platform asks for no animations.
Duration chatTransition(BuildContext context, MoneypennyChat chat) =>
    MediaQuery.disableAnimationsOf(context)
    ? Duration.zero
    : Duration(milliseconds: chat.settings.transitionMs);

/// Moneypenny's chat around the app shell [child]: her keyboard shortcuts, the full-screen
/// chat of narrow windows, her own window, and the layout [personId] chose last time.
///
/// Without a [chat] (the preview, or before sign-in) it is only [child].
class ChatShell extends StatefulWidget {
  const ChatShell({
    required this.chat,
    required this.child,
    this.personId,
    this.route,
    this.operations = const [],
    this.onLink,
    this.onMemory,
    this.onOwnAgent,
    super.key,
  });

  final MoneypennyChat? chat;
  final Widget child;
  final String? personId;

  /// The route of the app page the person is on, sent with each message to her.
  final OoRoute? route;

  /// The Operations the person may pick as the chat's scope.
  final List<String> operations;

  /// Opens an app page one of her views, links or navigation cards points to.
  final void Function(String link)? onLink;

  /// Opens her memory of the person above the given context.
  final void Function(BuildContext context)? onMemory;

  /// Opens the Your agents page for the given context.
  final void Function(BuildContext context)? onOwnAgent;

  @override
  State<ChatShell> createState() => _ChatShellState();
}

class _ChatShellState extends State<ChatShell> {
  ModalRoute<Object?>? _route;
  StreamSubscription<AssistantEntry>? _arrivals;

  @override
  void initState() {
    super.initState();
    widget.chat?.addListener(_changed);
    HardwareKeyboard.instance.addHandler(_key);
    _hand(widget.chat);
    _listen(widget.chat);
  }

  void _listen(MoneypennyChat? chat) {
    unawaited(_arrivals?.cancel());
    _arrivals = chat?.controller.arrivals.listen(_arrived);
  }

  /// Opens a page she offers at once when the person chose that and nothing (a dialog, a
  /// sheet) covers the page. Otherwise the card waits for Open: always when the conversation
  /// holds marks (she read what an exposed Run wrote), whatever the person chose.
  void _arrived(AssistantEntry entry) {
    final chat = widget.chat;
    if (entry.role != 'navigation' ||
        chat == null ||
        !mounted ||
        !chat.followAtOnce ||
        holdsMarks(entry.data) ||
        !(_route?.isCurrent ?? true)) {
      return;
    }
    final OoRoute route;
    try {
      route = navigationRoute(entry.data);
    } on FormatException {
      return;
    }
    widget.onLink?.call(route.toUri());
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _route = ModalRoute.of(context);
  }

  @override
  void didUpdateWidget(ChatShell old) {
    super.didUpdateWidget(old);
    if (old.chat != widget.chat) {
      old.chat?.removeListener(_changed);
      widget.chat?.addListener(_changed);
      _listen(widget.chat);
    }
    _hand(widget.chat);
  }

  @override
  void dispose() {
    unawaited(_arrivals?.cancel());
    HardwareKeyboard.instance.removeHandler(_key);
    widget.chat?.removeListener(_changed);
    final chat = widget.chat;
    if (chat != null && chat.windowContext == context) {
      chat.windowContext = null;
    }
    super.dispose();
  }

  /// Gives [chat] this page's context and callbacks, and restores the person's layout.
  void _hand(MoneypennyChat? chat) {
    if (chat == null) return;
    chat
      ..onLink = widget.onLink
      ..onMemory = widget.onMemory
      ..onOwnAgent = widget.onOwnAgent
      ..operations = widget.operations;
    chat.windowContext = context;
    final route = widget.route;
    final person = widget.personId;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted || widget.chat != chat) return;
      if (chat.route.value != route) chat.route.value = route;
      if (person != null && chat.person != person) {
        final narrow = MediaQuery.sizeOf(context).width < OoBreakpoints.compact;
        chat.restore(person, narrow: narrow);
      }
    });
  }

  void _changed() {
    if (!mounted) return;
    setState(() {});
    widget.chat?.syncWindow(context);
  }

  bool _key(KeyEvent event) {
    final chat = widget.chat;
    // Something covers the page (a dialog, the Memory page): its keys are its own.
    if (chat == null || !mounted || !(_route?.isCurrent ?? true)) return false;
    return chat.handleKey(event, width: MediaQuery.sizeOf(context).width);
  }

  @override
  Widget build(BuildContext context) => widget.child;
}

/// The one mounted chat: the conversation, its header buttons for [placement], and the
/// "Moneypenny" landmark around it. [inWindow] is her own window.
class ChatPanel extends StatelessWidget {
  const ChatPanel({
    required this.chat,
    required this.placement,
    this.pageLabel,
    this.inWindow = false,
    this.framed = false,
    this.onBringBack,
    this.onHide,
    super.key,
  });

  final MoneypennyChat chat;
  final ChatPlacement placement;

  /// The page "Back to …" returns to, where [placement] is centre.
  final String? pageLabel;
  final bool inWindow;

  /// Whether the frame draws the bar above the chat (its title, menu, work-area and close
  /// buttons), so the chat draws neither those nor the "Back to" chip of the centre.
  final bool framed;

  /// What Bring back and Hide do in a window that is a second copy of the app (the browser's
  /// pop-out); by default they act on [chat].
  final VoidCallback? onBringBack;
  final VoidCallback? onHide;

  @override
  Widget build(BuildContext context) {
    final panel = Semantics(
      container: true,
      explicitChildNodes: true,
      role: SemanticsRole.complementary,
      label: 'Moneypenny',
      child: Focus(
        focusNode: chat.region,
        child: ListenableBuilder(
          listenable: Listenable.merge([chat.route, chat]),
          builder: (context, _) => AssistantPanel(
            // Keeps the scroll and the panel's state as it moves around the page. The
            // full-screen chat mounts its own: moving a keyed subtree out of it into the
            // page's just-onstage region fails Flutter's semantics geometry assertion.
            key: inWindow || placement == ChatPlacement.fullScreen
                ? null
                : chat.panelKey,
            controller: chat.controller,
            route: chat.scope,
            scopeBar: ChatScopeBar(
              scope: chat.scope,
              offered: chat.offeredScope,
              operations: chat.operations,
              following: chat.scopeMode == ChatScopeMode.followPage,
              onPick: chat.pinScope,
              onClear: chat.clearScope,
              onFollow: chat.followPage,
            ),
            onOpen: (link) => chat.onLink?.call(link),
            onMemory: chat.onMemory == null
                ? null
                : () => chat.onMemory?.call(context),
            onOwnAgent: chat.onOwnAgent == null
                ? null
                : () => chat.onOwnAgent?.call(context),
            proposalWait: chat.proposalWait,
            pageActions: chat.pageActions,
            missions: chat.missions,
            transcripts: chat.transcripts,
            takesImages: chat.takesImages,
            images: chat.images,
            imageLoader: chat.imageLoader,
            commands: chat.commands,
            onCommandMenu: (open) => chat.commandMenuOpen = open,
            followAtOnce: chat.followAtOnce,
            onFollowAtOnce: chat.setFollowAtOnce,
            framed: framed,
            onClose: !framed && placement == ChatPlacement.fullScreen
                ? chat.collapse
                : null,
            closeTooltip: withShortcut('Close Moneypenny', ChatShortcut.toggle),
            actions: framed ? const [] : _actions(),
            menuEntries: framed
                ? const []
                : chatHostEntries(chat, placement, inWindow),
            message: chat.message,
            composerFocus: chat.composer,
            label: chat.label,
            textWidth: placement == ChatPlacement.centre
                ? chat.settings.textWidth
                : null,
            peopleButton: chat.talk?.token == null || !chat.mayList
                ? null
                : ChatPeopleButton(chat: chat, compact: !framed),
            ownAgents: chat.ownAgents,
            attached: _attached(),
            talkingTo: switch (chat.talking) {
              _ when chat.listing => (
                title: 'Chats',
                avatar: const Icon(Icons.forum_outlined, size: 24),
              ),
              final run? when chat.talk?.token != null => (
                title: run.label,
                avatar: ChatAvatar(label: run.agent ?? 'Agent', size: 40),
              ),
              _ => null,
            },
          ),
        ),
      ),
    );
    final body = switch (placement) {
      ChatPlacement.centre when !framed => Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 12, 16, 0),
            child: ActionChip(
              avatar: const Icon(Icons.arrow_back, size: 18),
              label: Text('Back to ${pageLabel ?? 'the page'}'),
              tooltip: withShortcut('Back to the side', ChatShortcut.expand),
              onPressed: chat.dock,
            ),
          ),
          Expanded(child: panel),
        ],
      ),
      _ => panel,
    };
    final noticed = ListenableBuilder(
      listenable: chat,
      builder: (context, _) => chat.windowNotice == null
          ? body
          : Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                _WindowNotice(chat: chat),
                Expanded(child: body),
              ],
            ),
    );
    return _FocusWhenConnected(
      chat: chat,
      child: placement.modal ? FocusScope(child: noticed) : noticed,
    );
  }

  /// The Run's view while the chat talks to one, else null.
  Widget? _attached() {
    if (chat.listing) return ChatPeople(chat: chat);
    final run = chat.talking;
    final source = chat.talk;
    final token = source?.token;
    if (run == null || source == null || token == null) return null;
    return AttachView(
      // Another Run attaches afresh.
      key: ValueKey(run.id),
      token: token,
      target: run.target,
      connect: source.connect,
      canInterrupt: run.canInterrupt,
      agent: run.agent,
      me: source.me,
      name: run.label,
      conversation: source.conversation(run),
      retryDelay: chat.settings.retryDelay,
      retryMaxDelay: chat.settings.retryMaxDelay,
      onSeen: (at) => chat.markRead(run, at),
      onOpen: (link) => chat.onLink?.call(link),
      textWidth: placement == ChatPlacement.centre
          ? chat.settings.textWidth
          : null,
    );
  }

  /// Her own bar's buttons, where the frame draws none (her window, her floating chat).
  List<Widget> _actions() {
    ToolButton button(String tooltip, IconData icon, VoidCallback onPressed) =>
        ToolButton(icon: icon, tooltip: tooltip, onPressed: onPressed);
    return [
      if (inWindow)
        button(
          withShortcut('Bring back', ChatShortcut.popOut),
          Icons.input,
          onBringBack ?? chat.togglePopOut,
        )
      else ...[
        if (placement == ChatPlacement.centre)
          button(
            withShortcut('Back to the side', ChatShortcut.expand),
            Icons.close_fullscreen,
            chat.toggleExpanded,
          )
        else if (placement != ChatPlacement.fullScreen)
          button(
            withShortcut('Expand', ChatShortcut.expand),
            Icons.open_in_full,
            chat.toggleExpanded,
          ),
        if (chat.canPopOut)
          button(
            withShortcut('Pop out', ChatShortcut.popOut),
            Icons.open_in_new,
            chat.togglePopOut,
          ),
      ],
      if (placement != ChatPlacement.fullScreen)
        button(
          withShortcut('Hide Moneypenny', ChatShortcut.toggle),
          Icons.close,
          onHide ?? chat.collapse,
        ),
    ];
  }
}

/// Where she sits, at the top of the panel's menu: dock on the other side, float or come back
/// beside the page.
List<PanelMenuEntry> chatHostEntries(
  MoneypennyChat chat,
  ChatPlacement placement,
  bool inWindow,
) {
  if (inWindow ||
      placement == ChatPlacement.fullScreen ||
      placement == ChatPlacement.hidden) {
    return const [];
  }
  final left = chat.side == ChatSide.left;
  return [
    if (placement == ChatPlacement.side)
      PanelMenuEntry(
        label: left ? 'Dock on the right' : 'Dock on the left',
        icon: left ? Icons.align_horizontal_right : Icons.align_horizontal_left,
        onTap: () => chat.dock(to: left ? ChatSide.right : ChatSide.left),
      ),
    if (placement == ChatPlacement.floating)
      PanelMenuEntry(
        label: 'Back beside the page',
        icon: Icons.dock,
        onTap: chat.dock,
      )
    else
      PanelMenuEntry(
        label: 'Float over the page',
        icon: Icons.filter_none,
        onTap: chat.toggleFloating,
      ),
  ];
}

/// The entries of the menu in the bar the frame draws over her panel (`ShellPanel.menu`):
/// where she sits, her own window, and what the conversation can do. Read at the press, from
/// the conversation as it is then; [context] is where the pages she opens are pushed from.
List<ShellMenuItem> chatFrameMenu(MoneypennyChat chat, BuildContext? context) {
  context ??= chat.windowContext;
  if (context == null || !context.mounted) return const [];
  final width = MediaQuery.sizeOf(context).width;
  final placement = chatPlacement(chat.layout, width);
  return assistantMenu(
    context,
    controller: chat.controller,
    saveText: exporting.saveText,
    host: [
      for (final entry in chatHostEntries(chat, placement, false))
        ShellMenuItem(
          label: entry.label,
          icon: entry.icon,
          onPressed: entry.onTap,
        ),
      if (chat.canPopOut)
        ShellMenuItem(
          label: 'Pop out',
          icon: Icons.open_in_new,
          keys: ChatShortcut.popOut.label,
          onPressed: chat.togglePopOut,
        ),
    ],
    talking: chat.listing || (chat.talking != null && chat.talk?.token != null),
    transcripts: chat.transcripts,
    onMemory: chat.onMemory == null
        ? null
        : () => chat.onMemory?.call(context!),
    onOwnAgent: chat.onOwnAgent == null
        ? null
        : () => chat.onOwnAgent?.call(context!),
    pageActions: chat.pageActions,
    followAtOnce: chat.followAtOnce,
    onFollowAtOnce: chat.setFollowAtOnce,
  );
}

/// Says why her window did not open, on the warning note the rest of the app uses.
class _WindowNotice extends StatelessWidget {
  const _WindowNotice({required this.chat});

  final MoneypennyChat chat;

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    return Semantics(
      liveRegion: true,
      child: Material(
        color: Color.alphaBlend(
          tokens.warning.withValues(alpha: 0.14),
          tokens.raised,
        ),
        child: Padding(
          padding: const EdgeInsets.fromLTRB(16, 4, 4, 4),
          child: Row(
            children: [
              Icon(Icons.warning_amber, color: tokens.warning, size: 20),
              const SizedBox(width: 8),
              Expanded(
                child: Text(
                  chat.windowNotice ?? '',
                  style: TextStyle(color: tokens.text),
                ),
              ),
              // Asked inside this click, which is what lets a browser open the window.
              if (chat.windowTryAgain case final tryAgain?)
                TextButton(
                  key: const ValueKey('chat-window-try-again'),
                  onPressed: chat.togglePopOut,
                  child: Text(tryAgain),
                ),
              IconButton(
                tooltip: 'Dismiss',
                onPressed: chat.dismissWindowNotice,
                icon: const Icon(Icons.close),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// Focuses the composer once the conversation connects, when a shortcut or button asked
/// for it before then (the composer is disabled until it connects).
class _FocusWhenConnected extends StatefulWidget {
  const _FocusWhenConnected({required this.chat, required this.child});

  final MoneypennyChat chat;
  final Widget child;

  @override
  State<_FocusWhenConnected> createState() => _FocusWhenConnectedState();
}

class _FocusWhenConnectedState extends State<_FocusWhenConnected> {
  @override
  void initState() {
    super.initState();
    widget.chat.controller.addListener(_connected);
    unawaited(widget.chat.readPeople());
  }

  @override
  void didUpdateWidget(_FocusWhenConnected old) {
    super.didUpdateWidget(old);
    if (old.chat != widget.chat) {
      old.chat.controller.removeListener(_connected);
      widget.chat.controller.addListener(_connected);
    }
  }

  @override
  void dispose() {
    widget.chat.controller.removeListener(_connected);
    super.dispose();
  }

  void _connected() {
    if (!widget.chat.controller.connected) return;
    WidgetsBinding.instance.addPostFrameCallback(
      (_) => mounted ? widget.chat.takePendingFocus() : null,
    );
  }

  @override
  Widget build(BuildContext context) => widget.child;
}

/// Where she is in her own window: says so, with Bring back.
class ChatAwayNote extends StatelessWidget {
  const ChatAwayNote({required this.chat, super.key});

  final MoneypennyChat chat;

  @override
  Widget build(BuildContext context) => Semantics(
    container: true,
    role: SemanticsRole.complementary,
    label: 'Moneypenny',
    child: Card(
      child: Padding(
        padding: const EdgeInsets.fromLTRB(16, 10, 8, 10),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          spacing: 12,
          children: [
            const ExcludeSemantics(child: MoneypennyAvatar()),
            const Text('Moneypenny is in her own window'),
            TextButton(
              onPressed: chat.togglePopOut,
              child: Tooltip(
                message: withShortcut('Bring back', ChatShortcut.popOut),
                child: const Text('Bring back'),
              ),
            ),
          ],
        ),
      ),
    ),
  );
}

/// The top bar's Moneypenny button: opens the chat where it was last open, shows her own
/// window, or hides the chat; a dot says she answered or proposed something while hidden.
class MoneypennyButton extends StatelessWidget {
  const MoneypennyButton({required this.chat, super.key});

  final MoneypennyChat chat;

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: chat,
    builder: (context, _) {
      final (String tooltip, VoidCallback onPressed) = switch (chat.layout) {
        ChatLayout.collapsed => ('Ask Moneypenny', chat.openFromBar),
        ChatLayout.popped => ('Go to Moneypenny\'s window', chat.focusComposer),
        _ => ('Hide Moneypenny', chat.collapse),
      };
      return Semantics(
        value: chat.unseen
            ? 'She has something new'
            : chat.news
            ? 'A charge has something new'
            : null,
        child: IconButton(
          tooltip: withShortcut(tooltip, ChatShortcut.toggle),
          isSelected: chat.layout != ChatLayout.collapsed,
          onPressed: onPressed,
          icon: Badge(
            isLabelVisible: chat.layout == ChatLayout.collapsed && chat.news,
            smallSize: 9,
            child: const OoIcon(OoIconName.moneypenny),
          ),
        ),
      );
    },
  );
}
