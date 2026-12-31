# caney_forms

Use `package:caney_forms/caney_forms.dart`. It draws a guatiao `FormModel` in
a caney app. The model owns the schema, the draft, the rules and the secrets.

```dart
CaneyForm(model: draft, onSave: save)
```

Put the widget in a scrollable, or give it `fills: true` in a page of its own
(a `Scaffold`'s body, an `Expanded`): it then scrolls its fields itself, with
`padding` around them, and Save stays in sight below. What the app has above
and below the fields goes in `above` and `below`, and scrolls with them.
Give `onSave` to show Save and guard Back
and Escape on an editor route pushed over another page. Omit it for an app
that keeps edits as they happen.
The app owns the draft and disposes it after editing.

```dart
Future<bool?> showCaneyFormDialog(
  BuildContext context, {
  required String title,
  required WidgetBuilder builder,   // answers the CaneyForm
  Widget? leading,                  // before the title: an icon
  double maxWidth = 560,
});

CaneyForm({
  required FormModel model,
  CaneyFormController? controller,
  FormSave? onSave,
  ValueChanged<BuildContext>? onEnter,                              // Enter in a one-line box: CaneyForm.save, say
  ValueChanged<Map<String, String>>? onRefused,
  bool busy = false,                // the app is at work with the form
  String? title,                    // the dialog's, where it changes
  String? saveLabel,                // the word on Save: "Add", "Open"
  bool fills = false,               // a page: it scrolls itself, and Save stays below the fields
  EdgeInsetsGeometry padding = EdgeInsets.zero,   // where it fills: around the fields and beside Save
  Widget? above,                    // the app's own controls, above the fields
  Widget? below,                    // and between the fields and Save
  bool Function()? ownChanged,
  CaneyFieldBuilder? fieldBuilder,
  Map<String, String> notes = const {},
  Map<String, String> unavailable = const {},
  Map<String, Map<Object, String>> unavailableChoices = const {},   // by path, then the choice's value
  Map<String, String> problems = const {},                          // the app's own, beside a refused save's
  Set<String> unchecked = const {},                                 // paths Save's check leaves out
  ValueChanged<Map<String, String>>? onUnchecked,                   // told what is wrong there; needed with them
  bool unsetChoice = false,                                          // an optional boolean as on, off, not set
  bool unsetWithDefault = false,                                     // one with a default too
  bool textLines = false,                                            // lists of texts written a line an entry
  FormProseBuilder? prose,          // helps, notes and reasons, drawn by the app
  String? placeholder,
  List<String> folders = const [],
  bool localPathPickers = true,
  ChoicesFor? choicesFor,
  ProposePath? proposePath,
  Listenable? proposeAgain,
});

CaneyFormWaiting({String? title, required Widget child});  // a dialog with no form yet

typedef FormSave = FutureOr<Map<String, String>?> Function(FormModel model);
typedef ProposePath = String? Function(String path, Map<String, Object?> draft);
typedef CaneyFieldBuilder = Widget? Function(
  BuildContext context,
  FormFieldSlot slot,
  Widget standard,
);
```

A dialog is a `CaneyForm` that `showCaneyFormDialog` shows:

```dart
final saved = await showCaneyFormDialog(
  context,
  title: 'Edit connection',
  builder: (_) => CaneyForm(model: draft, onSave: save),
);
```

The schema as a whole is a record, with `properties`. A map, a variant without
`properties` or a list goes in one of its fields: `FormModel` throws an
`ArgumentError` for it otherwise.

- `builder` may run again at any time, as when a question opens over the
  dialog: make the draft outside it, in the app's own `State` say, never in
  it, or what was typed is gone.
- Start a dialog with a fresh draft. Its result is true after a save or null
  when closed. Without `onSave` it has Close alone. The result comes when the route has left, so the caller can
  dispose the draft then. Save first commits unfinished add boxes and checks
  the form. With stored secret placeholders, pass the placeholder to the host
  and also when reading the model in your save function. In a dialog, Enter in
  a one-line field saves; in a page, or in a group's own dialog
  (`widget: dialog`), it does not, unless `onEnter` says what it does there:
  `onEnter: CaneyForm.save` saves, and a form under the app's own button names
  its step. It hears the boxes of the first page. A box of the app's own saves where it asks
  to, with `CaneyForm.save`. While a save is not answered, nothing of the form
  takes a press or a key.
- A default is never written into the draft: a member left out takes it, and
  the form shows it, in an added entry as in a form begun. A row that opens
  pages says what its members and lists take by theirs.
- A save reads the draft and returns an empty map on success, paths to
  messages on refusal, or null when nothing was saved and nothing is refused (a
  question of its own answered "Cancel"): the form stays open, changed and
  free, and says nothing. Use paths in guatiao's syntax, and the empty path for a
  message about the whole form. If a reason names a field in prose,
  `model.fieldNamedIn(reason)` can identify the path. Refusals are shown
  whatever happened to the draft meanwhile; what `onSave` itself changes in
  the draft counts as saved. Read the draft before the first `await`: a
  person who leaves during a save hands it back to the caller. A refusal that
  comes after the form has gone is a notice of the `ShellNotices` that was in
  scope, else a report to `FlutterError.reportError` without its words.
- After a refusal the form goes to where it is shown, by guatiao's
  `focusProblem`: the message about the whole form where there is one, else
  the first in the map's order. A message for a path with no control is said on
  the nearest field above it, else at the top. A message goes once the person
  changes what it was about, so the whole form's goes at any change.
- Whatever `onSave` throws, an `Error` too, ends the saving, shows
  `form.saveRefused` and goes to `FlutterError.reportError` as thrown: keep
  what was typed, and secrets, out of its message.
- After a save a dialog closes. A page says `form.saved` once: as a notice of
  the `ShellNotices` in scope, else to a screen reader alone.
- Save takes the focus off what has it before it reads anything, so `onSave`
  is called once that box is left, not within the press itself. Where the
  form stays with nothing refused (null, or a page that saved) the focus goes
  back.
- A draft that differs from what it began with, or has an add box with text
  that would be added, asks before it is left, by caney's `confirmRemoval`: on
  Back and Escape, and on closing its window
  (`CloseGuard`, in any window). A dialog also asks on Close, outside press
  and sheet dismissal. An add box left for that question keeps its text and
  adds nothing; one left for anything else in the form adds it, and Save takes
  what is typed before it reads the draft. The app owns any navigation that
  replaces the editor without asking its route to pop.
- While a save is not answered, the same ways out ask whether to leave all the
  same (`form.stillSavingTitle`). The question goes once the save answers.
- One question serves every form of a page, and of a window that closes: about
  a save not answered where one runs, else about the changes. Where that save
  answers as the question stands and another form has changes, the person stays.
  Any other `PopScope` of the route is still asked. On the app's first route
  Back is the system's and is not held.
- The model says what changed, so a form built again still asks, and a
  changed form in a lazy list is kept alive. A change taken back is none, nor
  is what the app redraws (`partsChanged`). After a save the form calls
  `model.settle()`; call `model.settle(path)` for a value the app puts in.
- Fields follow `LookTokens`, including density and the control radius.
  They use guatiao's layout, controls, and screen reader labels.
  With `Steering.arrows`, focus starts on a control and text waits for OK.
  A dialog keeps its actions in view. In a page the actions follow the fields.
- Form words come from `AppWords`, under `form.*` keys, with English and
  Spanish of the package's own. The app's `AppWords` replace every word of the
  form, the number limits' among them: `form.minimum`, `form.maximum`,
  `form.exclusiveMinimum`, `form.exclusiveMaximum`, `form.multipleOf`, and
  `form.minLength`, `form.maxLength`, `form.minItems` and `form.maxItems`, each
  of these four as `.one` and `.other` (the key alone is not read). All the
  keys are in `lib/src/words.dart`. Schema titles and help can be given through the model's
  `FormWords` metadata methods. A change of language is drawn in the frame it
  comes in, over what is typed, opened and focused. What the model answers
  itself (`check()`, `issues`) is in the app's language from the frame after.
  Use a model with one view at a time.
- Where `pickersGivePaths` is true (Windows, macOS, Linux), `file-path` has
  the window's file chooser, `folder-path` its folder chooser, and
  `new-file-path` asks by `pickExistingOrNewFile`, in the words of the
  `ShellWordsScope`. A refusal says so at the field. Cancellation stays quiet.
  A path chosen after the field's own text changed, or after a save began, is
  dropped.
- Android, iOS and the browser have no system chooser that gives a path to
  keep (a file's is a copy in the app's cache, and access to a folder is not
  kept); `localPathPickers: false` says the same of paths on another computer.
  There the form's own button offers what there is, and a path field with
  nothing to offer says that the path has to be typed. Typing stays available
  everywhere.
- `folders` are the app's own: a `folder-path` lists them in a dialog, on every
  system. A `new-file-path` with a proposal, where there is no system chooser,
  takes the proposal's name in one of them, asked for where there are several.
- `notes` are shown under their fields, above the form's own ("type the
  path"). `unavailable` disables fields by path with the reason shown, and no
  proposal is written there. `unavailableChoices` greys single choices with
  their reason; a field holding one keeps it. `unsetChoice` draws an optional boolean as on,
  off or not set; one with a default stays a switch that shows it, unless
  `unsetWithDefault`, for where leaving it unset means something else.
- `problems` are what the app finds wrong itself, by path, as `onSave` answers
  them: from a check of its own, or known as the form opens. The latest
  judgement is shown: a Save takes them away, and a map of other content takes
  away the refusals of a Save. Each goes as the person changes what it is
  about. The focus does not go to them, and Save runs all the same. A map is
  compared by what is in it, so one built anew at each build says nothing new:
  to show the same one again, give an empty map in one build and it in a later
  one, or answer it from `onSave`.
- Helps, notes and reasons draw what stands between backticks as code. `prose`
  draws them all in the app's way instead (problems stay as they are):
  `prose: (context, text, style) => ...`, with `FormProse(text, style: style)`
  for what it leaves as it was.
- `proposePath` answers the path the app proposes for the field at `path`, from
  the draft as it is. Null for none. It is called after a frame and at Save,
  not while building. One that throws goes to `FlutterError.reportError` and
  proposes nothing.
  - The draft it gets has no secret: not what the schema or the form marks as
    one, nor a held path, so it needs no placeholder. A value the form cannot
    see into is left out whole: a `$ref`, an object with neither `properties`
    nor a typed `additionalProperties`, a variant of an unknown arm, a list of
    lists or of variants, a value with no declared type, and every key the
    schema does not declare. A part that will replace a field declared plainly
    (a value, or a list or map of values) cannot be told from it until ready.
  - Which fields may follow is decided when a field is first seen: by the
    draft the form opens with, or as a list entry, a map entry or a variant's
    arm comes. A required field that is empty then may; it begins with the
    proposal, which is no change. One that holds something, or is not
    required, is not written.
  - It follows until something else writes it: the person, by typing or a
    chooser or a list, even to the same path; or the app. It is asked again
    after each change of the draft, drawn or not, and written only when the
    answer differs, never while the field has the focus. Save brings every
    following field up to date before it reads the draft. After a save
    nothing follows.
  - Where the field's button puts the proposal as it is, it follows from then,
    as a change of the person's. What the person gets through `folders`, a
    single one too, is their choice and does not follow. A save dialog suggests
    the proposal's name.
  - A field of a group that is not there yet is written once it is drawn or
    the group is there.
  - With `choicesFor`, a field is written only once it has been drawn, as only
    then is it known to take no choice.
  - In a list or map entry the draft did not open with, the proposal is part
    of the new entry, and counts as a change with it.
  - `proposeAgain` tells that something outside the draft changed, such as the
    app's own name field.
- Copy and cut from guatiao's secret controls use caney's `copySecret`,
  the same rule as `SecretField`. A system that refuses a private copy
  keeps the text in the field and says so through `ShellNotices` when one
  is in scope, else under the field, until a copy from it is taken. The
  platform caveats of guatiao's copy hook and caney's secret clipboard apply.
- A record can choose between a literal secret and a reference using
  guatiao's tagged `oneOf` with `x-variant-tag`. Mark the literal arm's
  member `x-sensitive` and describe the reference in its own arm. For
  example, a reference member can have `format: folder-path`. The app
  interprets the reference. A scalar secret string has no way to describe a
  separate provider and reference with the literal masked. That would
  need a schema and renderer contract in guatiao.

## The app's own button

A form without `onSave` under a button of the app's takes a
`CaneyFormController`:

```dart
final controller = CaneyFormController();   // nothing to dispose

CaneyForm(model: draft, controller: controller)
controller.show({'token': 'Enter it again.'});
if (controller.check()) create(draft.value());
```

`check` is what a Save does before it saves: the entries in add boxes are
added, what is wrong is shown and gone to (and told to `onRefused`), and it
answers whether nothing is. It moves the focus: for the press of a button, not for
every change. To know as the person types whether a button may be pressed, ask the
model, which shows and moves nothing: `draft.check().isEmpty`.

`show` puts the app's problems at their fields and goes to the first, opening
pages on the way, again even where they are those of before, which the
`problems` argument does not: it is compared by what is in it.

## A part the app draws elsewhere

`unchecked` names fields the form's check leaves out, each path with all under
it: a problem there neither stops Save, nor shows, nor marks a page, nor
counts in `onRefused`. `onUnchecked` is told at each check what is wrong there,
by path, and an empty map when nothing is, so that the app says it at its own
control. What `onSave` refuses is shown as ever.

```dart
CaneyForm(
  model: draft,
  unchecked: const {'key'},
  onUnchecked: (problems) => setState(() => keyProblem = problems['key']),
  onSave: save,
)
```

## Busy, refused, and not yet read

- `busy: true` holds the form as a save that runs does, with or without
  `onSave`: fields shown disabled, `above` and `below` held, Save greyed (its
  word stays), `CaneyForm.save` does nothing, and no proposed or chosen path is
  written. What the app writes into the draft itself goes in. Close, Back and
  Escape ask what they would otherwise. Once it is false again the focus goes
  back to what had it in the form. A person may leave a busy form: look at
  `mounted` before writing into the draft as the work ends.
- `onRefused` is told once for each refused Save, with the messages shown, by
  path: from the form's check, an entry not added, or `onSave` (one that throws
  is `form.saveRefused` under the empty path). Not `problems`, nor a refusal
  that comes after the form has gone.
  `onRefused: (_) => notices.show('Some fields need another look')`
- A dialog's title is the one it was opened with, or `title` of the form in it,
  as it is at each build. Before there is a draft, `builder` answers
  `CaneyFormWaiting`: the same dialog with the title and Close, and nothing to
  lose. (Anything else it answers has no dialog drawn around it.)

```dart
showCaneyFormDialog(
  context,
  title: 'Edit connection',
  builder: (_) => const EditConnection(),
);

// EditConnection's build, a State that reads the draft and disposes it.
if (failed) {
  return CaneyFormWaiting(
    child: TextButton(onPressed: load, child: const Text('Try again')),
  );
}
if (draft == null) {
  return const CaneyFormWaiting(child: CircularProgressIndicator());
}
return CaneyForm(model: draft!, title: 'Edit $name', onSave: save);
```

## The app's own part above the fields

```dart
class NewSecret extends StatefulWidget { ... }

class _NewSecretState extends State<NewSecret> {
  final name = TextEditingController();
  var kind = 'password';
  // One draft a kind, so that what was typed is there on the way back.
  final drafts = <String, FormModel>{};
  FormModel get draft => drafts[kind] ??= FormModel(schema: schemas[kind]!);

  @override
  void dispose() {
    name.dispose();
    for (final draft in drafts.values) {
      draft.dispose();
    }
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => CaneyForm(
    model: draft,
    saveLabel: 'Add',
    above: Column(children: [
      Builder(
        builder: (context) => TextField(
          controller: name,
          decoration: const InputDecoration(labelText: 'Name'),
          onSubmitted: (_) => CaneyForm.save(context),
        ),
      ),
      SegmentedChoice(
        label: 'Kind',
        options: const [
          SegmentOption(value: 'password', label: 'Password'),
          SegmentOption(value: 'ssh', label: 'SSH key'),
        ],
        selected: kind,
        onChanged: (next) => setState(() => kind = next),
      ),
    ]),
    ownChanged: () =>
        name.text.isNotEmpty ||
        kind != 'password' ||
        drafts.values.any((d) => d.isChanged || d.pendingEntries.isNotEmpty),
    onSave: (draft) => keep(name.text, kind, draft),
  );
}

final added = await showCaneyFormDialog(
  context,
  title: 'New secret',
  builder: (_) => const NewSecret(),
);
```

That is the whole dialog: Close and this one Save button. The app's name, kind,
switches and ticks all stand in `above`, `ownChanged` counts them and
`onSave` reads them.

A box of the app's saves on Enter only where it asks:
`CaneyForm.save(context)` does what a press on Save does, in a page and in a
dialog, and nothing while a save runs or without `onSave`. Its `context` is one
below the form (asserted): that of a `Builder` around the box, of a widget of
its own, or `fieldBuilder`'s, not that of the widget that builds the
`CaneyForm`.

- `above` stands above the fields, in a page and in a dialog; `below` between
  the fields and Save, for what few people open. All here holds for both.
  While a save is
  not answered it takes no press and no key, like the fields: the save has read
  it. What `onSave` opens over the form, a question say, is not held.
- `ownChanged` answers whether what `above` and `below` hold differs from what
  they began with: true counts as changes to lose, and either with `onSave` has to have
  it (asserted). A dialog that edits compares with what it began with, not
  with empty. The form asks its own draft alone, so drafts not shown are
  counted here. After a save a page stays, so the app has it answer false
  again.
- A name the app's own box holds and `onSave` will not take: show that at the
  box, give it the focus and answer null. Under the empty path the message
  is about the whole form and stays until the draft changes.
- For other fields, give the form another `model` where it stands: the dialog
  stays, and `above` keeps its state and focus. Nothing is carried over: not
  values, add boxes, refusals or the focus in a field. The app writes into the
  new draft what it wants (and settles what should not count). One it is done
  with is disposed after the frame that draws the new. What follows a
  proposal is decided anew, and Save reads the draft drawn now.
- A draft put in place while a save runs leaves the save running. Its answer is
  about the old one, and settles neither: an empty map closes a dialog or says
  saved, refusals are shown together as about the whole form.

## A field drawn by the app

- `fieldBuilder` gets the slot and `standard`, the form's drawing with its path
  button and the room for a refused copy, and answers what to draw, or null for
  `standard`. Wrap `standard` alike at every build: a wrapper that comes and
  goes loses the field's state.
- A drawing that leaves `standard` out shows `slot.title`, `slot.required`,
  `slot.problem`, `slot.note` and `slot.help` itself, and honours
  `slot.enabled`. The form still goes to it when refused (to its first control,
  a box before a button), writes proposals into it (never while the focus is in
  it) and holds it during a save. Its box saves on Enter if it calls
  `CaneyForm.save`.
- A box with a controller of its own follows the model. Else it shows the old
  text after a proposal, and something else than it shows is saved.
- For a secret `slot.value` and `slot.text` are null. Read
  `slot.model.text(slot.path)` first; null with `slot.isHeld` true means a
  secret the host holds, so the box looks empty (`isHeld` alone is true for
  any value the field holds, a typed one too).
  `slot.model.clearSecret(slot.path)` drops the host's and `keepSecret` puts
  it back.
- What the drawing does at once as the focus leaves it is done before Save
  checks the draft. What it awaits first is not.

## A list of texts in one box

A list of texts whose form says `widget: 'lines'`, and with `textLines: true`
every such list, is one box of several lines in place of the list's add box:
an entry a line, a line kept without the space around it, a blank one none.
Enter makes the next line. A default is shown in the empty box and not written; a
box emptied writes an empty list. A problem of a line is said at the box with
its number. Not for a list with choices or suggestions (the schema's or
`choicesFor`'s), of secrets, of paths or another `format`, one the host holds
whole, or one with a line break in an entry.

## Entries on one line

A list whose entries have one or two members of one line each (a text, a
number, a switch, a choice) is drawn an entry a line. The members are named and
their help said once, above the list; each control has no label and no help of
its own, and a screen reader hears both at it. A problem, and a note, show
under their field. Where the line has no room, the members stand one under
another, each named.

- `'oneLine': false` in the list's **form** hints draws the entries as other
  lists. `true` puts an entry of more members on a line too.
- `fieldBuilder`'s `standard` for a field on a line has neither label nor help:
  a drawing of its own in its place adds none, and shows the problem itself.
- Never: an entry with a group, a list or a map in it, a member behind
  `visibleWhen`, under "more settings", deprecated or drawn as a `textarea`,
  `slider` or `radio`, a form of `sections`, or `widget: pages`.

## Pages of their own

A list, a map, a group or a part whose **form** hints say `widget: pages` is one
row in the form, and pages of its own drawn in the form's place:

```dart
FormModel(
  schema: schema,
  value: stored,
  form: const {
    'fields': {
      'sources': {
        'widget': 'pages',
        'rowTitle': 'name',     // the member that names an entry
        'rowDetail': 'kind',    // and the one under it
        'form': {
          'fields': {
            'recorders': {'widget': 'pages', 'rowTitle': 'name'},
          },
        },
      },
      'tls': {'widget': 'pages'},
    },
  },
);
```

A written form lies over the one guatiao implies for the schema, hint by hint:
a password or a file keeps its widget unless another is written.

- The row: the title, how many entries ("None", or that the host holds it; a
  group has none), its help, note, problem and reason, and a mark where a
  problem is anywhere inside.
- A list's or map's page: a row an entry, the place to add, and move and remove
  at the row's end (one menu where the row is narrower than 480 and it moves).
  Adding opens the new entry. A name left in a map's add box is added too, and
  opens no page. A list of values has its own controls there.
- `rowTitle` and `rowDetail` name a member of an entry, or a list of members:
  those that say something, in that order, joined by commas. A choice says its
  label, a switch on or off, a list its values; a secret says nothing. In a
  title a member left to its default says nothing either. Where no member of
  `rowTitle` says anything, or there is none, a map entry says its key and a
  list entry the list's title with its number. The row, its buttons, the page's head and a
  problem that names the entry all say the same. The app's `FormWords.entryOf`
  names it instead where it answers. In an entry of variants (`oneOf`) the tag's
  name says the choice, and the other names are members of the chosen arm.
- An entry's page has its fields alone, and a `pages` list there is a row again.
  It says where one is: the list's name and the entry's.
- One model and one Save. Save stands where it did on every page, so nobody
  walks back up to reach it: in a dialog's actions, below a page that `fills`,
  else after the fields. Enter in a box saves from the first page of a dialog
  alone.
- Back and Escape go up a page, asking nothing; the question about changes
  comes at the first page. The way back is over the page, and in a dialog is a
  button by Close, with where one is in the title. Where the `AppBar` of the
  `Scaffold` over the form draws a Back itself, the page says only where one
  is: that Back goes up a page.
- A refusal, the form's check's or `onSave`'s, opens the pages on the way to its
  field and gives it the focus. A refusal under the empty path is brought
  into view over the current page in a page or a dialog, and the button that
  saved keeps the focus. A screen reader hears it, and it goes when the draft
  changes. `problems` mark the rows.
- With keys or `Steering.arrows` a page begins at its first control, including
  the add control of an empty list or map. With arrows and no available
  control in the page, focus goes to an action such as Back or Save. Back
  gives the focus to the row come from.
- `above` and `below` are the first page's. No page has an address. A wide
  place shows one page at a time, not the list beside the entry.
- `fieldBuilder` is asked for a field on a page as anywhere. For one that opens
  pages `standard` is its row: a drawing without it has no way in.

Use the same caney git URL and commit for both packages. For the full
dependency example and guatiao's loading requirements, see the README.
The form gallery is in `tool/gallery/forms`.
