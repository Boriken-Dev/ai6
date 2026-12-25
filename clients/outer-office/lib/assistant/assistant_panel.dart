import 'dart:async';
import 'dart:convert';

import 'package:coqui_acp_chat/coqui_acp_chat.dart' show AgentCommandInfo;
import 'package:coqui_acp_chat_ui/coqui_acp_chat_ui.dart'
    show
        ChatEntryData,
        ChatLookOf,
        ChatRenderers,
        ChatTranscript,
        ChatTranscriptState,
        Composer,
        DiffView,
        MessageBox,
        patchLines;
import 'package:caney/window_files.dart'
    show
        FileDropArea,
        FilePasteArea,
        PickCancelled,
        PickRefused,
        PickedFiles,
        WindowFile,
        clipboardFiles,
        pickFiles;
import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../held/held_briefs_page.dart' show revealInvisible;
import '../routes/oo_route.dart';
import '../shell/oo_markdown.dart';
import '../settings/oo_config.dart' show ControlSettings;
import '../shell/oo_notices.dart';
import '../shell/oo_shell.dart' show OoPage;
import '../settings/settings_status.dart';
import '../theme/oo_theme.dart';
import 'assistant_controller.dart';
import 'browser_paste.dart';
import 'chat_commands.dart';
import 'assistant_view.dart';
import 'chat_entries.dart';
import 'chat_look.dart';
import 'chat_parts.dart';
import 'entry_kind.dart';
import 'images.dart';
import 'export.dart' as exporting;
import 'mission_draft.dart';
import 'pages.dart';
import 'transcripts.dart';
import 'navigation_card.dart';
import 'own_agent_chat.dart';
import 'turns.dart' show SourcesChecked;

/// The chat with Moneypenny: her answers, the tools she used, her views and the changes she
/// proposes, with Confirm and Cancel, and Stop while she answers. Each message carries
/// [route], the app page the person is on, so "this Mission" means something to her. Its menu
/// opens her memory of the person ([onMemory]), with [pageActions] her pages, and exports the
/// conversation. Enter sends; Shift+Enter starts a new line.
/// One entry the host puts at the top of the panel's ⋮ menu.
class PanelMenuEntry {
  const PanelMenuEntry({
    required this.label,
    required this.icon,
    required this.onTap,
    this.shortcut,
  });

  final String label;
  final IconData icon;
  final VoidCallback onTap;

  /// The chord that does the same, shown beside the label.
  final String? shortcut;
}

class AssistantPanel extends StatefulWidget {
  const AssistantPanel({
    required this.controller,
    this.route,
    this.scopeBar,
    this.onOpen,
    this.onMemory,
    this.onOwnAgent,
    this.followAtOnce = false,
    this.onFollowAtOnce,
    this.onClose,
    this.closeTooltip = 'Close Moneypenny',
    this.actions = const [],
    this.menuEntries = const [],
    this.message,
    this.composerFocus,
    this.textWidth,
    this.label,
    this.proposalWait = ControlSettings.defaultConfirming,
    this.pageActions,
    this.missions,
    this.transcripts,
    this.saveText = exporting.saveText,
    this.images,
    this.takesImages = false,
    this.pick = pickFiles,
    this.paste = clipboardFiles,
    this.inBrowser = kIsWeb,
    this.imageLoader,
    this.commands,
    this.onCommandMenu,
    this.talkPicker,
    this.attached,
    this.talkingTo,
    this.ownAgents,
    super.key,
  });

  final AssistantController controller;
  final OoRoute? route;

  /// Whether the panel is in a web page, where the browser pastes.
  final bool inBrowser;

  /// What the next message is about, above the composer: the scope and its controls.
  final Widget? scopeBar;

  /// Opens an app page a view, a link or a navigation card points to
  /// (`app:/missions?operation_id=G`).
  final void Function(String link)? onOpen;

  /// Opens the Memory page; without it the menu does not offer it.
  final VoidCallback? onMemory;

  /// Opens the Your agents page; without it the menu does not offer it.
  final VoidCallback? onOwnAgent;

  /// Whether pages she offers open without a click, and where the menu changes that;
  /// without [onFollowAtOnce] the menu does not offer it.
  final bool followAtOnce;
  final ValueChanged<bool>? onFollowAtOnce;

  /// Closes the chat where it fills the screen (a phone); without it there is no button.
  final VoidCallback? onClose;
  final String closeTooltip;

  /// Header buttons after the menu, such as Expand and Pop out.
  final List<Widget> actions;

  /// What the host adds at the top of the ⋮ menu (where she sits); the menu is shown with only
  /// these when she runs as somebody's own agent.
  final List<PanelMenuEntry> menuEntries;

  /// The composer's text and focus when they outlive the panel; else the panel's own.
  final TextEditingController? message;
  final FocusNode? composerFocus;

  /// Where set, messages and the composer keep to a centred column this wide, and views
  /// (tables, charts) take the full width.
  final double? textWidth;

  /// A line under the header saying what this conversation is, such as a sample.
  final String? label;

  /// How long a proposal may stay applying before its card says the outcome is unknown
  /// (`ai6.cfg`'s `[oo.controls] confirming`).
  final Duration proposalWait;

  /// What the cards of pages she published ask of Universal Exports; without it a page card
  /// shows her title only.
  final PageActions? pageActions;

  /// What a Mission draft card reads of the board; without it a Mission proposal is the plain
  /// card.
  final MissionDraftReads? missions;

  /// Reads the conversation's log and contexts; without it the menu does not offer them.
  final TranscriptReads? transcripts;

  /// Where an export goes: a download in a browser, the Downloads folder on a desktop.
  final exporting.SaveText saveText;

  /// The pictures added to the message being written, kept with the draft by whoever holds it,
  /// so the page and the chat's window show the same ones; without it the panel keeps its own.
  final ComposerImages? images;

  /// Whether the composer takes pictures, pasted, dropped (in a browser) or picked; off in a
  /// demo, which sends nothing.
  final bool takesImages;

  /// Asks for the files to pick, from the window the click was in.
  final FilePicker pick;

  /// Reads the files and picture a paste would give, from the window the click was in.
  final ClipboardReader paste;

  /// Reads the images of the conversation, the person's and hers; without it they show as
  /// their names.
  final ImageLoader? imageLoader;

  /// Where the `/` menu reads its commands; without it the composer offers none.
  final ChatCommands? commands;

  /// Told whether the `/` menu is open, so Escape closes it before it leaves the chat.
  final ValueChanged<bool>? onCommandMenu;

  /// The "Talking to" picker under the header; without it the chat is only with Moneypenny.
  final Widget? talkPicker;

  /// A Run's view that takes the conversation's place while the person talks to it. Her
  /// conversation stays mounted under it, so her draft, scroll and scope are as they were.
  final Widget? attached;

  /// Names who the header is about while [attached] is shown, in place of Moneypenny. Her
  /// New conversation and menu are hidden then, as they act on her conversation.
  final ({String title, Widget avatar})? talkingTo;

  /// The person's own-agent links, for choosing where a conversation runs and for the labels
  /// of those that run on one; without it the chat is Pool only.
  final OwnAgentLinks? ownAgents;

  @override
  State<AssistantPanel> createState() => _AssistantPanelState();
}

class _AssistantPanelState extends State<AssistantPanel> {
  TextEditingController? _ownMessage;

  TextEditingController get _message =>
      widget.message ?? (_ownMessage ??= TextEditingController());

  ComposerImages? _ownImages;

  /// What the person is told of the files they gave that were not taken (a file that is no
  /// picture, a chooser a browser would not open), shown above the composer until they add
  /// more, dismiss it or send.
  String? _notice;

  /// The pictures added to the message being written.
  ComposerImages get _pictures =>
      widget.images ?? (_ownImages ??= ComposerImages());

  /// The commands last read, and whether a read is under way.
  List<ChatCommand>? _commands;
  bool _loadingCommands = false;

  /// Whether the composer's `/` list is showing: Enter, Tab and Escape are its then.
  bool _menuOpen = false;

  final _transcript = GlobalKey<ChatTranscriptState>();

  @override
  void initState() {
    super.initState();
    widget.controller.addListener(_showReveal);
    widget.controller.addListener(_takeRefusedBack);
    widget.controller.open();
    unawaited(widget.ownAgents?.refresh());
    _message.addListener(_edited);
    // The field's own node hears a key before the text field's shortcuts do, so the arrow
    // keys and Escape move the menu instead of the caret.
    _composer = widget.composerFocus ?? (_ownComposer = FocusNode());
    _composer.onKeyEvent = _composerKey;
  }

  late FocusNode _composer;
  FocusNode? _ownComposer;

  /// What the panel is drawn in, right under its [FilePasteArea], whose own node is its parent.
  final _chat = FocusNode(
    debugLabel: 'chat',
    canRequestFocus: false,
    skipTraversal: true,
  );

  /// Reads the links again while the agent is gone, so the composer comes back with it.
  Timer? _lostPoll;

  void _watchLost(bool lost) {
    if (lost && _lostPoll == null) {
      _lostPoll = Timer.periodic(
        const Duration(seconds: 5),
        (_) => unawaited(widget.ownAgents?.refresh()),
      );
    } else if (!lost && _lostPoll != null) {
      _lostPoll?.cancel();
      _lostPoll = null;
    }
  }

  void _edited() {
    // Pasted, or typed: told whether the name is hers when it is sent.
    if (_commands == null && _message.text.startsWith('/')) {
      unawaited(_loadCommands());
    }
  }

  Future<void> _loadCommands() async {
    final source = widget.commands;
    if (source == null || _loadingCommands) return;
    _loadingCommands = true;
    try {
      final loaded = await source.load(
        conversation: widget.controller.conversationId,
      );
      if (mounted) setState(() => _commands = loaded);
    } on Object {
      // No list: the composer sends what is typed, as it always did.
    } finally {
      _loadingCommands = false;
    }
  }

  void _menuShown(bool open) {
    _menuOpen = open;
    widget.onCommandMenu?.call(open);
  }

  @override
  void dispose() {
    _message.removeListener(_edited);
    // The panel of another window that took the composer over has its own handler on it by now.
    if (_composer.onKeyEvent == _composerKey) _composer.onKeyEvent = null;
    _ownComposer?.dispose();
    _chat.dispose();
    widget.controller.removeListener(_showReveal);
    widget.controller.removeListener(_takeRefusedBack);
    _lostPoll?.cancel();
    _ownMessage?.dispose();
    _ownImages?.dispose();
    super.dispose();
  }

  /// Adds the pictures among [files], by their first bytes, and names the files that are none.
  Future<void> _add(List<WindowFile> files) async {
    final found = await imagesAmong(files);
    _pictures.addAll(found.images);
    if (mounted) setState(() => _notice = refusedImagesNotice(found.refused));
  }

  /// Adds the pictures the clipboard holds, read in the click that asked for them: a browser lets
  /// the click's window read its clipboard and no other, so nothing is awaited before it.
  Future<void> _paste() async {
    final held = widget.paste(context, alsoWithText: true);
    final files = await held;
    if (!mounted) return;
    if (files.isEmpty) {
      setState(() => _notice = 'The clipboard holds no picture to add.');
      return;
    }
    await _add(files);
  }

  /// Asks for picture files in the window the click was in.
  Future<void> _pick() async {
    final asked = widget.pick(context, accept: imageAccept);
    switch (await asked) {
      case PickedFiles(:final files):
        await _add(files);
      case PickRefused():
        if (mounted) {
          setState(
            () => _notice = 'The browser did not open the file chooser: press Add an image again.',
          );
        }
      case PickCancelled():
    }
  }

  /// Saves the conversation the app holds as Markdown and says where it went.
  Future<void> _export() async {
    final controller = widget.controller;
    final notices = OoNotice.of(context);
    final text = exporting.conversationMarkdown(
      conversationId: controller.conversationId,
      entries: controller.entries,
      exportedAt: DateTime.now(),
    );
    try {
      final where = await widget.saveText(
        context,
        exporting.exportFileName(controller.conversationId),
        text,
      );
      notices.show(
        where == null ? 'Conversation exported.' : 'Saved to $where',
      );
    } on Object catch (error) {
      notices.error('The conversation was not exported: $error');
    }
  }

  /// Puts a message Universal Exports refused back where it was written: its words, before what
  /// was typed since, and its pictures.
  void _takeRefusedBack() {
    if (!widget.controller.hasReturned) return;
    final back = widget.controller.takeReturned();
    if (back == null) return;
    final typed = _message.text;
    _message.text = typed.trim().isEmpty ? back.text : '${back.text}\n$typed';
    _pictures.addAll(back.images);
  }

  /// Shows a password the person just confirmed resetting, once, outside the conversation.
  void _showReveal() {
    if (!widget.controller.hasReveal) return;
    final secret = widget.controller.takeReveal();
    if (secret == null) return;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      showDialog<void>(
        context: context,
        barrierDismissible: false,
        builder: (context) => AlertDialog(
          title: const Text('New password'),
          content: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              const Text(
                'Shown once, only to you. Copy it now; it is not kept anywhere.',
              ),
              const SizedBox(height: 12),
              SelectableText(secret),
            ],
          ),
          actions: [
            TextButton(
              onPressed: () => Clipboard.setData(ClipboardData(text: secret)),
              child: const Text('Copy'),
            ),
            FilledButton(
              onPressed: () => Navigator.pop(context),
              child: const Text('Done'),
            ),
          ],
        ),
      );
    });
  }

  void _send() {
    final text = _message.text;
    final agents = widget.ownAgents;
    if (text.trim().isEmpty ||
        widget.controller.busy ||
        !widget.controller.connected ||
        (agents != null && widget.controller.linkLost)) {
      return;
    }
    // A name her menu does not list goes as plain text, which the notice says.
    final typed = typedCommand(text);
    final known = _commands;
    final unknown =
        widget.commands != null &&
        typed != null &&
        known != null &&
        !known.any((command) => command.name == typed);
    widget.controller.say(
      text,
      route: widget.route,
      images: _pictures.images,
      notice: unknown
          ? '/$typed is not one of her commands, so she got it as text and did '
                'not run it.'
          : null,
    );
    _message.clear();
    _pictures.clear();
    _notice = null;
    _transcript.currentState?.jumpToLatest();
  }

  /// Enter sends; with Shift it is left to the field, which starts a new line. While the `/`
  /// list shows, Enter is its.
  KeyEventResult _composerKey(FocusNode _, KeyEvent event) {
    if (isBrowserPaste(event, web: widget.inBrowser)) {
      return KeyEventResult.skipRemainingHandlers;
    }
    if (_takenAsPictures(event)) return KeyEventResult.handled;
    if (_menuOpen ||
        event is! KeyDownEvent ||
        (event.logicalKey != LogicalKeyboardKey.enter &&
            event.logicalKey != LogicalKeyboardKey.numpadEnter) ||
        HardwareKeyboard.instance.isShiftPressed) {
      return KeyEventResult.ignored;
    }
    _send();
    return KeyEventResult.handled;
  }

  /// Whether the [FilePasteArea] takes the key [event] for the pictures of the clipboard. It is
  /// asked first: the [Composer] between it and the field takes Ctrl+V for its text alone.
  bool _takenAsPictures(KeyEvent event) {
    final area = _chat.parent;
    return widget.takesImages &&
        area != null &&
        area.onKeyEvent?.call(area, event) == KeyEventResult.handled;
  }

  /// [child] kept to [AssistantPanel.textWidth], centred, where one is set.
  Widget _column(Widget child) => chatColumn(widget.textWidth, child);

  ChatRenderers? _renderers;
  Object? _renderersRead;

  /// The renderers of the transcript, the same object while what [_draw] reads beside the entry
  /// is the same, so that the transcript draws again only the entries that changed.
  ///
  /// Beside the entry, [_draw] reads the panel's own settings (`onOpen`, `imageLoader`,
  /// `missions`, `pageActions`, `proposalWait`), the controller it answers through, whether the
  /// conversation runs on the person's own agent and the bounds a view is held to. When one of
  /// them is another value everything is drawn again, once. What it reads of the theme reaches a
  /// drawn entry through the widgets, which read it themselves.
  ChatRenderers _renderersNow() {
    final controller = widget.controller;
    final read = (
      controller,
      widget.onOpen,
      widget.imageLoader,
      widget.missions,
      widget.pageActions,
      widget.proposalWait,
      controller.runner.isOwnAgent,
      controller.viewLimits,
    );
    if (_renderers == null || _renderersRead != read) {
      _renderersRead = read;
      _renderers = ChatRenderers(entry: [_draw], wide: isWideEntry);
    }
    return _renderers!;
  }

  /// Outer Office's own kinds of entry, drawn for the shared transcript; null leaves an entry to
  /// the package (the person's words, a plain notice).
  Widget? _draw(BuildContext context, ChatEntryData data) {
    if (data is OoSources) return SourcesChecked(item: data.item);
    if (data is! OoEntry) return null;
    final entry = data.entry;
    final controller = widget.controller;
    final look = context.chatLook;
    return switch (entry.role) {
      'person' => switch (_imagesOf(entry)) {
        final images when images.isEmpty => null,
        final images => MessageBox(
          color: look.user,
          copy: data.text,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.end,
            mainAxisSize: MainAxisSize.min,
            spacing: 8,
            children: [
              Wrap(
                spacing: 8,
                runSpacing: 8,
                children: [
                  for (final (index, sha256) in images.indexed)
                    switch (widget.imageLoader) {
                      final loader? => StoredImage(
                        sha256: sha256,
                        loader: loader,
                        label: 'Your image ${index + 1}',
                      ),
                      null => Chip(
                        avatar: const Icon(Icons.image_outlined, size: 16),
                        label: Text('Image ${index + 1}'),
                      ),
                    },
                ],
              ),
              Text(data.text),
            ],
          ),
        ),
      },
      'moneypenny' => Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: 8,
        children: [
          const MoneypennyAvatar(),
          Expanded(
            child: MessageBox(
              color: look.agent,
              copy: entry.text,
              child: OoMarkdown(
                entry.text,
                onOpen: widget.onOpen,
                webLinks: false,
                selectable: false,
              ),
            ),
          ),
        ],
      ),
      'proposal'
          when widget.missions != null &&
              entry.data?['tool'] == 'propose_mission' =>
        ProposedByOwnAgent(
          show: controller.runner.isOwnAgent,
          child: MissionDraftCard(
            proposal: entry.data ?? const {},
            reads: widget.missions!,
            onConfirm: controller.confirm,
            onCancel: controller.cancel,
            onRevise: (id, text) {
              controller.cancel(id);
              controller.say(text);
            },
            onOpen: widget.onOpen,
          ),
        ),
      'proposal' => ProposalCard(
        proposal: entry.data ?? const {},
        onConfirm: controller.confirm,
        onCancel: controller.cancel,
        onOpen: widget.onOpen,
        confirmingAfter: widget.proposalWait,
        fromOwnAgent: controller.runner.isOwnAgent,
      ),
      'permission' => PermissionRequestCard(
        entry: entry,
        onAnswer: controller.answerPermission,
      ),
      'navigation' => NavigationCard(data: entry.data, onOpen: widget.onOpen),
      'page' when widget.pageActions != null => PageCard(
        data: entry.data,
        actions: widget.pageActions!,
        viewLimits: controller.viewLimits,
      ),
      'page' => Text(data.text),
      'view' => AssistantViewCard(
        json: entry.data?['view'],
        marked: holdsMarks(entry.data),
        limits: controller.viewLimits,
        onOpen: widget.onOpen,
        onSubmit: entry.id == null
            ? null
            : (values) => controller.submit(entry.id!, values),
      ),
      'notice' => switch (entry.data?['diff']) {
        final String diff when diff.isNotEmpty => Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          spacing: 6,
          children: [
            MessageBox(
              color: look.notice,
              child: Text(
                data.text,
                style: TextStyle(
                  color: look.muted,
                  fontSize: look.bodySize - 2,
                ),
              ),
            ),
            DiffView(lines: patchLines(revealInvisible(diff))),
          ],
        ),
        _ => null,
      },
      _ => Text(data.text, style: TextStyle(color: look.danger)),
    };
  }

  @override
  Widget build(BuildContext context) => AnimatedBuilder(
    animation: Listenable.merge([
      widget.controller,
      ?widget.ownAgents,
      _pictures,
    ]),
    builder: (context, _) {
      final controller = widget.controller;
      final theme = Theme.of(context);
      final agents = widget.ownAgents;
      final onAgent = controller.runner.isOwnAgent;
      final lost = agents != null && controller.linkLost;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) _watchLost(lost);
      });
      final panel = Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          LayoutBuilder(
            // Her name comes first: a panel too narrow for all of it puts New conversation in
            // the menu, then leaves the portrait out.
            builder: (context, constraints) {
              final (:portrait, :startOver) = panelHeaderFits(
                constraints.maxWidth,
                actions: widget.actions.length,
                back: widget.onClose != null,
              );
              return Padding(
                padding: const EdgeInsets.fromLTRB(12, 8, 4, 8),
                child: Row(
                  children: [
                    if (widget.onClose != null)
                      IconButton(
                        tooltip: widget.closeTooltip,
                        onPressed: widget.onClose,
                        icon: const Icon(Icons.arrow_back),
                      )
                    else if (portrait)
                      // The title names her; the portrait beside it is decoration.
                      ExcludeSemantics(
                        child:
                            widget.talkingTo?.avatar ??
                            const MoneypennyAvatar(size: 40),
                      ),
                    const SizedBox(width: 12),
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            widget.talkingTo?.title ?? 'Moneypenny',
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: theme.textTheme.titleMedium?.copyWith(
                              fontFamily: ooDisplayFamily,
                              fontWeight: FontWeight.w700,
                              letterSpacing: 1.4,
                              color: OoTokens.of(context).accent,
                            ),
                          ),
                          if (widget.talkingTo == null)
                            Text(
                              controller.reconnecting
                                  ? 'Reconnecting…'
                                  : controller.connecting
                                  ? 'Connecting…'
                                  : !controller.connected
                                  ? 'Not connected'
                                  : controller.stopping
                                  ? 'Stopping…'
                                  : controller.busy
                                  ? 'Answering…'
                                  : 'Ask about AI6, or ask her to propose a change.',
                              maxLines: 2,
                              overflow: TextOverflow.ellipsis,
                              style: theme.textTheme.bodySmall,
                            ),
                        ],
                      ),
                    ),
                    if (widget.talkingTo == null && startOver)
                      IconButton(
                        tooltip: 'New conversation',
                        visualDensity: VisualDensity.compact,
                        onPressed: controller.connected
                            ? controller.startOver
                            : null,
                        icon: const Icon(Icons.add_comment_outlined),
                      ),
                    if (widget.talkingTo == null ||
                        widget.menuEntries.isNotEmpty)
                      PopupMenuButton<void>(
                        tooltip: 'Moneypenny menu',
                        padding: const EdgeInsets.all(4),
                        iconSize: 20,
                        style: const ButtonStyle(
                          visualDensity: VisualDensity.compact,
                          minimumSize: WidgetStatePropertyAll(Size(32, 32)),
                          tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                        ),
                        itemBuilder: (menuContext) => [
                          for (final entry in widget.menuEntries)
                            PopupMenuItem<void>(
                              onTap: entry.onTap,
                              child: ListTile(
                                leading: Icon(entry.icon),
                                title: Text(entry.label),
                                trailing: entry.shortcut == null
                                    ? null
                                    : Text(
                                        entry.shortcut!,
                                        style: theme.textTheme.bodySmall,
                                      ),
                              ),
                            ),
                          if (widget.talkingTo == null) ...[
                            if (widget.menuEntries.isNotEmpty)
                              const PopupMenuDivider(),
                            if (!startOver)
                              PopupMenuItem<void>(
                                enabled: controller.connected,
                                onTap: controller.startOver,
                                child: const ListTile(
                                  leading: Icon(Icons.add_comment_outlined),
                                  title: Text('New conversation'),
                                ),
                              ),
                            PopupMenuItem(
                              enabled: controller.entries.isNotEmpty,
                              onTap: () => unawaited(_export()),
                              child: const ListTile(
                                leading: Icon(Icons.download_outlined),
                                title: Text('Export conversation'),
                              ),
                            ),
                            if ((widget.transcripts, controller.conversationId)
                                case (final reads?, final conversation?))
                              PopupMenuItem(
                                onTap: () => unawaited(
                                  Navigator.of(context).push(
                                    MaterialPageRoute<void>(
                                      builder: (_) => ConversationLogPage(
                                        reads: reads,
                                        conversation: conversation,
                                      ),
                                    ),
                                  ),
                                ),
                                child: const ListTile(
                                  leading: Icon(Icons.receipt_long_outlined),
                                  title: Text('Conversation log'),
                                ),
                              ),
                            if (widget.transcripts case final reads?)
                              PopupMenuItem(
                                onTap: () => unawaited(
                                  Navigator.of(context).push(
                                    MaterialPageRoute<void>(
                                      builder: (_) =>
                                          ConversationsPage(reads: reads),
                                    ),
                                  ),
                                ),
                                child: const ListTile(
                                  leading: Icon(Icons.forum_outlined),
                                  title: Text('Logged conversations'),
                                ),
                              ),
                            if (widget.onMemory case final onMemory?)
                              PopupMenuItem(
                                onTap: onMemory,
                                child: const ListTile(
                                  leading: Icon(Icons.psychology_outlined),
                                  title: Text('Her memory of you'),
                                ),
                              ),
                            if (widget.pageActions case final actions?)
                              PopupMenuItem(
                                onTap: () => unawaited(
                                  Navigator.of(context).push(
                                    MaterialPageRoute<void>(
                                      builder: (_) =>
                                          HerPagesPage(actions: actions),
                                    ),
                                  ),
                                ),
                                child: const ListTile(
                                  leading: Icon(Icons.web_outlined),
                                  title: Text('Her pages'),
                                ),
                              ),
                            if (widget.onOwnAgent case final onOwnAgent?)
                              PopupMenuItem<void>(
                                onTap: onOwnAgent,
                                child: const ListTile(
                                  leading: Icon(Icons.hub_outlined),
                                  title: Text('Your agents'),
                                ),
                              ),
                            if (widget.onFollowAtOnce case final onFollow?)
                              CheckedPopupMenuItem(
                                checked: widget.followAtOnce,
                                onTap: () => onFollow(!widget.followAtOnce),
                                child: const Text(
                                  "Open Moneypenny's links at once",
                                ),
                              ),
                          ],
                        ],
                      ),
                    ...widget.actions,
                  ],
                ),
              );
            },
          ),
          const Divider(height: 1),
          if (widget.label case final label?)
            Material(
              color: OoTokens.of(context).selectedFill,
              child: Padding(
                padding: const EdgeInsets.symmetric(
                  horizontal: 12,
                  vertical: 6,
                ),
                child: Row(
                  spacing: 8,
                  children: [
                    Icon(
                      Icons.science_outlined,
                      size: 16,
                      color: OoTokens.of(context).accent,
                    ),
                    Expanded(
                      child: Text(label, style: theme.textTheme.labelMedium),
                    ),
                  ],
                ),
              ),
            ),
          ?widget.talkPicker,
          Expanded(
            child: Stack(
              fit: StackFit.expand,
              children: [
                Offstage(
                  offstage: widget.attached != null,
                  child: ExcludeFocus(
                    excluding: widget.attached != null,
                    child: TickerMode(
                      enabled: widget.attached == null,
                      child: OoChatTheme(
                        look: ooChatLook(
                          OoTokens.of(context),
                          width: widget.textWidth,
                          centred: widget.textWidth != null,
                        ),
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.stretch,
                          children: [
                            Expanded(
                              child: ChatTranscript(
                                key: _transcript,
                                entries: ooChatEntries(
                                  controller.entries,
                                  busy: controller.busy,
                                  earlier: controller.earlier,
                                ),
                                working: controller.busy,
                                agentName: 'Moneypenny',
                                narrow: true,
                                renderers: _renderersNow(),
                              ),
                            ),
                            if (controller.connected &&
                                !controller.busy &&
                                controller.entries.isEmpty)
                              _column(
                                Padding(
                                  padding: const EdgeInsets.fromLTRB(
                                    12,
                                    4,
                                    12,
                                    0,
                                  ),
                                  child: Wrap(
                                    spacing: 8,
                                    runSpacing: 8,
                                    children: [
                                      for (final prompt in moneypennyPrompts)
                                        ActionChip(
                                          label: Text(prompt),
                                          onPressed: () => widget.controller
                                              .say(prompt, route: widget.route),
                                        ),
                                    ],
                                  ),
                                ),
                              ),
                            if (controller.costLabel.isNotEmpty)
                              Padding(
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 12,
                                ),
                                child: Text(
                                  controller.costLabel,
                                  style: Theme.of(context).textTheme.bodySmall,
                                ),
                              ),
                            if (controller.problem case final problem?)
                              ChatProblemLine(
                                text: problem,
                                actions: [
                                  if (!controller.connected &&
                                      !controller.connecting)
                                    TextButton(
                                      onPressed: controller.retry,
                                      child: const Text('Try again'),
                                    ),
                                  if (controller.reconnecting)
                                    TextButton(
                                      onPressed: controller.stopRetrying,
                                      child: const Text('Stop trying'),
                                    ),
                                ],
                              ),
                            if (_notice case final notice?)
                              _column(
                                Padding(
                                  padding: const EdgeInsets.fromLTRB(
                                    12,
                                    8,
                                    4,
                                    0,
                                  ),
                                  child: Semantics(
                                    liveRegion: true,
                                    child: Row(
                                      key: const ValueKey('images-notice'),
                                      children: [
                                        Expanded(
                                          child: Text(
                                            notice,
                                            style: theme.textTheme.bodySmall,
                                          ),
                                        ),
                                        IconButton(
                                          tooltip: 'Dismiss',
                                          visualDensity: VisualDensity.compact,
                                          onPressed: () =>
                                              setState(() => _notice = null),
                                          icon: const Icon(Icons.close),
                                        ),
                                      ],
                                    ),
                                  ),
                                ),
                              ),
                            if (_pictures.images.isNotEmpty)
                              _column(
                                Padding(
                                  padding: const EdgeInsets.fromLTRB(
                                    12,
                                    8,
                                    12,
                                    0,
                                  ),
                                  child: Wrap(
                                    spacing: 8,
                                    runSpacing: 8,
                                    children: [
                                      for (final (index, image)
                                          in _pictures.images.indexed)
                                        ImageThumbnail(
                                          key: ValueKey(
                                            'composer-image-$index',
                                          ),
                                          image: MemoryImage(image.bytes),
                                          label: 'Image ${index + 1}',
                                          size: 64,
                                          onRemove: () =>
                                              _pictures.removeAt(index),
                                        ),
                                    ],
                                  ),
                                ),
                              ),
                            if (agents != null &&
                                agents.available &&
                                controller.connected &&
                                controller.entries.isEmpty &&
                                (onAgent ||
                                    agents.choices.isNotEmpty ||
                                    agents.providerChoices.isNotEmpty))
                              _column(
                                RunnerChoice(
                                  links: agents,
                                  controller: controller,
                                ),
                              ),
                            if (onAgent)
                              _column(OwnAgentControls(controller: controller)),
                            if (lost)
                              _column(
                                LostLinkBar(
                                  controller: controller,
                                  links: agents,
                                  onDownload: () => unawaited(_export()),
                                  onYourAgents: widget.onOwnAgent,
                                ),
                              ),
                            if (widget.scopeBar case final bar?) _column(bar),
                            if (onAgent)
                              _column(
                                Padding(
                                  padding: const EdgeInsets.only(top: 6),
                                  child: OwnAgentStrip(
                                    provider: controller.runner.isProvider,
                                    label: controller.runner.isProvider
                                        ? agents?.providerLabel(
                                                controller.runner.agentId,
                                              ) ??
                                              'your agent'
                                        : agents
                                                  ?.byId(
                                                    controller.runner.linkId,
                                                  )
                                                  ?.label ??
                                              'a linked agent',
                                  ),
                                ),
                              ),
                            _column(
                              _DropPictures(
                                enabled: widget.takesImages && !lost,
                                onFiles: (files) => unawaited(_add(files)),
                                child: Padding(
                                  padding: const EdgeInsets.all(12),
                                  child: Composer(
                                    controller: _message,
                                    focusNode: _composer,
                                    enabled: controller.connected && !lost,
                                    working: controller.busy,
                                    // She answers one message at a time: none waits its turn.
                                    canQueue: false,
                                    onStop: controller.stopping
                                        ? null
                                        : controller.interrupt,
                                    onSend: _send,
                                    hint: 'Ask Moneypenny…',
                                    suggestionLimit: 50,
                                    onSuggestions: _menuShown,
                                    commands: [
                                      for (final command
                                          in widget.commands == null
                                              ? const <ChatCommand>[]
                                              : _commands ??
                                                    const <ChatCommand>[])
                                        AgentCommandInfo(
                                          command.name,
                                          command.description,
                                          hint: command.argumentHint,
                                        ),
                                    ],
                                    plusItems: [
                                      if (widget.takesImages)
                                        MenuItemButton(
                                          leadingIcon: const Icon(
                                            Icons.add_photo_alternate_outlined,
                                            size: 18,
                                          ),
                                          onPressed: controller.connected
                                              ? _pick
                                              : null,
                                          child: const Text('Add an image'),
                                        ),
                                      if (widget.takesImages)
                                        MenuItemButton(
                                          leadingIcon: const Icon(
                                            Icons.content_paste,
                                            size: 18,
                                          ),
                                          onPressed: controller.connected
                                              ? _paste
                                              : null,
                                          child: const Text('Paste'),
                                        ),
                                    ],
                                  ),
                                ),
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),
                  ),
                ),
                ?widget.attached,
              ],
            ),
          ),
        ],
      );
      // A picture pasted while the focus is in the chat, in whichever window it is drawn in; the
      // text of a paste still goes into the field.
      return FilePasteArea(
        enabled: widget.takesImages,
        alsoWithText: true,
        onFiles: (files) => unawaited(_add(files)),
        child: Focus(focusNode: _chat, child: panel),
      );
    },
  );
}

/// What the panel's header has room for at [width] beside her name, which is drawn whole first:
/// the [actions] (32 px each) and the menu are always there, and the portrait goes before the
/// New conversation button (each 40 px). A header with a [back] button has no portrait.
({bool portrait, bool startOver}) panelHeaderFits(
  double width, {
  required int actions,
  bool back = false,
}) {
  const name = 184.0, padding = 16.0, gap = 12.0, menu = 32.0;
  var room = width - padding - gap - menu - 32 * actions - name;
  if (back) return (portrait: false, startOver: room >= 48 + 40);
  final portrait = room >= 40;
  if (portrait) room -= 40;
  return (portrait: portrait, startOver: portrait && room >= 40);
}

/// The quick questions offered under her greeting on Overview and in an empty chat.
const moneypennyPrompts = [
  'What needs my attention?',
  'Summarise the board',
  'Which Stations are dark?',
];

/// Moneypenny's icon beside her messages, labelled "Moneypenny" for screen readers.
class MoneypennyAvatar extends StatelessWidget {
  const MoneypennyAvatar({this.size = 32, super.key});

  /// The asset declared in `pubspec.yaml`.
  static const asset = 'assets/brand/moneypenny-128.png';

  /// Side in logical pixels; the 128 px asset stays sharp up to 4x at the default 32.
  final double size;

  @override
  Widget build(BuildContext context) => ClipRRect(
    borderRadius: BorderRadius.circular(size / 4),
    child: Image.asset(
      asset,
      width: size,
      height: size,
      filterQuality: FilterQuality.medium,
      semanticLabel: EntryKind.answer.label,
    ),
  );
}

/// [value] with every string in it, keys included, passed through [revealInvisible], so a
/// character that renders as nothing shows as `<U+XXXX>` in what the person confirms.
Object? revealStrings(Object? value) => switch (value) {
  String() => revealInvisible(value),
  List() => [for (final item in value) revealStrings(item)],
  Map() => {
    for (final entry in value.entries)
      revealInvisible('${entry.key}'): revealStrings(entry.value),
  },
  _ => value,
};

/// `mcp__moneypenny__board` as `board`.
/// How a proposal stands, in the words the person reads: an icon and a word, never colour
/// alone. A proposal left applying past [ProposalCard.confirmingAfter] reads as an outcome
/// unknown.
({IconData icon, String word}) proposalStatus(
  String status, {
  bool overdue = false,
}) => switch (status) {
  'confirming' when overdue => (
    icon: Icons.help_outline,
    word: 'Outcome unknown, check the page',
  ),
  'confirming' => (icon: Icons.sync, word: 'Applying'),
  'done' => (icon: Icons.check_circle_outline, word: 'Applied'),
  'held' => (
    icon: Icons.pause_circle_outline,
    word: 'Held, nothing was applied',
  ),
  'failed' => (icon: Icons.error_outline, word: 'Refused'),
  'cancelled' => (icon: Icons.cancel_outlined, word: 'Cancelled'),
  'expired' => (
    icon: Icons.timer_off_outlined,
    word: 'Expired, nothing changed',
  ),
  _ => (icon: Icons.hourglass_empty, word: 'Waiting for you'),
};

/// `missions (G), mission (G/m-12)`: what she read this turn, each tool with the identifiers
/// it was given.
String proposalReads(Object? read) {
  if (read is! List) return '';
  return [
    for (final call in read)
      if (call is Map && call['tool'] is String)
        switch (call['ids']) {
          final Map ids when ids.isNotEmpty =>
            '${call['tool']} (${ids.values.join('/')})',
          _ => '${call['tool']}',
        },
  ].join(', ');
}

/// The page a proposal changes as the person reads it: `Roster › agent 009`; the fields of
/// its route in order after the page.
String proposalAffects(OoRoute route) {
  final values = [for (final key in route.keys) route[key]!];
  return route.page == OoPage.roster
      ? '${route.page.label} › ${values.join(' ')}'
      : [route.page.label, ...values].join(' › ');
}

/// A change Moneypenny proposed: what it is and what it needs, what she had read, the exact
/// request, the page it affects (a link that only opens the page), how it stands and, while
/// it waits, Confirm and Cancel. Confirm answers once: after the first press it is disabled,
/// and a proposal still applying after [confirmingAfter] says its outcome is unknown rather
/// than offering another.
class ProposalCard extends StatefulWidget {
  const ProposalCard({
    required this.proposal,
    required this.onConfirm,
    required this.onCancel,
    this.onOpen,
    this.confirmingAfter = ControlSettings.defaultConfirming,
    this.fromOwnAgent = false,
    super.key,
  });

  final Map<String, Object?> proposal;

  /// The proposal came from a conversation on the person's own agent, outside AI6.
  final bool fromOwnAgent;
  final void Function(String id) onConfirm;
  final void Function(String id) onCancel;

  /// Opens the page the proposal affects, as a link (`app:/<page>?...`).
  final void Function(String link)? onOpen;

  /// How long a proposal may stay applying before the card says the outcome is unknown.
  final Duration confirmingAfter;

  @override
  State<ProposalCard> createState() => _ProposalCardState();
}

class _ProposalCardState extends State<ProposalCard> {
  bool _pressed = false;
  bool _overdue = false;
  Timer? _timer;

  String get _status => widget.proposal['status'] as String? ?? 'pending';

  @override
  void initState() {
    super.initState();
    _charge();
  }

  @override
  void didUpdateWidget(ProposalCard oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.proposal['status'] != widget.proposal['status']) _charge();
  }

  /// Starts the clock when the proposal is applying and stops it when it is not.
  void _charge() {
    _timer?.cancel();
    if (_status == 'confirming') {
      _timer = Timer(widget.confirmingAfter, () {
        if (mounted) setState(() => _overdue = true);
      });
    } else {
      _overdue = false;
    }
  }

  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final proposal = widget.proposal;
    final id = proposal['id'] as String? ?? '';
    final status = _status;
    final request =
        (proposal['request'] as Map?)?.cast<String, Object?>() ?? {};
    final needs = (proposal['needs'] as Map?)?.cast<String, Object?>() ?? {};
    final body = request['body'];
    final result = proposal['result'] as String?;
    final reads = proposalReads(proposal['read']);
    final findings = SettingFinding.listFromJson(proposal['findings']);
    final changes = ((proposal['changes'] as List<dynamic>?) ?? const [])
        .whereType<String>()
        .toList(growable: false);
    final shown = proposalStatus(status, overdue: _overdue);
    OoRoute? opens;
    if (proposal['opens'] case final String link) {
      try {
        opens = OoRoute.parseUri(link);
      } on FormatException {
        opens = null;
      }
    }
    final open = widget.onOpen;
    return Card(
      margin: EdgeInsets.zero,
      child: Padding(
        padding: const EdgeInsets.all(12),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          spacing: 6,
          children: [
            Row(
              spacing: 8,
              children: [
                const EntryKindIcon(EntryKind.proposal),
                Expanded(
                  child: Text(
                    needs['route_decides'] == true
                        ? 'Proposal · the route decides who may, on ${needs['on']}'
                        : 'Proposal · needs ${needs['action']} on ${needs['on']}',
                    style: theme.textTheme.labelLarge,
                  ),
                ),
              ],
            ),
            if (widget.fromOwnAgent) const ProposedByOwnAgentLine(),
            Row(
              children: [
                Expanded(
                  child: Text(
                    revealInvisible(proposal['summary'] as String? ?? ''),
                    style: theme.textTheme.titleSmall,
                  ),
                ),
                const SizedBox(width: 8),
                Chip(
                  key: const ValueKey('proposal-status'),
                  avatar: Icon(shown.icon, size: 16),
                  label: Text(shown.word),
                  visualDensity: VisualDensity.compact,
                ),
              ],
            ),
            for (final change in changes)
              Text(
                revealInvisible('• $change'),
                style: theme.textTheme.bodySmall,
              ),
            if (findings.isNotEmpty)
              SettingsFindings(
                key: const ValueKey('proposal-findings'),
                policy: findings.first.policy,
                findings: findings,
              ),
            if (reads.isNotEmpty)
              Text(
                revealInvisible('Based on: $reads'),
                style: theme.textTheme.bodySmall,
              ),
            SelectableText(
              revealInvisible('${request['method']} ${request['path']}') +
                  (body == null
                      ? ''
                      : '\n${const JsonEncoder.withIndent('  ').convert(revealStrings(body))}'),
              style: const TextStyle(fontFamily: 'monospace'),
            ),
            if (status == 'pending')
              Text(
                'Nothing changes until you confirm.',
                style: theme.textTheme.bodySmall,
              ),
            if (opens != null && open != null)
              Align(
                alignment: AlignmentDirectional.centerStart,
                child: ActionChip(
                  key: const ValueKey('proposal-opens'),
                  avatar: const Icon(Icons.open_in_new, size: 16),
                  label: Text(
                    status == 'done'
                        ? 'Open'
                        : 'Affects: ${revealInvisible(proposalAffects(opens))}',
                  ),
                  tooltip:
                      'Opens ${proposalAffects(opens)}; it changes nothing',
                  onPressed: () => open(opens!.toUri()),
                  visualDensity: VisualDensity.compact,
                ),
              ),
            if (result != null) Text(revealInvisible(result)),
            if (status == 'pending')
              Row(
                mainAxisAlignment: MainAxisAlignment.end,
                spacing: 8,
                children: [
                  TextButton(
                    onPressed: () => widget.onCancel(id),
                    child: const Text('Cancel'),
                  ),
                  FilledButton(
                    onPressed: _pressed
                        ? null
                        : () {
                            setState(() => _pressed = true);
                            widget.onConfirm(id);
                          },
                    child: const Text('Confirm'),
                  ),
                ],
              ),
          ],
        ),
      ),
    );
  }
}

/// The digests of the images a person's message carried, as its entry's `data.images` lists
/// them.
List<String> _imagesOf(AssistantEntry entry) => [
  for (final image in entry.data?['images'] as List? ?? const [])
    if (image case {'sha256': final String sha256}) sha256,
];

/// Takes files dropped on [child], in the window it is drawn in, and shows that it does while one
/// is over it. A browser, Windows, macOS and Linux take a drop; where the desktop sends none,
/// nothing shows.
class _DropPictures extends StatelessWidget {
  const _DropPictures({
    required this.enabled,
    required this.onFiles,
    required this.child,
  });

  final bool enabled;
  final void Function(List<WindowFile> files) onFiles;
  final Widget child;

  @override
  Widget build(BuildContext context) => FileDropArea(
    enabled: enabled,
    onFiles: onFiles,
    builder: (context, over, child) {
      if (!over) return child;
      final colors = Theme.of(context).colorScheme;
      return Semantics(
        liveRegion: true,
        container: true,
        label: 'Drop pictures to add them to the message',
        child: DecoratedBox(
          key: const ValueKey('drop-pictures'),
          position: DecorationPosition.foreground,
          decoration: BoxDecoration(
            border: Border.all(color: colors.primary, width: 2),
            borderRadius: BorderRadius.circular(12),
          ),
          child: Stack(
            children: [
              child,
              Positioned.fill(
                child: ClipRRect(
                  borderRadius: BorderRadius.circular(12),
                  child: ColoredBox(
                    color: colors.surface.withValues(alpha: 0.92),
                    child: Center(
                      child: Text(
                        'Drop pictures to add them',
                        style: TextStyle(
                          color: colors.primary,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            ],
          ),
        ),
      );
    },
    child: child,
  );
}
