/// What a form dialog of this app needs before its `CaneyForm` can stand in it: the gateway's
/// form, which has to arrive, and a draft that lasts as long as the dialog.
library;

import 'package:caney/shell.dart' show ShellDialog, showShellDialog;
import 'package:caney_forms/caney_forms.dart' show showCaneyFormDialog;
import 'package:material_ui/material_ui.dart';

import 'form_model.dart';

/// In a `showCaneyFormDialog`: a dialog titled `title` that waits for `load`, then what `builder`
/// draws of the answer.
class FormAwaited<T> extends StatefulWidget {
  const FormAwaited({
    required this.title,
    required this.load,
    required this.builder,
    super.key,
  });

  final String title;
  final Future<T> Function() load;
  final Widget Function(BuildContext context, T loaded) builder;

  @override
  State<FormAwaited<T>> createState() => _FormAwaitedState<T>();
}

class _FormAwaitedState<T> extends State<FormAwaited<T>> {
  late final Future<T> _loaded = widget.load();

  @override
  Widget build(BuildContext context) => FutureBuilder<T>(
    future: _loaded,
    builder: (context, snapshot) {
      if (snapshot.data case final loaded?) {
        return widget.builder(context, loaded);
      }
      return ShellDialog(
        title: widget.title,
        body: snapshot.hasError
            ? Text(snapshot.error.toString())
            : const Center(heightFactor: 1, child: CircularProgressIndicator()),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(context).pop(),
            child: const Text('Cancel'),
          ),
        ],
      );
    },
  );
}

/// `showCaneyFormDialog` over a draft of the gateway's `form`, which is awaited in the dialog.
/// `builder` gives the `CaneyForm` of that draft.
Future<bool?> showSpecFormDialog(
  BuildContext context, {
  required String title,
  required Future<RecordFormSpec> Function() form,
  required Widget Function(BuildContext context, OoFormModel model) builder,
  Map<String, Object?> value = const {},
  double maxWidth = 560,
}) => showCaneyFormDialog(
  context,
  title: title,
  maxWidth: maxWidth,
  builder: (context) => FormAwaited(
    title: title,
    load: form,
    builder: (context, spec) =>
        FormDraft(spec: spec, value: value, builder: builder),
  ),
);

/// What `load` answers, awaited behind a dialog titled `title`; null where the person closes it.
/// For a form whose own dialog cannot open yet, since its title is in what arrives.
Future<T?> showAwaited<T extends Object>(
  BuildContext context, {
  required String title,
  required Future<T> Function() load,
}) => showShellDialog<T>(
  context,
  selectableText: false,
  builder: (context) => FormAwaited<T>(
    title: title,
    load: load,
    builder: (context, loaded) => _Answered(loaded),
  ),
);

/// Closes its dialog with `answer`.
class _Answered extends StatefulWidget {
  const _Answered(this.answer);

  final Object answer;

  @override
  State<_Answered> createState() => _AnsweredState();
}

class _AnsweredState extends State<_Answered> {
  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      // A dialog already on its way out keeps the page below.
      if (mounted && (ModalRoute.of(context)?.isCurrent ?? false)) {
        Navigator.of(context).pop(widget.answer);
      }
    });
  }

  @override
  Widget build(BuildContext context) => const SizedBox.shrink();
}

/// One draft of `spec`'s form over `value`, made as this is first built and disposed with it.
class FormDraft extends StatefulWidget {
  const FormDraft({
    required this.spec,
    required this.builder,
    this.value = const {},
    super.key,
  });

  final RecordFormSpec spec;
  final Map<String, Object?> value;
  final Widget Function(BuildContext context, OoFormModel model) builder;

  @override
  State<FormDraft> createState() => _FormDraftState();
}

class _FormDraftState extends State<FormDraft> {
  late final OoFormModel _model = widget.spec.model(widget.value);

  @override
  void dispose() {
    _model.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => widget.builder(context, _model);
}
