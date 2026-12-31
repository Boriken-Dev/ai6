part of 'form.dart';

// A list of texts written in one box, an entry a line, in place of the list's
// own add box.

/// Whether [value] can be shown a line an entry.
bool _linesHold(Object? value) =>
    value is! List ||
    value.every((each) => each is String && !each.contains('\n'));

class _TextLines extends StatefulWidget {
  const _TextLines({
    super.key,
    required this.slot,
    required this.words,
    required this.prose,
  });

  final FormFieldSlot slot;
  final FormWords words;

  final FormProseBuilder? prose;

  @override
  State<_TextLines> createState() => _TextLinesState();
}

class _TextLinesState extends State<_TextLines> {
  final _text = TextEditingController();

  /// The entries the box was last in step with.
  List<Object?> _seen = const [];

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  List<Object?> _entries() => switch (widget.slot.value) {
    final List<Object?> held => held,
    _ => const [],
  };

  @override
  Widget build(BuildContext context) {
    final slot = widget.slot;
    final look = LookTokens.of(context);
    final style = Theme.of(context).textTheme.bodySmall;
    final muted = style?.copyWith(color: look.muted);
    final entries = _entries();
    // Written by another: typing keeps what was typed, blank lines and all.
    if (!listEquals(entries, _seen)) {
      _seen = entries;
      _text.text = entries.join('\n');
    }
    final said = [slot.help, ?slot.note].where((each) => each.isNotEmpty);
    final byDefault = switch (slot.schema.defaultValue) {
      final List<Object?> list when list.isNotEmpty => widget.words.defaultIs(
        list.join(', '),
      ),
      _ => null,
    };
    final hint = slot.hints.placeholder ?? byDefault;
    return Padding(
      padding: const EdgeInsets.only(bottom: 12),
      child: TextField(
        key: Key('form-field-${slot.path}'),
        controller: _text,
        enabled: slot.enabled && !slot.schema.readOnly,
        minLines: 2,
        maxLines: 8,
        keyboardType: TextInputType.multiline,
        decoration: InputDecoration(
          labelText: slot.required
              ? widget.words.requiredTitle(slot.title)
              : slot.title,
          hintText: hint,
          // In the box, the label would hide the hint until the focus.
          floatingLabelBehavior: hint == null
              ? null
              : FloatingLabelBehavior.always,
          helper: said.isEmpty
              ? null
              : Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    for (final each in said)
                      widget.prose?.call(context, each, muted) ??
                          FormProse(each, style: muted),
                  ],
                ),
          // A line's own comes with its number.
          errorText: slot.problem,
          errorMaxLines: 6,
          border: const OutlineInputBorder(),
        ),
        onChanged: (text) {
          _seen = [
            for (final line in text.split('\n'))
              if (line.trim().isNotEmpty) line.trim(),
          ];
          slot.setValue(_seen);
        },
      ),
    );
  }
}
