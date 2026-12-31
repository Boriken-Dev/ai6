import 'dart:async';

import 'package:caney/appearance.dart';
import 'package:caney/shell.dart';
import 'package:caney/windows.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/semantics.dart';
import 'package:flutter/services.dart';
import 'package:guatiao_flutter/guatiao_flutter.dart';
import 'package:material_ui/material_ui.dart';

import 'paths.dart';
import 'proposals.dart';
import 'secret_room.dart';
import 'words.dart';

part 'controller.dart';
part 'lines.dart';
part 'pages.dart';
part 'text_lines.dart';
part 'path_buttons.dart';

/// Saves a checked draft. Answer an empty map when saved; field paths to
/// messages for refusals, the empty path for one about the whole form; null
/// when nothing was saved and nothing is refused.
typedef FormSave = FutureOr<Map<String, String>?> Function(FormModel model);

/// Draws the field [slot] describes in the app's way, given [standard], the
/// form's own drawing of it; null for that one.
typedef CaneyFieldBuilder = Widget? Function(
  BuildContext context,
  FormFieldSlot slot,
  Widget standard,
);

/// A form in the app's theme and language. Place it on the route that should
/// handle Back and Escape, in a scrollable or with [fills], or in
/// [showCaneyFormDialog].
class CaneyForm extends StatefulWidget {
  const CaneyForm({
    super.key,
    required this.model,
    this.controller,
    this.onSave,
    this.onEnter,
    this.onRefused,
    this.busy = false,
    this.title,
    this.saveLabel,
    this.fills = false,
    this.padding = EdgeInsets.zero,
    this.above,
    this.below,
    this.ownChanged,
    this.fieldBuilder,
    this.notes = const {},
    this.unavailable = const {},
    this.unavailableChoices = const {},
    this.problems = const {},
    this.unchecked = const {},
    this.onUnchecked,
    this.unsetChoice = false,
    this.unsetWithDefault = false,
    this.textLines = false,
    this.prose,
    this.placeholder,
    this.folders = const [],
    this.localPathPickers = true,
    this.choicesFor,
    this.proposePath,
    this.proposeAgain,
  }) : assert(
         above == null && below == null || onSave == null || ownChanged != null,
         'above and below need ownChanged where there is a Save, or what they '
         'hold is left without a question',
       ),
       assert(
         unchecked.length == 0 || onUnchecked != null,
         'unchecked needs onUnchecked, or a problem there is told to nobody',
       );

  /// The caller owns this draft and disposes it after the view leaves. One put
  /// in another's place may be disposed after the frame that draws it.
  final FormModel model;

  /// For an app whose own button shows or asks about what is wrong. One form
  /// has it at a time.
  final CaneyFormController? controller;

  /// Show Save and guard route dismissal. Omit for an app that keeps edits
  /// as they are made.
  final FormSave? onSave;

  /// What Enter in a one-line box of the first page does, given a context below
  /// the form: `CaneyForm.save` to save, or the app's own step. Null saves in
  /// a dialog and does nothing elsewhere.
  final ValueChanged<BuildContext>? onEnter;

  /// Told once for each refused Save, with the messages it shows by path,
  /// whether the form's check, an entry not added or [onSave] refused. Not
  /// for [problems], nor for a refusal that comes after the form has gone.
  final ValueChanged<Map<String, String>>? onRefused;

  /// The app is at work with the form: it is held and drawn as while a save
  /// runs, and leaving it asks what it would ask otherwise.
  final bool busy;

  /// The title of the dialog the form stands in, for one that changes; null
  /// for the one it was opened with. A page draws none.
  final String? title;

  /// The word on the Save button.
  final String? saveLabel;

  /// On a page: the form fills its room and scrolls its fields itself, and Save
  /// stays in sight below them. A dialog does so whatever this says.
  final bool fills;

  /// Around what scrolls where the form [fills], and beside Save.
  final EdgeInsetsGeometry padding;

  /// The app's own controls, above the fields.
  final Widget? above;

  /// The app's own controls between the fields and Save, held as [above] is.
  final Widget? below;

  /// Whether what [above] and [below] hold differs from what it began with: it
  /// counts as changes to lose.
  final bool Function()? ownChanged;

  /// Draws fields in the app's way.
  final CaneyFieldBuilder? fieldBuilder;

  /// What the app says of a field, by path.
  final Map<String, String> notes;

  /// Fields the person may not change, by path, with the reason.
  final Map<String, String> unavailable;

  /// Choices the person may not pick, by the field's path and then the
  /// choice's value, with the reason.
  final Map<String, Map<Object, String>> unavailableChoices;

  /// What the app finds wrong itself, by path. The latest judgement is shown:
  /// a Save takes these away, and a map of other content the refusals of a
  /// Save. They do not keep Save from running.
  final Map<String, String> problems;

  /// Paths the check leaves out, each with all under it: a problem there
  /// neither stops Save nor is shown. For a part of the form the app draws
  /// elsewhere.
  final Set<String> unchecked;

  /// Told at each check what is wrong at [unchecked], by path; empty when
  /// nothing is.
  final ValueChanged<Map<String, String>>? onUnchecked;

  /// Draws an optional boolean that has no default as on, off or not set. One
  /// with a default stays a switch that shows it.
  final bool unsetChoice;

  /// With [unsetChoice], draws one with a default as a choice too, for a form
  /// where leaving it unset is not the same as its default.
  final bool unsetWithDefault;

  /// Writes each list of texts in one box, an entry a line, where nothing
  /// offers its values. False: only those whose form says `widget: lines`.
  final bool textLines;

  /// Draws helps, notes and reasons in the app's way; null for [FormProse].
  final FormProseBuilder? prose;

  /// A stored value that stands for a held secret, if the server uses one.
  final String? placeholder;

  /// Folders the app offers instead of a system folder chooser.
  final List<String> folders;

  /// Turn off system path choosers for forms about another computer.
  final bool localPathPickers;

  /// Choices supplied by the app for a field.
  final ChoicesFor? choicesFor;

  /// The path the app proposes for a path field.
  final ProposePath? proposePath;

  /// Tells that what [proposePath] goes by has changed outside the draft.
  final Listenable? proposeAgain;

  /// Does what a press on Save does, in the form above [context]: for Enter in
  /// a box of the app's own, in [above], [below] or a field it draws. Nothing
  /// while a save runs or [busy] is true, or in a form without [onSave].
  static void save(BuildContext context) {
    final form = context.findAncestorStateOfType<_CaneyFormState>();
    assert(form != null, 'CaneyForm.save needs a context below the form');
    if (form != null) unawaited(form._save());
  }

  @override
  State<CaneyForm> createState() => _CaneyFormState();
}

/// Shows the [CaneyForm] that [builder] answers in a shell dialog, with [title],
/// [leading] before it, and Close and Save. Completes with true after a save
/// and null on dismissal. [builder] may run again at any time, as when a
/// question opens over the dialog: the draft is made outside it.
Future<bool?> showCaneyFormDialog(
  BuildContext context, {
  required String title,
  required WidgetBuilder builder,
  Widget? leading,
  double maxWidth = 560,
}) async {
  final shown = _Shown();
  Future<Object?>? left;
  final saved = await showShellDialog<bool>(
    context,
    maxWidth: maxWidth,
    selectableText: false,
    dismissible: (cause) {
      final form = shown.form;
      // With no form there is nothing to lose.
      if (form == null) return true;
      // Back and Escape go up a page first.
      if (form._deep &&
          (cause == ShellDismissal.back || cause == ShellDismissal.escape)) {
        form._up();
        return false;
      }
      unawaited(form._leave());
      return false;
    },
    builder: (context) {
      left ??= ModalRoute.of(context)?.completed;
      return _InDialog(
        shown: shown,
        title: title,
        leading: leading,
        child: Builder(builder: builder),
      );
    },
  );
  // The caller may dispose its draft as soon as this returns.
  await left;
  return saved;
}

/// What stands in [showCaneyFormDialog] before there is a form, progress or
/// why it could not be read, say: [child] under the title, with Close and
/// nothing to lose. In a page it is [child] alone.
class CaneyFormWaiting extends StatelessWidget {
  const CaneyFormWaiting({super.key, this.title, required this.child});

  /// The dialog's title now; null for the one it was opened with.
  final String? title;

  final Widget child;

  @override
  Widget build(BuildContext context) {
    final dialog = context.getInheritedWidgetOfExactType<_InDialog>();
    if (dialog == null) return FirstFocus(child: child);
    return ShellDialog(
      title: title ?? dialog.title,
      leading: dialog.leading,
      body: Material(
        type: MaterialType.transparency,
        child: Center(heightFactor: 1, child: child),
      ),
      actions: [
        TextButton(
          onPressed: () {
            if (ModalRoute.of(context)?.isCurrent ?? false) {
              Navigator.of(context).pop();
            }
          },
          child: Text(formWords(context)('form.close')),
        ),
      ],
    );
  }
}

/// The form a dialog shows now.
class _Shown {
  _CaneyFormState? form;
}

/// The dialog a form stands in.
class _InDialog extends InheritedWidget {
  const _InDialog({
    required this.shown,
    required this.title,
    required this.leading,
    required super.child,
  });

  final _Shown shown;
  final String title;
  final Widget? leading;

  // Read once, by the form that stands in it.
  @override
  bool updateShouldNotify(_InDialog old) => false;
}

class _CaneyFormState extends State<CaneyForm>
    with AutomaticKeepAliveClientMixin, _PathButtons, _Pages, _Lines
    implements PopEntry<Object?> {
  static final _built = <_CaneyFormState>{};

  @override
  final _focus = FormFocusController();
  final _pageProblem = GlobalKey();
  final _pathFields = <PathFieldState>{};
  // By path: what the app proposes, and what has to be typed.
  @override
  Map<String, String> _offered = const {};
  Set<String> _toType = const {};
  bool _lookQueued = false;
  late final _canPop = _CanPop(() => _blocksLeaving);
  ModalRoute<Object?>? _route;
  // What the view draws with: one until the app's words or the model's change.
  HostedWords? _hosted;
  @override
  HostedWords get _words => _hosted!;
  bool _saving = false;
  bool _asking = false;
  bool _letGo = false;
  // Save was pressed, and the field with the focus is being left.
  bool _starting = false;
  // A dialog that saved is on its way out, with nothing left to lose.
  bool _done = false;
  // What had the focus in the form as the app took it to work with.
  FocusNode? _beforeBusy;
  _InDialog? _dialog;
  // The question about a save that runs, while it stands.
  ModalRoute<Object?>? _question;
  int? _view;
  // The refusals of one judgement: one map until the next, as guatiao's view
  // takes another instance for another judgement. Never written into.
  @override
  late Map<String, String> _problems = Map.of(widget.problems);

  /// Changes nobody saved, an entry not added yet, or a save not answered.
  bool get _toLose =>
      widget.onSave != null &&
      !_done &&
      // The app may have disposed the draft of a form on its way out.
      !widget.model.isClosed &&
      (_saving ||
          widget.model.isChanged ||
          widget.model.pendingEntries.isNotEmpty ||
          (widget.ownChanged?.call() ?? false));

  // One of [forms] asks for all of them: one whose save runs, if any, as its
  // answer takes that question away.
  static _CaneyFormState? _asker(Iterable<_CaneyFormState> forms) {
    final toLose = forms.where((form) => form._toLose);
    return toLose.where((form) => form._saving).firstOrNull ??
        toLose.firstOrNull;
  }

  @override
  bool get _held => _saving || widget.busy;

  @override
  void _turned() => _canPop.changed();

  Iterable<_CaneyFormState> get _inWindow =>
      _built.where((form) => form._view == _view);

  bool get _asksForWindow => this == _asker(_inWindow);

  // The first route has nothing to go back to: Back is the system's there.
  // While a page of a form of the route is open, Back goes up a page.
  bool get _blocksLeaving =>
      _route?.isFirst == false &&
      _toLose &&
      !_letGo &&
      !_built.any((form) => form._route == _route && form._deep);

  @override
  bool get wantKeepAlive => _toLose;

  @override
  ValueListenable<bool> get canPopNotifier => _canPop;

  @override
  void onPopInvoked(bool didPop) {}

  @override
  void onPopInvokedWithResult(bool didPop, Object? result) {
    if (!didPop && _blocksLeaving) unawaited(_leave());
  }

  @override
  void initState() {
    super.initState();
    _built.add(this);
    // What may follow a proposal is decided by the draft as first seen.
    if (widget.proposePath != null) Proposals.of(widget.model);
    _queueLook();
    widget.model.addListener(_changed);
    widget.proposeAgain?.addListener(_queueLook);
    widget.controller?._form = this;
    // Typing in an add box tells nobody, and it has to be kept from the moment
    // the focus moves on.
    FocusManager.instance.addListener(_stateChanged);
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _view = View.of(context).viewId;
    _dialog = context.getInheritedWidgetOfExactType<_InDialog>();
    _dialog?.shown.form = this;
    // A dialog's route asks `showCaneyFormDialog` about each dismissal itself.
    final route = _dialog == null ? ModalRoute.of(context) : null;
    if (route != _route) {
      _route?.unregisterPopEntry(this);
      _route = route?..registerPopEntry(this);
    }
  }

  @override
  void didUpdateWidget(CaneyForm oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.controller != widget.controller) {
      if (oldWidget.controller?._form == this) {
        oldWidget.controller!._form = null;
      }
      widget.controller?._form = this;
    }
    if (!identical(oldWidget.model, widget.model)) {
      oldWidget.model.removeListener(_changed);
      widget.model.addListener(_changed);
      _queueLook();
      // Nothing of the other draft is carried over. A save that runs goes on.
      _drop(1);
      _problems = Map.of(widget.problems);
      _noPath.clear();
      _offered = const {};
      _toType = const {};
    } else if (!mapEquals(oldWidget.problems, widget.problems)) {
      _problems = Map.of(widget.problems);
    }
    if (oldWidget.proposeAgain != widget.proposeAgain) {
      oldWidget.proposeAgain?.removeListener(_queueLook);
      widget.proposeAgain?.addListener(_queueLook);
      _queueLook();
    }
    if ((oldWidget.proposePath == null) != (widget.proposePath == null) ||
        oldWidget.localPathPickers != widget.localPathPickers ||
        !mapEquals(oldWidget.unavailable, widget.unavailable) ||
        !listEquals(oldWidget.folders, widget.folders)) {
      _queueLook();
    }
    // Before the build, which tells which fields have choices.
    if (widget.proposePath != null) Proposals.of(widget.model);
    // Before the build too, which takes the focus off a form that is held.
    if (oldWidget.busy != widget.busy) _busyChanged();
    _stateChanged();
  }

  // A save that runs sees to the focus itself.
  void _busyChanged() {
    if (!widget.busy) {
      final had = _beforeBusy;
      _beforeBusy = null;
      _queueLook();
      if (!_saving) unawaited(_giveBack(had));
      return;
    }
    final focused = FocusManager.instance.primaryFocus;
    if (_saving || focused is FocusScopeNode) return;
    final at = focused?.context;
    if (at?.findAncestorStateOfType<_CaneyFormState>() == this) {
      _beforeBusy = focused;
    }
  }

  @override
  void dispose() {
    widget.model.removeListener(_changed);
    widget.proposeAgain?.removeListener(_queueLook);
    FocusManager.instance.removeListener(_stateChanged);
    _built.remove(this);
    _route?.unregisterPopEntry(this);
    if (_dialog?.shown.form == this) _dialog!.shown.form = null;
    _disposePages();
    if (widget.controller?._form == this) widget.controller!._form = null;
    _canPop.dispose();
    super.dispose();
  }

  void _stateChanged() {
    updateKeepAlive();
    _canPop.changed();
  }

  void _changed() {
    _slotsNow = null;
    _stateChanged();
    _queueLook();
  }

  // After the frame: the app may tell during a build.
  void _queueLook() {
    if (_lookQueued) return;
    _lookQueued = true;
    WidgetsBinding.instance
      ..addPostFrameCallback((_) {
        _lookQueued = false;
        if (mounted) _look();
      })
      ..ensureVisualUpdate();
  }

  /// Has the proposals brought up to date, and finds the fields that have to
  /// be typed. At a save the focus keeps no field from being written.
  void _look({bool atSave = false}) {
    final model = widget.model;
    // A page may be gone, or be called something else now.
    if (_deep) {
      _prune();
      setState(() {});
    }
    // The view hears new words of the app's only from the form.
    final said = model.words;
    if (said is! HostedWords && !identical(said, _words.schemaWords)) {
      setState(() {});
    }
    final drawn = {
      for (final field in _pathFields)
        field.widget.slot.path: !atSave && field.node.hasFocus,
    };
    final proposals = widget.proposePath == null
        ? Proposals.maybe(model)
        : Proposals.of(model);
    // While the form is held nothing is written, and what was offered stays.
    final found = proposals?.look(
      _held ? null : widget.proposePath,
      drawn,
      choosing: widget.choicesFor != null,
      unavailable: widget.unavailable.keys,
    );
    final offered = _held ? _offered : found ?? const <String, String>{};
    final pickers = _pickers(model);
    final toType = {
      for (final PathField(:slot) in _pathFields.map((field) => field.widget))
        if (!pickers.offers(slot.pathKind, offered[slot.path]) &&
            !widget.unavailable.keys.any((at) => isUnder(slot.path, at)))
          slot.path,
    };
    if (mapEquals(offered, _offered) && setEquals(toType, _toType)) return;
    setState(() {
      _offered = offered;
      _toType = toType;
    });
  }

  /// Asks whether to drop the changes, or to leave a save not answered; that
  /// question goes by itself once the save answers.
  Future<bool> _ask(BuildContext context) async {
    final words = formWords(context);
    final saving = _saving;
    _asking = true;
    try {
      return await confirmRemoval(
        context,
        title: words(saving ? 'form.stillSavingTitle' : 'form.discardTitle'),
        content: saving
            ? Builder(
                builder: (context) {
                  _question = ModalRoute.of(context);
                  return Text(words('form.stillSavingBody'));
                },
              )
            : null,
        body: saving ? null : words('form.discardBody'),
        action: words(saving ? 'form.leave' : 'form.discard'),
        keep: words(saving ? 'form.keepWaiting' : 'form.keepEditing'),
      );
    } finally {
      _asking = false;
      _question = null;
    }
  }

  /// Whether the form's window may close.
  Future<bool> _mayClose(BuildContext context) async {
    if (_asking) return false;
    final saving = _saving;
    final leave = await _ask(context);
    // The save may have answered and taken its question away.
    return leave || saving && _asker(_inWindow) == null;
  }

  /// The person's way out, which asks before changes are lost.
  Future<void> _leave() async {
    final route = ModalRoute.of(context);
    if (_asking || route == null || !route.isCurrent) return;
    final model = widget.model;
    final navigator = Navigator.of(context);
    final dialog = _dialog != null;
    final forms = dialog
        ? [this]
        : [
            for (final form in _built)
              if (form._route == route) form,
          ];
    // One question for every form of the page.
    if (_asker(forms.where((form) => form.mounted)) case final asker?) {
      if (!await asker._ask(asker.context)) return;
      if (!mounted || !route.isCurrent) return;
      if (!identical(model, widget.model)) return;
    }
    if (dialog) return navigator.pop();
    // Whatever else guards the page is still asked.
    for (final form in forms) {
      form._letGo = true;
    }
    await navigator.maybePop();
    for (final form in forms) {
      form._letGo = false;
    }
  }

  Future<void> _save() async {
    if (_held || _asking || _starting || widget.onSave == null) return;
    final model = widget.model;
    // What has the focus is left first, so that what the app does as a box is
    // left, its own or one it draws, is done before the draft is read.
    final focused = FocusManager.instance.primaryFocus;
    final had = focused is FocusScopeNode ? null : focused;
    if (had != null) {
      _starting = true;
      had.unfocus();
      await null;
      _starting = false;
      if (!mounted || !identical(model, widget.model)) return;
    }
    // Nothing is waited for between the check and the save that reads it.
    if (!_check()) return;

    setState(() {
      _saving = true;
      _problems = const {};
      _noPath.clear();
    });
    _stateChanged();
    // Taken now: the form may be gone when the answer comes.
    final notices = ShellNotices.maybeOf(context);
    final words = formWords(context);
    final route = ModalRoute.of(context);
    Map<String, String>? answer;
    try {
      final said = await widget.onSave!(model);
      answer = said == null ? null : Map.of(said);
    } catch (error, stack) {
      FlutterError.reportError(
        FlutterErrorDetails(
          exception: error,
          stack: stack,
          library: 'caney_forms',
          context: ErrorDescription('while saving a form'),
        ),
      );
      answer = {'': words('form.saveRefused')};
    }
    if (_question case final question? when question.isActive) {
      question.navigator?.removeRoute(question, false);
    }
    final refused = answer?.isNotEmpty ?? false;
    // The app may have disposed the draft of a form that is gone. One on its
    // way out shows a refusal to nobody.
    if (!mounted || refused && route?.isActive == false) {
      if (refused) {
        _refusedUnseen(notices, answer![''] ?? words('form.saveRefused'));
      }
      return;
    }
    // Nothing saved and nothing refused: the form is free again, as it was.
    if (answer == null) {
      setState(() => _saving = false);
      _changed();
      return _giveBack(had);
    }
    // Another draft may be drawn by now: what was answered is about the one
    // saved, and is neither settled nor put at its fields.
    final exchanged = !identical(model, widget.model);
    final problems = exchanged && refused
        ? {'': answer.values.join('\n')}
        : answer;
    if (!refused && !exchanged) {
      Proposals.maybe(model)?.saved();
      model.settle();
    }
    setState(() {
      _saving = false;
      _done = !refused && _dialog != null;
    });
    // What waited for the save is written before the refusals are given: a
    // write after them would take away what they are about.
    if (refused) _look();
    setState(() => _problems = problems);
    _changed();
    if (refused) {
      widget.onRefused?.call(Map.of(problems));
      await _show(problems.keys);
      // Over a page nothing is gone to, so a button pressed keeps the focus. A
      // box is left alone: focusing it would scroll the message away.
      final at = had?.context;
      if (mounted &&
          _deep &&
          problems.containsKey('') &&
          at != null &&
          at.mounted &&
          at.findAncestorStateOfType<EditableTextState>() == null) {
        await _giveBack(had);
      }
      return;
    }
    if (_dialog == null) {
      _saySaved();
      return _giveBack(had);
    }
    // The app may have put a page over the dialog while saving.
    if (route!.isCurrent) {
      Navigator.of(context).pop(true);
    } else if (route.isActive) {
      Navigator.of(context).removeRoute(route, true);
    }
  }

  /// Judges anew, with [problems] of the app's.
  void _showOwn(Map<String, String> problems) {
    setState(() => _problems = Map.of(problems));
    if (problems.isNotEmpty) unawaited(_show(problems.keys));
  }

  bool _checkOwn() {
    if (_held || !_check()) return false;
    setState(() => _problems = const {});
    return true;
  }

  /// Enter in a box of [page], the first.
  void _entered(_FormPage page) {
    final below = page.node.context;
    if (below == null || !(ModalRoute.of(context)?.isCurrent ?? false)) return;
    if (widget.onEnter case final enter?) {
      enter(below);
    } else {
      unawaited(_save());
    }
  }

  /// Checks the draft as a Save does: shows what is wrong, goes to the first
  /// of it, and answers whether nothing is.
  bool _check() {
    final model = widget.model;
    final pending = model.commitPendingEntries();
    // What follows is brought up to date, drawn or not, before it is read.
    _look(atSave: true);
    final checked = model.check(placeholder: widget.placeholder);
    // What is left out is the app's to hear of, and nothing of the form's.
    final left = <String, String>{};
    final wrong = <String, String>{};
    final refused = <String, String>{};
    for (final MapEntry(:key, :value) in checked.entries) {
      (_isUnchecked(key) ? left : wrong)[key] = value;
    }
    for (final MapEntry(:key, :value) in pending.entries) {
      (_isUnchecked(key) ? left : refused)[key] = value;
    }
    widget.onUnchecked?.call(left);
    if (wrong.isEmpty && refused.isEmpty) return true;
    final shown = {
      for (final MapEntry(:key, :value) in wrong.entries)
        if (!refused.containsKey(key)) key: value,
    };
    final paths = [...shown.keys, ...refused.keys];
    setState(() => _problems = shown);
    widget.onRefused?.call({...shown, ...refused});
    unawaited(_show(paths, boxes: refused.keys));
    return false;
  }

  bool _isUnchecked(String path) {
    if (widget.unchecked.isEmpty) return false;
    try {
      for (var at = path; at.isNotEmpty; at = ownerPath(at)) {
        if (widget.unchecked.contains(at)) return true;
      }
    } on FormatException {
      return false;
    }
    return false;
  }

  /// A refusal nobody is there to see. The report leaves out its words, which
  /// may quote what was typed.
  void _refusedUnseen(ShellNotices? notices, String said) {
    if (notices != null) {
      notices.show(said, kind: NoticeKind.error);
      return;
    }
    FlutterError.reportError(
      FlutterErrorDetails(
        exception: StateError('A save was refused after its form had gone'),
        library: 'caney_forms',
      ),
    );
  }

  /// Goes to where a refusal is shown: the whole form's where there is one,
  /// else the first. An add box says those of [boxes] itself.
  Future<void> _show(
    Iterable<String> paths, {
    Iterable<String> boxes = const [],
  }) async {
    final shown = _problems;
    // A frame first: what takes the focus for a remote as the form comes free
    // would take it back from a field gone to before.
    await WidgetsBinding.instance.endOfFrame;
    for (final path in [
      if (paths.contains('')) '',
      ...paths.where((path) => path.isNotEmpty),
    ]) {
      if (!mounted || !identical(_problems, shown)) return;
      if (path.isEmpty && _deep) {
        if (_pageProblem.currentContext case final above? when above.mounted) {
          await Scrollable.ensureVisible(above);
          return;
        }
        continue;
      }
      final box = boxes.contains(path);
      if (_turnTo(_way(path, box: box))) {
        // The page is drawn, and a remote's first focus on it given.
        await WidgetsBinding.instance.endOfFrame;
        await WidgetsBinding.instance.endOfFrame;
        if (!mounted || !identical(_problems, shown)) return;
      }
      final focus = _pages.last.focus;
      if (await (box ? focus.focusField(path) : focus.focusProblem(path))) {
        return;
      }
    }
  }

  /// Gives the focus back to what had it at Save, a frame after the form is
  /// free, when a remote's has been given elsewhere. A box somebody types in
  /// by then keeps it.
  Future<void> _giveBack(FocusNode? had) async {
    if (had == null) return;
    await WidgetsBinding.instance.endOfFrame;
    if (!mounted) return;
    // The app works with the form: given back once it is done.
    if (widget.busy) {
      _beforeBusy ??= had;
      return;
    }
    if (!(ModalRoute.of(context)?.isCurrent ?? true)) return;
    final now = FocusManager.instance.primaryFocus?.context;
    if (now?.findAncestorStateOfType<EditableTextState>() != null) return;
    if ((had.context?.mounted ?? false) && had.canRequestFocus) {
      had.requestFocus();
    }
  }

  void _saySaved() {
    final said = formWords(context)('form.saved');
    if (ShellNotices.maybeOf(context) case final notices?) {
      notices.show(said, kind: NoticeKind.success, replace: true);
    } else {
      _announce(said);
    }
  }

  Widget _wholeProblem(BuildContext context) {
    // The first page's view draws this itself. Use its judgement on deeper
    // pages too, so any change that mends the message removes it everywhere.
    if (!_deep || !_problems.containsKey('')) return const SizedBox.shrink();
    final message = widget.model.problemsIn('', _problems)[''];
    if (message == null) return const SizedBox.shrink();
    return Padding(
      key: _pageProblem,
      padding: const EdgeInsets.only(bottom: 16),
      child: Semantics(
        container: true,
        liveRegion: true,
        child: Text(
          message,
          style: Theme.of(context).textTheme.bodySmall
              ?.copyWith(color: LookTokens.of(context).danger),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    super.build(context);
    final words = formWords(context);
    final model = widget.model;
    final app = context.words;
    final said = model.words;
    final theirs = said is HostedWords ? said.schemaWords : said;
    if (!identical(_hosted?.app, app) ||
        !identical(_hosted?.schemaWords, theirs)) {
      _hosted = HostedWords(app, theirs, entryName: _rowTitle);
    }
    // What the model answers itself follows, after the frame: it tells its
    // listeners of new words.
    if (!identical(said, _hosted)) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) widget.model.words = _words;
      });
    }
    _slotsNow = null;
    final pickers = _pickers(model);
    final notes = Map.of(widget.notes);
    void note(String path, String said) =>
        notes.update(path, (theirs) => '$theirs\n$said', ifAbsent: () => said);
    for (final path in _toType) {
      note(path, words('form.typePath'));
    }
    for (final MapEntry(:key, :value) in _noPath.entries) {
      if (model.text(key) == value) note(key, words('form.pickRefused'));
    }
    // Whether [path] is a member of an entry of a list on lines.
    bool onLine(_FormPage page, String path) =>
        page.lines.contains(ownerPath(ownerPath(path)));
    Widget view(_FormPage page) => IntakeFormView(
      key: ObjectKey(page.path.isEmpty ? model : page),
      model: model,
      words: _words,
      at: page.path,
      frame: _bare,
      framed: (slot) => onLine(page, slot.path),
      enabled: !_held,
      choicesFor: widget.choicesFor,
      copySecret: copyFieldSecret,
      problems: _problems,
      notes: notes,
      unavailable: widget.unavailable,
      unavailableChoices: widget.unavailableChoices,
      // One with a default stays a switch that shows it, unless asked.
      unsetChoice: widget.unsetChoice
          ? (slot) =>
                widget.unsetWithDefault || slot.schema.defaultValue is! bool
          : null,
      prose: widget.prose,
      focusController: page.focus,
      // Not from a group's own dialog, which would stay over what is saved,
      // nor from a page of the form, whose other fields are not in sight.
      onSubmitted:
          page.path.isNotEmpty || _dialog == null && widget.onEnter == null
          ? null
          : (_) => _entered(page),
      onPickPath: _pickPath(model, pickers),
      fieldBuilder: (context, slot, standard) =>
          _field(context, page, slot, standard, pickers),
      entryBuilder: (context, entry, standard) =>
          page.lines.contains(entry.ownerPath)
          ? _lineEntry(context, entry)
          : _entryRow(context, page, entry, standard),
      onAdded: (path, {required pressed}) {
        if (pressed) _added(page, path);
      },
    );
    // One view a page, over one model. Those under the one shown are kept, so
    // that what was folded open and the row come from are there again.
    Widget kept(int at) {
      final page = _pages[at];
      final here = at == _pages.length - 1;
      final Widget drawn = at > 0
          ? FirstFocus.here(child: view(page))
          : Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                // The app's own controls are the first page's.
                if (widget.above case final above?)
                  Padding(
                    padding: const EdgeInsets.only(bottom: 12),
                    child: above,
                  ),
                view(page),
                if (widget.below case final below?)
                  Padding(
                    padding: const EdgeInsets.only(top: 12),
                    child: below,
                  ),
              ],
            );
      return Offstage(
        key: ObjectKey(page),
        offstage: !here,
        child: TickerMode(
          enabled: here,
          child: ExcludeFocus(
            excluding: !here,
            child: Focus(
              focusNode: page.node,
              includeSemantics: false,
              child: drawn,
            ),
          ),
        ),
      );
    }

    // While a save runs, or the app works with the form, nothing of it takes a
    // press or a key, so nothing is written that was not read.
    Widget held(Widget child) => ExcludeFocus(
      excluding: _held,
      child: AbsorbPointer(absorbing: _held, child: child),
    );
    final body = held(
      Material(
        type: MaterialType.transparency,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            _wholeProblem(context),
            for (var at = 0; at < _pages.length; at++) kept(at),
          ],
        ),
      ),
    );
    final names = _names();
    // A dialog says where one is in its title, and keeps the way back below.
    final head = _deep && _dialog == null
        ? held(
            Material(
              type: MaterialType.transparency,
              child: _head(context, names),
            ),
          )
        : const SizedBox.shrink();
    final save = FilledButton(
      onPressed: _held ? null : _save,
      child: Text(
        widget.saveLabel ?? words(_saving ? 'form.saving' : 'form.save'),
      ),
    );
    Widget content;
    if (_dialog case final dialog?) {
      content = ShellDialog(
        title: _deep ? names.join(' › ') : widget.title ?? dialog.title,
        leading: dialog.leading,
        body: body,
        actions: [
          if (_deep)
            TextButton(
              onPressed: _held ? null : _up,
              child: Text(words('form.back')),
            ),
          TextButton(onPressed: _leave, child: Text(words('form.close'))),
          if (widget.onSave != null) save,
        ],
      );
    } else if (widget.fills) {
      final look = LookTokens.of(context);
      final sides = widget.padding.resolve(Directionality.of(context));
      content = FirstFocus(
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Padding(
              padding: _deep
                  ? EdgeInsets.fromLTRB(sides.left, sides.top, sides.right, 0)
                  : EdgeInsets.zero,
              child: head,
            ),
            Expanded(
              child: SingleChildScrollView(
                padding: _deep ? sides.copyWith(top: 0) : sides,
                child: body,
              ),
            ),
            if (widget.onSave != null)
              DecoratedBox(
                decoration: BoxDecoration(
                  border: Border(top: BorderSide(color: look.border)),
                ),
                child: Padding(
                  padding: EdgeInsets.fromLTRB(
                    sides.left,
                    look.gap,
                    sides.right,
                    look.gap,
                  ),
                  child: Align(
                    alignment: AlignmentDirectional.centerEnd,
                    heightFactor: 1,
                    child: save,
                  ),
                ),
              ),
          ],
        ),
      );
      if (widget.onSave != null) content = EscapeLeaves(child: content);
    } else {
      content = FirstFocus(
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            head,
            body,
            if (widget.onSave != null)
              Padding(
                padding: EdgeInsets.only(top: LookTokens.of(context).gap),
                child: Align(
                  alignment: AlignmentDirectional.centerEnd,
                  child: save,
                ),
              ),
          ],
        ),
      );
      if (widget.onSave != null) content = EscapeLeaves(child: content);
    }
    content = BackHandler(
      onBack: _deep ? _up : null,
      // No page has an address: a browser's Back goes up one too.
      hasEntry: false,
      child: CallbackShortcuts(
        bindings: {
          if (_deep) const SingleActivator(LogicalKeyboardKey.escape): _up,
        },
        child: content,
      ),
    );
    return CloseGuard(
      holds: () => _asksForWindow,
      ask: _mayClose,
      child: content,
    );
  }

  /// Whether [slot] is a list of texts to write a line at a time.
  bool _isTextLines(FormFieldSlot slot) {
    final items = slot.schema.items;
    return (widget.textLines || slot.widget == 'lines') &&
        slot.schema.isList &&
        items != null &&
        items.isText &&
        !items.hasMembers &&
        items.choices == null &&
        items.suggestions == null &&
        items.format == null &&
        !slot.sensitive &&
        // A list the host holds is set or cleared, not written.
        !(slot.isHeld && slot.value == null) &&
        _linesHold(slot.value) &&
        widget.choicesFor?.call(slot) == null;
  }

  /// A field as drawn: the app's way, given the form's own with its button, or
  /// the row that opens its pages.
  Widget _field(
    BuildContext context,
    _FormPage page,
    FormFieldSlot slot,
    Widget standard,
    PathPickers pickers,
  ) {
    var own = standard;
    // Its entries, drawn next, are bare and on lines.
    if (_onLines(slot)) page.lines.add(slot.path);
    final pages = _onPages(slot);
    // On its own page it is drawn; elsewhere it is the row that opens it.
    final row = pages && slot.path != page.path;
    if (pages && !row) page.lists[slot.path] = slot;
    final path = !pages && isPathField(slot, widget.choicesFor);
    if (row) {
      own = _fieldRow(context, page, slot);
    } else if (_isTextLines(slot)) {
      own = _TextLines(
        key: ValueKey(widget.model.placeOf(slot.path)),
        slot: slot,
        words: _words,
        prose: widget.prose,
      );
    } else if (slot.sensitive) {
      own = SecretRoom(child: standard);
    } else if (path) {
      own = Row(
        children: [
          Expanded(child: standard),
          if (!pickers.system) ?_button(slot, pickers),
        ],
      );
    } else if (takesPath(slot.widget, slot.schema)) {
      Proposals.maybe(widget.model)?.offersChoices(slot.path);
    }
    final drawn = widget.fieldBuilder?.call(context, slot, own) ?? own;
    return path
        ? PathField(
            slot: slot,
            shown: _pathFields,
            look: _queueLook,
            child: drawn,
          )
        : drawn;
  }
}

/// Whether one form lets its route be popped, worked out when asked.
class _CanPop extends ChangeNotifier implements ValueListenable<bool> {
  _CanPop(this._blocks);

  final bool Function() _blocks;

  @override
  bool get value => !_blocks();

  void changed() => notifyListeners();
}
