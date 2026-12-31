# Changelog

## Unreleased

- Host guatiao forms with caney's look, words, path choosers and private
  secret copying. Edit on a page or in a shell dialog with Save, server
  field errors, remote focus and a discard question, on closing the window too,
  and one before a save not yet answered is left.
- `proposePath` and `proposeAgain`: a path the app proposes, followed until the
  person writes their own.
- `showCaneyFormDialog` shows the `CaneyForm` its `builder` answers, with a
  `title`, `leading` and `maxWidth`.
- `above`, `below` and `ownChanged`: the app's own controls around the fields, held
  while a save runs, and another `model` in the form's place as they change.
- `fieldBuilder`: fields drawn by the app. `notes`, `unavailable`,
  `unavailableChoices` and `unsetChoice` reach guatiao's view. `problems` are
  the app's own, shown until a save judges. `saveLabel` words the Save button.
- `CaneyForm.save`: a box of the app's own asks for the save, on Enter say.
- `fills` and `padding`: a form that fills its page and scrolls its fields
  itself, with Save in sight below them.
- A text that a `pattern` refuses is said not to be in the expected format, with
  the first of the schema's `examples`, in place of the pattern itself.
- `onSave` answers null when nothing was saved and nothing is refused.
- `busy`: the form is held, as while a save runs, while the app works with it.
- `onRefused`: told once for each refused Save, with the messages shown.
- `prose`: helps, notes and reasons drawn by the app.
- `title` on the form for a dialog's title that changes, and `CaneyFormWaiting`
  for a dialog before its form.
- The app's `AppWords` replace the form's words, the limits' messages among them.
