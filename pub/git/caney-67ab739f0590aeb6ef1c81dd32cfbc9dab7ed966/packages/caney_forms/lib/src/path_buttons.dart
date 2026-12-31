part of 'form.dart';

/// The form's own buttons for its path fields, and what they and guatiao's
/// boxes ask the choosers.
mixin _PathButtons on State<CaneyForm> {
  // Nothing may be written into the draft.
  bool get _held;
  // What the app proposes, by path.
  Map<String, String> get _offered;
  // The path fields a system chooser gave nothing for, with what each held.
  final _noPath = <String, String?>{};
  bool _picking = false;

  PathPickers _pickers(FormModel model) => PathPickers(
    folders: widget.folders,
    local: widget.localPathPickers,
    refused: (path) {
      if (!mounted || !identical(model, widget.model)) return;
      setState(() => _noPath[path] = model.text(path));
      _announce(formWords(context)('form.pickRefused'));
    },
  );

  void _announce(String said) => unawaited(
    SemanticsService.sendAnnouncement(
      View.of(context),
      said,
      Directionality.of(context),
    ),
  );

  /// What guatiao's own boxes choose with, where the system's choosers name a
  /// path.
  PickPath? _pickPath(FormModel model, PathPickers pickers) {
    if (!pickers.system) return null;
    return (path, field, kind) async {
      final chosen = await _chosen(
        path,
        () => pickers.pick(
          context,
          path,
          kind,
          name: fileName(_offered[path]) ?? fileName(model.text(path)),
        ),
      );
      if (chosen != null) Proposals.maybe(model)?.chosen(path);
      return chosen;
    };
  }

  /// The form's own button for a path field, where no system chooser gives a
  /// path; null where the field has to be typed.
  Widget? _button(FormFieldSlot slot, PathPickers pickers) {
    final path = slot.path;
    final proposal = _offered[path];
    final kind = slot.pathKind;
    final folders = kind == PathKind.folder && widget.folders.isNotEmpty;
    if (!folders && proposal == null) return null;
    final words = formWords(context);
    return IconButton(
      key: Key('form-pick-$path'),
      tooltip: words(
        folders
            ? 'form.chooseFolder'
            : kind == PathKind.newFile && widget.folders.isNotEmpty
            ? 'form.chooseNewFile'
            : 'form.useProposed',
      ),
      onPressed: slot.enabled ? () => _take(slot, pickers, proposal) : null,
      icon: Icon(folders ? Icons.folder_open : Icons.auto_fix_high),
    );
  }

  /// What [ask] answers for [path], one chooser at a time; null for an answer
  /// that comes too late: with the form held, with other text in the field, or
  /// with the draft gone.
  Future<String?> _chosen(String path, Future<String?> Function() ask) async {
    if (_picking) return null;
    _picking = true;
    final model = widget.model;
    final before = model.text(path);
    try {
      final chosen = await ask();
      final late =
          !mounted ||
          _held ||
          !identical(model, widget.model) ||
          model.text(path) != before;
      return late ? null : chosen;
    } finally {
      _picking = false;
    }
  }

  Future<void> _take(
    FormFieldSlot slot,
    PathPickers pickers,
    String? proposal,
  ) async {
    final model = widget.model;
    final path = slot.path;
    final asks = pickers.asks(slot.pathKind, proposal);
    final chosen = await _chosen(
      path,
      () => pickers.offered(context, slot.pathKind, proposal),
    );
    if (chosen == null) return;
    final proposals = Proposals.maybe(model);
    asks ? proposals?.chosen(path) : proposals?.taken(path, chosen);
    model.setValue(path, chosen);
  }
}
