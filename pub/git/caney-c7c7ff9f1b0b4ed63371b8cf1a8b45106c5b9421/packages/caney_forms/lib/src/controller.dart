part of 'form.dart';

/// What an app with a button of its own asks of the [CaneyForm] given it. It
/// holds nothing to dispose.
class CaneyFormController {
  _CaneyFormState? _form;

  /// Shows [problems], by path, as the app's [CaneyForm.problems] are, and
  /// goes to the first: again even where they are those of before. Nothing
  /// while no form has this.
  void show(Map<String, String> problems) => _form?._showOwn(problems);

  /// Checks the draft as a Save does, for going on without caney's: shows what
  /// is wrong, goes to the first of it, and answers whether nothing is. False
  /// while the form is held, or none has this. For a press, as it moves the
  /// focus; as the person types, ask [FormModel.check].
  bool check() => _form?._checkOwn() ?? false;
}
