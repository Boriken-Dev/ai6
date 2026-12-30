import 'dart:async';

import 'package:caney/shell.dart' show ShellWords;
import 'package:caney/windows.dart' show WindowRefusal;
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../routes/oo_route.dart';
import '../settings/oo_config.dart';
import 'pages.dart' show PageActions;
import 'images.dart' show ComposerImages, ImageLoader;
import 'mission_draft.dart' show MissionDraftReads;
import 'transcripts.dart' show TranscriptReads;
import '../shell/app_window.dart';
import '../shell/oo_shell.dart';
import '../widgets/in_terminal.dart';
import 'assistant_controller.dart';
import 'chat_scope.dart';
import 'chat_commands.dart' show ChatCommands;
import 'chat_talk.dart';
import 'own_agent_chat.dart' show OwnAgentLinks;

/// Where Moneypenny's chat is, as the person chose it.
enum ChatLayout {
  /// Hidden: only the top-bar button, with a dot when she said something meanwhile.
  collapsed,

  /// Beside the page from [OoBreakpoints.wide], a modal sheet over it down to
  /// [OoBreakpoints.compact], full screen below that.
  docked,

  /// In the centre area, the rail kept and the page kept mounted out of sight; the same as
  /// [docked] below [OoBreakpoints.compact].
  expanded,

  /// A panel floating over the page, moved and resized by the person, and docked left or right
  /// from its header.
  floating,

  /// In her own window: a native one on the desktop, a browser window that is another view of
  /// the running app on the web. Where a window cannot open she floats instead.
  popped;

  static ChatLayout? byName(Object? name) {
    for (final layout in values) {
      if (layout.name == name) return layout;
    }
    return null;
  }
}

/// The side of the window the docked chat sits on.
enum ChatSide {
  left,
  right;

  static ChatSide? byName(Object? name) {
    for (final side in values) {
      if (side.name == name) return side;
    }
    return null;
  }
}

/// Where the floating chat is and how big, as the person left it: a null corner is the lower
/// right of the page.
@immutable
class ChatFloat {
  const ChatFloat({
    this.left,
    this.top,
    required this.width,
    required this.height,
  });

  final double? left;
  final double? top;
  final double width;
  final double height;

  /// The panel inside [area] (the page's size): its size kept between the settings' bounds and
  /// the area, its corner kept inside it, [margin] from the lower right when it was never moved.
  Rect place(Size area, ChatSettings settings, {double margin = 16}) {
    double fit(double value, double low, double high) =>
        value.clamp(low < high ? low : high, high).toDouble();
    final w = fit(
      width,
      settings.minWidth,
      settings.maxWidth.clamp(0, area.width).toDouble(),
    );
    final h = fit(height, settings.minHeight, area.height);
    final l = fit(left ?? area.width - w - margin, 0, area.width - w);
    final t = fit(top ?? area.height - h - margin, 0, area.height - h);
    return Rect.fromLTWH(l, t, w, h);
  }

  @override
  bool operator ==(Object other) =>
      other is ChatFloat &&
      other.left == left &&
      other.top == top &&
      other.width == width &&
      other.height == height;

  @override
  int get hashCode => Object.hash(left, top, width, height);
}

/// Her own window did not open: [why] is what the windows say ([AppWindows.lastRefusal]; null
/// where the app has none), which caney words, and [detail] adds the reason for this page when
/// caney's words do not give it. She stays where she was.
class ChatWindowRefused implements Exception {
  const ChatWindowRefused(this.why, {this.detail});

  final WindowRefusal? why;

  final String? detail;

  /// Whether asking again may help: a browser that blocked the window lets one open from a click
  /// once the person allows pop-ups.
  bool get mayRetry => why == WindowRefusal.blocked;
}

/// How the chat is drawn for a [ChatLayout] at a window width.
enum ChatPlacement {
  /// Not drawn.
  hidden,

  /// A resizable, non-modal panel beside the page.
  side,

  /// A modal sheet at the end of the window, over the page.
  sheet,

  /// The whole window, one view at a time.
  fullScreen,

  /// The centre area, the page out of sight.
  centre,

  /// A movable, resizable panel over the page.
  floating,

  /// In another window; this one says so.
  away;

  /// Whether focus stays inside the chat until it closes.
  bool get modal => this == sheet || this == fullScreen;
}

/// The placement of [layout] in a window [width] logical pixels wide.
ChatPlacement chatPlacement(ChatLayout layout, double width) =>
    switch (layout) {
      ChatLayout.collapsed => ChatPlacement.hidden,
      ChatLayout.popped => ChatPlacement.away,
      _ when width < OoBreakpoints.compact => ChatPlacement.fullScreen,
      ChatLayout.floating => ChatPlacement.floating,
      ChatLayout.expanded => ChatPlacement.centre,
      ChatLayout.docked when width < OoBreakpoints.wide => ChatPlacement.sheet,
      ChatLayout.docked => ChatPlacement.side,
    };

/// The keyboard shortcuts of the chat, labelled for this platform: Ctrl+Alt elsewhere,
/// Control+Command (⌃⌘) on macOS.
enum ChatShortcut {
  /// Open, focus the composer, or hide.
  toggle('I', '⌃⌘I'),

  /// Expanded or docked.
  expand('Shift+I', '⌃⌘⇧I'),

  /// Her own window or back.
  popOut('O', '⌃⌘O');

  const ChatShortcut(this._key, this._mac);

  final String _key;
  final String _mac;

  /// The label shown in tooltips, such as `Ctrl+Alt+I`.
  String get label =>
      defaultTargetPlatform == TargetPlatform.macOS ? _mac : 'Ctrl+Alt+$_key';
}

/// A tooltip naming its [shortcut], such as `Expand (Ctrl+Alt+Shift+I)`.
String withShortcut(String tooltip, ChatShortcut shortcut) =>
    '$tooltip (${shortcut.label})';

/// Opens Moneypenny's own window for [chat] above [context]; [onClosed] runs when it goes.
typedef ChatWindowOpener = AppWindow Function(
  BuildContext context,
  MoneypennyChat chat,
  VoidCallback onClosed,
);

/// What the person chose of where the chat is, saved in their settings record.
@immutable
class ChatPlace {
  const ChatPlace({
    required this.layout,
    required this.width,
    required this.side,
    required this.float,
  });

  final ChatLayout layout;
  final double width;
  final ChatSide side;
  final ChatFloat float;
}

/// The person's chat choices read and saved through their settings record.
class ChatPreferences {
  const ChatPreferences(this._settings, this._save);

  final ChatSettings Function(String person) _settings;
  final Future<void> Function(String person, Map<String, Object?> changes)
  _save;

  Future<ChatPlace?> read(String personId) async {
    final held = _settings(personId);
    return ChatPlace(
      layout: ChatLayout.byName(held.layout) ?? ChatLayout.collapsed,
      width: held.width,
      side: ChatSide.byName(held.side) ?? ChatSide.right,
      float: ChatFloat(
        left: held.floatLeft,
        top: held.floatTop,
        width: held.floatWidth,
        height: held.floatHeight,
      ),
    );
  }

  Future<void> write(String personId, ChatPlace place) => _save(personId, {
    'chat': {
      'layout': place.layout.name,
      'width': place.width,
      'side': place.side.name,
      if (place.float.left != null) 'float_left': place.float.left,
      if (place.float.top != null) 'float_top': place.float.top,
      'float_width': place.float.width,
      'float_height': place.float.height,
    },
  });

  Future<bool> readFollow(String personId) async =>
      _settings(personId).followAtOnce;

  Future<void> writeFollow(String personId, bool follow) => _save(personId, {
    'chat': {'follow_at_once': follow},
  });

  /// How far the person has read what each charge said, by the ID of its [TalkOption]: Unix
  /// seconds.
  Future<Map<String, double>> readMarks(String personId) async => {
    for (final mark in _settings(personId).read)
      if (mark.lastIndexOf(' ') case final cut when cut > 0)
        mark.substring(0, cut): ?double.tryParse(mark.substring(cut + 1)),
  };

  Future<void> writeMarks(String personId, Map<String, double> marks) =>
      _save(personId, {
        'chat': {
          'read': [
            for (final MapEntry(:key, :value) in marks.entries) '$key $value',
          ],
        },
      });

  Future<String?> readConversation(String personId) async =>
      _settings(personId).lastConversation;

  Future<void> writeConversation(String personId, String conversation) =>
      _save(personId, {
        'chat': {'last_conversation': conversation},
      });
}

/// The person's conversation with Moneypenny and where it is shown: one per sign-in,
/// shared by every layout and window, so they all show the same conversation.
class MoneypennyChat extends ChangeNotifier {
  MoneypennyChat({
    required this.controller,
    this.preferences,
    this.openWindow,
    this.windowOutlivesPage = true,
    this.settings = const ChatSettings(),
    this.label,
    this.proposalWait = ControlSettings.defaultConfirming,
    this.pageActions,
    this.missions,
    this.transcripts,
    this.takesImages = false,
    this.imageLoader,
    this.commands,
    this.talk,
    this.ownAgents,
  }) : _width = settings.width {
    controller.addListener(_heard);
  }

  /// Sizes and timing, from `ai6.cfg`'s `[oo.chat]`.
  final ChatSettings settings;

  /// What this conversation is, shown in the chat, such as the preview's sample.
  final String? label;

  /// How long a proposal may stay applying before its card says the outcome is unknown
  /// (`ai6.cfg`'s `[oo.controls] confirming`).
  final Duration proposalWait;

  /// What the page cards ask of Universal Exports; none where there are no pages (the demo).
  final PageActions? pageActions;

  /// What Mission draft cards read of the board; none in the demo.
  final MissionDraftReads? missions;

  /// Reads the conversation's log and its harnesses' contexts; none in the demo.
  final TranscriptReads? transcripts;

  /// Whether the composer takes pictures; not in the demo, which has nothing to send them to.
  final bool takesImages;

  /// Reads the conversation's images; none in the demo.
  final ImageLoader? imageLoader;

  /// Where the composer's `/` menu reads her commands; none, no menu.
  final ChatCommands? commands;

  /// The Runs the chat may talk to instead of her, and how to attach to one; none, and the
  /// chat is only with her.
  final TalkSource? talk;

  /// The person's own-agent links, to choose where a conversation runs and to name the agent
  /// it runs on; none, and every conversation is on Pool.
  final OwnAgentLinks? ownAgents;

  /// The Run the chat is talking to now; null is Moneypenny. Her conversation stays as it
  /// was while the person talks to a Run.
  TalkOption? get talking => _talking;
  TalkOption? _talking;

  /// Talks to [option], or to her again for null; the Run is left, and goes on.
  void talkTo(TalkOption? option) {
    if (talk == null) return;
    _chosen = true;
    if (option?.lastAt case final at?) markRead(option!, at);
    if (_talking == option && !_listing) return;
    _talking = option;
    _listing = false;
    doing.value = null;
    _sight();
    notifyListeners();
  }

  /// Talks to [option] and shows the chat, in the layout it was last open in if it is hidden.
  void showTalk(TalkOption option) {
    talkTo(option);
    if (_layout == ChatLayout.collapsed) open(focus: false);
  }

  /// Shows her conversation, whoever the chat was with, and its composer.
  void askHer() {
    talkTo(null);
    open();
  }

  /// Whether the chat shows the list of who to talk to, in place of a conversation.
  bool get listing => _listing;
  bool _listing = false;

  /// Whether the list came with the chat, and not because the person asked for it.
  bool _unasked = false;

  /// Whether there is a list to go to: somebody else in it, or a read of it that failed.
  bool get mayList =>
      !_listing &&
      (_people.isNotEmpty || _peopleProblem != null || _talking != null);

  bool get _nobodyElse => _peopleRead && !_people.any((one) => one.canTalk);

  /// Whether the person picked somebody from the list, or a page did, since they signed in.
  bool _chosen = false;

  /// Who else there is to talk to, as last read.
  List<TalkOption> get people => _people;
  List<TalkOption> _people = const [];

  /// Whether [people] was read, and why not when it could not be.
  bool get peopleRead => _peopleRead;
  bool _peopleRead = false;
  String? get peopleProblem => _peopleProblem;
  String? _peopleProblem;
  Future<void>? _reading;
  Timer? _peopleTimer;

  /// How far the person has read what each of [people] said, by its ID.
  final _marks = <String, double>{};

  /// Reads [people] again; one read at a time.
  Future<void> readPeople() => _reading ??= _readPeople();

  Future<void> _readPeople() async {
    final source = talk;
    // Whoever asks builds: what this tells its listeners comes after.
    await Future<void>.value();
    try {
      if (source == null) return;
      final people = await source.options();
      if (_disposed) return;
      _people = people;
      _peopleRead = true;
      _peopleProblem = null;
    } on Object catch (error) {
      _peopleProblem = 'Who else you can talk to could not be read: $error';
    } finally {
      _reading = null;
      if (!_disposed) {
        // Nobody else to choose: the list would only be in the way.
        // Nor is a list that could not be read what they came for.
        final empty = _nobodyElse || (!_peopleRead && _peopleProblem != null);
        if (_listing && _unasked && empty) {
          choose(null);
        } else {
          notifyListeners();
        }
      }
    }
  }

  /// Shows the list of who to talk to.
  void showPeople() {
    if (talk == null || _listing) return;
    _listing = true;
    _unasked = false;
    _sight();
    notifyListeners();
  }

  /// Talks to [option] of the list, or to her for null, ready to write.
  void choose(TalkOption? option) {
    talkTo(option);
    if (option == null) focusComposer();
  }

  /// What the top bar's button does: the list, until the person has picked somebody, and then the
  /// chat they had. A person with nobody else to talk to gets her at once.
  void openFromBar() {
    if (talk?.token == null || _chosen || _nobodyElse) return open();
    _listing = true;
    _unasked = true;
    open(focus: false, list: true);
  }

  /// Whether [option] said something the person has not read.
  bool unread(TalkOption option) {
    final at = option.lastAt;
    return option.canTalk && at != null && at > (_marks[option.id] ?? 0);
  }

  /// Whether anybody but who the chat is with has something the person has not read.
  bool get newsElsewhere =>
      (_unseen && _talking != null) ||
      _people.any((one) => one != _talking && unread(one));

  /// Whether the hidden chat has something the person has not read.
  bool get news => _unseen || _people.any(unread);

  /// Records that the person read what [option] said up to [at], as Unix seconds.
  void markRead(TalkOption option, double at) {
    if (at <= (_marks[option.id] ?? 0)) return;
    _marks[option.id] = at;
    if (_person case final person?) {
      unawaited(
        preferences
            ?.writeMarks(person, Map.of(_marks))
            .catchError((Object _) {}),
      );
    }
    if (!_disposed) notifyListeners();
  }

  /// The last thing said in her conversation.
  ({String text, double at})? get herLast => controller.entries.reversed
      .where((entry) => entry.role == 'moneypenny' || entry.role == 'person')
      .map((entry) => (text: entry.text, at: entry.at))
      .firstOrNull;

  /// The composer's `/` menu is open: Escape closes it and leaves the chat as it is.
  bool commandMenuOpen = false;

  final AssistantController controller;
  final ChatPreferences? preferences;

  /// Opens her own window; without it she cannot pop out.
  final ChatWindowOpener? openWindow;

  /// Whether her window stays when the page is reloaded: a native window does, a browser's
  /// pop-out goes with the page, so a reload brings her back into it.
  final bool windowOutlivesPage;

  /// Why her window did not open, until the person dismisses it.
  String? get windowNotice => _windowNotice;
  String? _windowNotice;

  /// The button that asks for the window again ("Try again"), where asking again may help.
  String? get windowTryAgain => _windowNotice == null ? null : _tryAgain;
  String? _tryAgain;

  void dismissWindowNotice() {
    if (_windowNotice == null) return;
    _windowNotice = null;
    _tryAgain = null;
    notifyListeners();
  }

  bool get canPopOut => openWindow != null;

  /// The page the chat is shown in: the person's click on Pop out opens her window from it,
  /// inside the click, because a browser blocks a window that opens later.
  BuildContext? windowContext;

  ChatLayout _layout = ChatLayout.collapsed;
  ChatLayout get layout => _layout;

  /// The layout the next open returns to.
  ChatLayout _lastOpen = ChatLayout.docked;
  ChatLayout get lastOpen => _lastOpen;

  double _width;
  ChatSide _side = ChatSide.right;
  late ChatFloat _float = ChatFloat(
    left: settings.floatLeft,
    top: settings.floatTop,
    width: settings.floatWidth,
    height: settings.floatHeight,
  );

  /// The layout the chat returns to when her window closes.
  ChatLayout _poppedFrom = ChatLayout.docked;

  /// Which side of the window the docked chat sits on.
  ChatSide get side => _side;

  /// Where the floating panel is and how big.
  ChatFloat get floatPlace => _float;

  /// The side panel's width, between [ChatSettings.minWidth] and [ChatSettings.maxWidth].
  double get width => _width;

  /// She answered or proposed something while her conversation was out of view.
  bool get unseen => _unseen;
  bool _unseen = false;
  double? _seenUpTo;

  /// The composer's text and focus, kept across layouts and windows.
  final message = TextEditingController();

  /// The pictures added to the message in the composer, which move with the draft.
  final images = ComposerImages();
  final composer = FocusNode(debugLabel: 'Moneypenny composer');

  /// Has focus whenever anything inside the chat does.
  final region = FocusNode(
    debugLabel: 'Moneypenny',
    canRequestFocus: false,
    skipTraversal: true,
  );

  /// The route of the app page the person is on, sent with each message.
  final route = ValueNotifier<OoRoute?>(null);

  /// What the Run the person talks to does now, as its view tells; null until it does, and with her.
  final doing = ValueNotifier<ChatDoing?>(null);

  /// Where the context sent with a message comes from: the page, or a scope the person chose.
  ChatScopeMode get scopeMode => _scopeMode;
  ChatScopeMode _scopeMode = ChatScopeMode.followPage;
  OoRoute? _pinned;

  /// The Operations the person may pick as a scope.
  List<String> operations = const [];

  /// What messages are about: the page, the scope chosen, or nothing.
  OoRoute? get scope => switch (_scopeMode) {
    ChatScopeMode.followPage => route.value,
    ChatScopeMode.pinned => _pinned,
    ChatScopeMode.none => null,
  };

  /// The page the person moved to while a chosen scope (or none) stood, offered as the scope.
  /// It never replaces the scope by itself.
  OoRoute? get offeredScope {
    final page = route.value;
    if (_scopeMode == ChatScopeMode.followPage || page == null) return null;
    if (page.page == OoPage.overview || page == scope) return null;
    return page;
  }

  /// Asks about [about] from now on, whatever page the person is on.
  void pinScope(OoRoute about) {
    _scopeMode = ChatScopeMode.pinned;
    _pinned = about;
    notifyListeners();
  }

  /// Asks across everything the person may read.
  void clearScope() {
    _scopeMode = ChatScopeMode.none;
    _pinned = null;
    notifyListeners();
  }

  /// Asks about the page the person is on, as they move.
  void followPage() {
    _scopeMode = ChatScopeMode.followPage;
    _pinned = null;
    notifyListeners();
  }

  /// Opens an app page one of her views, links or navigation cards points to.
  void Function(String link)? onLink;

  /// Whether a page she offers opens without the person's click: the person's choice, off
  /// by default. Never over a dialog.
  bool get followAtOnce => _followAtOnce;
  bool _followAtOnce = false;

  /// Sets [followAtOnce], kept for the person once they are known.
  void setFollowAtOnce(bool follow) {
    if (_followAtOnce == follow) return;
    _followAtOnce = follow;
    _followChosen = true;
    final person = _person;
    if (person != null) {
      unawaited(
        preferences?.writeFollow(person, follow).catchError((Object _) {}),
      );
    }
    notifyListeners();
  }

  bool _followChosen = false;

  /// Opens her memory of the person above the given context.
  void Function(BuildContext context)? onMemory;

  /// Opens the Your agents page for the given context.
  void Function(BuildContext context)? onOwnAgent;

  /// Keeps the panel's state (scroll, draft) while it moves between places in one window.
  final panelKey = GlobalKey(debugLabel: 'Moneypenny panel');

  String? _person;

  /// The person whose choice is restored and saved, once known.
  String? get person => _person;
  bool _changedBeforeRestore = false;

  /// Which of the placement values the person set before their record arrived: the record
  /// never replaces what they chose meanwhile.
  bool _widthChosen = false, _sideChosen = false, _floatChosen = false;
  bool _focusPending = false;
  FocusNode? _returnFocus;
  AppWindow? _window;

  bool _disposed = false;

  /// Restores [personId]'s layout and width. [narrow] (below [OoBreakpoints.compact])
  /// starts a remembered docked or expanded chat hidden, one view at a time; `popped`
  /// stays popped only where she can pop out.
  Future<void> restore(String personId, {required bool narrow}) async {
    if (_person == personId) return;
    if (talk?.refreshEvery case final every?) {
      _peopleTimer?.cancel();
      _peopleTimer = Timer.periodic(every, (_) => unawaited(readPeople()));
      unawaited(readPeople());
    }
    // Another person's record does not inherit what the last one chose.
    if (_person != null) {
      _changedBeforeRestore = false;
      _widthChosen = _sideChosen = _floatChosen = false;
      _marks.clear();
    }
    _person = personId;
    final ChatPlace? saved;
    final bool follow;
    try {
      saved = await preferences?.read(personId);
      follow = await preferences?.readFollow(personId) ?? false;
      final marks = await preferences?.readMarks(personId) ?? const {};
      if (_person == personId) {
        for (final MapEntry(:key, :value) in marks.entries) {
          if (value > (_marks[key] ?? 0)) _marks[key] = value;
        }
      }
    } on Object {
      return;
    }
    if (_disposed || _person != personId) return;
    if (!_followChosen && follow != _followAtOnce) {
      _followAtOnce = follow;
      notifyListeners();
    }
    if (saved == null || _disposed || _person != personId) return;
    if (!_widthChosen) _width = settings.clamp(saved.width);
    if (!_sideChosen) _side = saved.side;
    if (!_floatChosen) _float = saved.float;
    if (!_changedBeforeRestore) {
      var layout = saved.layout;
      if (layout == ChatLayout.popped && (!canPopOut || !windowOutlivesPage)) {
        layout = ChatLayout.floating;
      }
      if (layout != ChatLayout.collapsed) _lastOpen = layout;
      if (narrow && layout != ChatLayout.popped) layout = ChatLayout.collapsed;
      _layout = layout;
      _sight();
    }
    notifyListeners();
  }

  void _set(ChatLayout layout) {
    if (layout == ChatLayout.popped && !canPopOut) layout = ChatLayout.floating;
    if (_layout == layout) return;
    _changedBeforeRestore = true;
    _layout = layout;
    if (layout != ChatLayout.collapsed) _lastOpen = layout;
    _sight();
    _save();
    notifyListeners();
  }

  void _save() {
    final person = _person;
    if (person == null) return;
    unawaited(
      preferences
          ?.write(
            person,
            ChatPlace(
              layout: _layout,
              width: _width,
              side: _side,
              float: _float,
            ),
          )
          .catchError((Object _) {}),
    );
  }

  /// Whether her conversation was in view when last looked at.
  bool _inView = false;

  /// Keeps up with whether the person sees her conversation: what she says while they do not is
  /// [unseen].
  void _sight() {
    final now =
        _layout != ChatLayout.collapsed && _talking == null && !_listing;
    if (now) {
      _unseen = false;
    } else if (_inView) {
      _seenUpTo = _latest() ?? double.negativeInfinity;
    }
    _inView = now;
  }

  /// Shows the chat in [to], else in the layout it was last open in, and focuses the
  /// composer when [focus]; the [list] of who to talk to only where it is asked for.
  void open({ChatLayout? to, bool focus = true, bool list = false}) {
    if (!list && _layout == ChatLayout.collapsed) _listing = false;
    if (_layout == ChatLayout.collapsed) _remember();
    _set(to ?? _lastOpen);
    if (focus) focusComposer();
  }

  /// Hides the chat; the page keeps focus.
  void collapse() {
    final back = _returnFocus;
    _set(ChatLayout.collapsed);
    _returnFocus = null;
    if (back != null && back.context != null && back.canRequestFocus) {
      back.requestFocus();
    }
  }

  /// Expanded becomes docked, anything else open becomes expanded.
  void toggleExpanded() => switch (_layout) {
    ChatLayout.expanded => _set(ChatLayout.docked),
    ChatLayout.popped => null,
    ChatLayout.collapsed => open(to: ChatLayout.expanded),
    ChatLayout.docked || ChatLayout.floating => _set(ChatLayout.expanded),
  };

  /// Back beside the page, from the centre, the floating panel or her own window; [to] picks
  /// the side, the one it was on by default.
  void dock({ChatSide? to}) {
    if (to != null) _sideChosen = true;
    if (to != null && to != _side) {
      _side = to;
      _changedBeforeRestore = true;
    }
    if (_layout == ChatLayout.docked) {
      _save();
      notifyListeners();
    } else {
      _set(ChatLayout.docked);
    }
  }

  /// Into the floating panel, or back beside the page from it.
  void toggleFloating() => _layout == ChatLayout.floating
      ? dock()
      : open(to: ChatLayout.floating, focus: false);

  /// Moves or resizes the floating panel; [save] stores it (at the end of a drag).
  void setFloat(ChatFloat place, {bool save = true}) {
    if (place == _float) {
      if (save) _save();
      return;
    }
    _float = place;
    _floatChosen = true;
    if (save) _save();
    notifyListeners();
  }

  /// Into her own window, or back from it.
  void togglePopOut() {
    if (!canPopOut) return;
    if (_layout == ChatLayout.popped) {
      _set(_poppedFrom);
    } else {
      if (_layout == ChatLayout.collapsed) _remember();
      _poppedFrom = switch (_layout) {
        ChatLayout.collapsed || ChatLayout.popped =>
          _lastOpen == ChatLayout.popped ? ChatLayout.docked : _lastOpen,
        final other => other,
      };
      _windowNotice = null;
      _tryAgain = null;
      _set(ChatLayout.popped);
      final page = windowContext;
      if (page != null && page.mounted) syncWindow(page);
    }
  }

  /// Sets the side panel's width; [save] stores it (at the end of a drag).
  void resize(double width, {bool save = true}) {
    final clamped = settings.clamp(width);
    if (clamped == _width) {
      if (save) _save();
      return;
    }
    _width = clamped;
    _widthChosen = true;
    if (save) _save();
    notifyListeners();
  }

  /// Gives the composer the keyboard as soon as it can take it (it is disabled until the
  /// conversation is connected).
  void focusComposer() {
    _focusPending = true;
    _window?.activate();
    takePendingFocus();
    if (!_focusPending) return;
    WidgetsBinding.instance
      ..addPostFrameCallback((_) => takePendingFocus())
      ..scheduleFrame();
  }

  /// Focuses the composer when a [focusComposer] is waiting and it can take it.
  void takePendingFocus() {
    if (!_focusPending || _disposed) return;
    if (composer.context == null || !composer.canRequestFocus) return;
    _focusPending = false;
    composer.requestFocus();
  }

  /// Gives the keyboard back to what had it before the chat opened, else to nothing.
  void focusPage() {
    final back = _returnFocus;
    if (back != null && back.context != null && back.canRequestFocus) {
      back.requestFocus();
    } else {
      composer.unfocus();
    }
  }

  void _remember() {
    final focused = FocusManager.instance.primaryFocus;
    // A scope would hand focus straight back to its last child, the composer.
    _returnFocus = focused is FocusScopeNode || region.hasFocus
        ? null
        : focused;
  }

  double? _latest() => controller.entries.isEmpty
      ? null
      : controller.entries
            .map((entry) => entry.at)
            .reduce((a, b) => a > b ? a : b);

  /// Marks [unseen] when she answers, shows a view, offers a page or proposes out of view.
  void _heard() {
    if (_inView || _unseen) return;
    final seen = _seenUpTo;
    if (seen == null) {
      _seenUpTo = _latest();
      return;
    }
    final news = controller.entries.any(
      (entry) =>
          entry.at > seen &&
          const {
            'moneypenny',
            'proposal',
            'view',
            'navigation',
          }.contains(entry.role),
    );
    if (!news) return;
    _unseen = true;
    notifyListeners();
  }

  /// Opens or closes her window to match [layout]; the window's own close docks the chat.
  void syncWindow(BuildContext context) {
    final opener = openWindow;
    if (_layout == ChatLayout.popped && _window == null && opener != null) {
      try {
        final window = opener(context, this, _windowClosed);
        // The person can close it while the system still makes it.
        if (!window.isClosed) {
          _window = window;
        } else if (!_disposed && _layout == ChatLayout.popped) {
          _set(_poppedFrom);
        }
      } on ChatWindowRefused catch (refused) {
        // She stays where she was, docked or floating, and says so in caney's words.
        final words = ShellWords.of(context);
        _windowNotice = [
          words.windowRefused(refused.why),
          ?refused.detail,
        ].join(' ');
        _tryAgain = refused.mayRetry ? words.tryAgain : null;
        _set(_poppedFrom);
      }
    }
    // Also a window that is no longer wanted once it is open.
    if ((_disposed || _layout != ChatLayout.popped) && _window != null) {
      final window = _window!;
      _window = null;
      window.close();
    }
  }

  void _windowClosed() {
    if (_window == null) return;
    _window = null;
    if (!_disposed && _layout == ChatLayout.popped) _set(_poppedFrom);
  }

  /// Applies a chat shortcut in a window [width] logical pixels wide; true when it was one.
  ///
  /// A key that types a character in a text field is never taken: on Windows AltGr arrives
  /// as Ctrl+Alt, so AltGr+I (í on US-International) must still type.
  bool handleKey(KeyEvent event, {required double width}) {
    if (event is! KeyDownEvent) return false;
    final keyboard = HardwareKeyboard.instance;
    final focused = FocusManager.instance.primaryFocus;
    final inChat = region.hasFocus;
    if (event.logicalKey == LogicalKeyboardKey.escape) {
      if (!inChat || keyboard.isShiftPressed || commandMenuOpen) return false;
      final placement = chatPlacement(_layout, width);
      if (_layout == ChatLayout.expanded && placement == ChatPlacement.centre) {
        _set(ChatLayout.docked);
      } else if (placement.modal) {
        collapse();
      } else if (composer.hasFocus) {
        focusPage();
      } else {
        return false;
      }
      return true;
    }
    final key = event.logicalKey;
    if (!_chordOfChat(key) || keyTypesCharacter(event, focused)) return false;
    if (key == LogicalKeyboardKey.keyO) {
      if (!canPopOut) return false;
      togglePopOut();
    } else if (keyboard.isShiftPressed) {
      toggleExpanded();
    } else if (_layout == ChatLayout.collapsed) {
      open();
    } else if (inChat) {
      collapse();
    } else {
      _remember();
      focusComposer();
    }
    return true;
  }

  @override
  void dispose() {
    _disposed = true;
    _peopleTimer?.cancel();
    controller.removeListener(_heard);
    final window = _window;
    _window = null;
    window?.close();
    controller.dispose();
    ownAgents?.dispose();
    message.dispose();
    images.dispose();
    composer.dispose();
    region.dispose();
    route.dispose();
    doing.dispose();
    super.dispose();
  }
}

/// Whether [key] with the modifiers held is a chord of the chat's: Ctrl+Alt (Ctrl+Cmd on a Mac)
/// with I or O.
bool _chordOfChat(LogicalKeyboardKey key) {
  final keyboard = HardwareKeyboard.instance;
  final held =
      keyboard.isControlPressed &&
      (defaultTargetPlatform == TargetPlatform.macOS
          ? keyboard.isMetaPressed
          : keyboard.isAltPressed);
  return held &&
      (key == LogicalKeyboardKey.keyI || key == LogicalKeyboardKey.keyO);
}

/// Whether [event] is the chat's, which a terminal leaves to the app. One that types another
/// character there is the program's: AltGr arrives as Ctrl+Alt.
bool isChatChord(KeyEvent event) =>
    _chordOfChat(event.logicalKey) &&
    !keyTypesCharacter(event, FocusManager.instance.primaryFocus);

/// Whether [event] would type a character into the focused text field or terminal. A browser reports
/// Ctrl+Alt+I with the character `i`; only a character other than the key's own counts.
bool keyTypesCharacter(KeyEvent event, FocusNode? focused) {
  final character = event.character;
  if (character == null || focused?.context == null) return false;
  final editing =
      focused!.context!.widget is EditableText ||
      focused.context!.findAncestorWidgetOfExactType<EditableText>() != null ||
      inTerminal(focused.context!);
  if (!editing) return false;
  return character.toLowerCase() != event.logicalKey.keyLabel.toLowerCase();
}
