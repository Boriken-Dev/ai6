# Changelog

## Unreleased

- `rowTitle` and `rowDetail` also take a list of members, joined by commas:
  those that say something.
- A whole-form refusal is shown and announced on the page that is open, in
  a dialog too.
- With a remote, opening a form page gives its first available control the
  focus, including Add on an empty list or map.
- **Breaking:** guatiao at `7dd8d3e2`: an app's two `dependency_overrides` move
  with it. A written form now lies over the one the schema implies, so password
  and file widgets need no naming.
- A change of language is drawn in the frame it comes in, and a form's first
  frame is in the app's language; it is no longer hidden for a frame.
- A new entry's page opens in the frame of the press. A name left in a map's add
  box is added and opens no page.
- An entry is called the same in its row, its buttons, the page's head and a
  problem: by the app's `FormWords.entryOf`, else by `rowTitle`.
- Under `widget: pages`, an entry of variants (`oneOf`) has a page of its own too;
  `rowTitle` and `rowDetail` may name its tag and the chosen arm's members.
- A box of lines shows its default or placeholder without the focus.
- "(required)" is on what would be refused as it stands, a list short of its
  least number of entries too.
- Radio buttons say the default in its own row, "TCP (default)".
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
- `widget: pages` in the model's form: a list, a map or a group as one row with
  pages of its own, under the form's one Save; `rowTitle` and `rowDetail` name
  the entries. A refusal leads to its field through the pages. Under an app bar
  that draws a Back, a page draws no arrow of its own. A row says what a member
  left out takes by its default.
- A text that a `pattern` refuses is said not to be in the expected format, with
  the first of the schema's `examples`, in place of the pattern itself.
- A list whose entries are one or two short fields is drawn an entry a line,
  the fields named and explained once above it; `oneLine` in the form's hints
  has it or not.
- `unchecked` leaves fields out of the form's check, and `onUnchecked` is told
  what is wrong there.
- `onEnter`: what Enter in a one-line box does, on a page too.
- `CaneyFormController.show`: the app's problems shown, and gone to, again.
  `check`: a Save's check without the save.
- With `unsetChoice`, a boolean with a default is a switch showing it, not a
  choice of three; `unsetWithDefault` asks for the choice.
- A list of texts is one box of lines where its form says `widget: 'lines'`, or
  with `textLines`.
- `onSave` answers null when nothing was saved and nothing is refused.
- `busy`: the form is held, as while a save runs, while the app works with it.
- `onRefused`: told once for each refused Save, with the messages shown.
- `prose`: helps, notes and reasons drawn by the app.
- `title` on the form for a dialog's title that changes, and `CaneyFormWaiting`
  for a dialog before its form.
- The app's `AppWords` replace the form's words, the limits' messages among them.
- guatiao at `0f8ef9ac`: a group emptied again goes out of the draft, so it is
  no change to lose.
