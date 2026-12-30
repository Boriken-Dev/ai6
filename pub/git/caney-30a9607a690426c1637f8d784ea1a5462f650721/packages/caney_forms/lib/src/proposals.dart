import 'dart:typed_data';

import 'package:flutter/foundation.dart';
import 'package:guatiao_flutter/guatiao_flutter.dart';

import 'paths.dart';

/// The path the app proposes for the field at [path], from the draft as it is
/// now, without its secrets; null for none.
typedef ProposePath = String? Function(String path, Map<String, Object?> draft);

/// A path field drawn now: whether it has to be filled, and whether the focus
/// is in it.
typedef DrawnPath = ({bool required, bool focused});

/// A path field of the draft: where it is, a name that stays with it when list
/// entries before it come and go, whether it may be written undrawn, and
/// whether what is written there may be settled.
typedef _Field = ({
  String path,
  String name,
  bool required,
  bool writable,
  bool settles,
});

// What stands in a held field's place until a person types there.
const _heldMark = '\u{f0000}held';

// What the walk answers for a value that may not be shown.
const _unseen = Object();

const _scalars = {'string', 'integer', 'number', 'boolean', 'null', 'bytes'};

/// Whether [schema] says [value] is a value with nothing inside.
bool _says(FieldSchema schema, Object? value) =>
    value is! Map &&
    (value is! List || value is TypedData) &&
    (schema.choices != null ||
        schema.types.any(_scalars.contains) ||
        schema.arms.any((arm) => _says(arm, value)));

/// Which path fields of a draft follow the app's proposals. Whether one may is
/// decided when it is first seen. Kept with the model, so a form built again
/// knows.
class Proposals {
  Proposals._(this.model) {
    final entries = _walk().entries;
    // A draft changed before this may hold entries the person added.
    if (!model.isChanged) _opened.addAll(entries);
    look(null, const {});
  }

  factory Proposals.of(FormModel model) => _kept[model] ??= Proposals._(model);

  /// The proposals of [model], null where none were ever asked for.
  static Proposals? maybe(FormModel model) => _kept[model];

  static final _kept = Expando<Proposals>();

  final FormModel model;

  // By name: what a following field was last given, and whether the person
  // has written it before; null for one that does not follow.
  final _follows = <String, ({String value, bool own})?>{};
  // The list and map entries the draft opened with. Settling a field of a later
  // one would take the whole entry as there from the start.
  final _opened = <String>{};
  // Fields of a part, which the schema walked here does not name.
  final _parts = <String>{};
  final _choices = <String>{};
  // By name, the fields drawn at some time.
  final _drawn = <String>{};
  // By name, what a host held: a secret, also once a person has typed there.
  final _held = <String>{};

  /// The field at [path] is drawn with the app's choices: it takes no path.
  void offersChoices(String path) => _choices.add(path);

  /// The person chose what [path] holds: it follows no more.
  void chosen(String path) => _follows[_name(path)] = null;

  /// The person took the proposal [value] for [path]: followed again, and
  /// theirs all the same.
  void taken(String path, String value) =>
      _follows[_name(path)] = (value: value, own: true);

  /// What was saved follows nothing more.
  void saved() {
    look(null, const {});
    _follows.updateAll((_, _) => null);
  }

  /// Writes what [propose] answers into the fields that follow it, drawn or
  /// not, and returns the proposals for those in [drawn], by path. With no
  /// [propose] it only takes note of what is there. With [choosing], where the
  /// app gives choices, a field never drawn is not known to take a path.
  /// Nothing is written at or under a path of [unavailable].
  Map<String, String> look(
    ProposePath? propose,
    Map<String, DrawnPath> drawn, {
    bool choosing = false,
    Iterable<String> unavailable = const [],
  }) {
    final walked = _walk();
    final fields = {for (final field in walked.paths) field.path: field};
    _Field undeclared(String path, bool required) => (
      path: path,
      name: path,
      required: required,
      writable: true,
      // Which entry it lies in is not known.
      settles: !path.contains('['),
    );
    for (final MapEntry(:key, :value) in drawn.entries) {
      if (fields.containsKey(key)) continue;
      _parts.add(key);
      fields[key] = undeclared(key, value.required);
    }
    for (final path in _parts) {
      if (!model.holds(path)) continue;
      fields.putIfAbsent(path, () => undeclared(path, false));
    }
    _drawn.addAll([for (final path in drawn.keys) fields[path]!.name]);

    final offered = <String, String>{};
    Map<String, Object?>? draft = walked.draft;
    for (final (:path, :name, :required, :writable, :settles)
        in fields.values) {
      if (_choices.contains(path)) continue;
      final now = model.text(path) ?? '';
      _follows.putIfAbsent(
        name,
        () => required && !model.holds(path) ? (value: now, own: false) : null,
      );
      // Written by somebody else: theirs from now on.
      if (_follows[name] case final follow? when follow.value != now) {
        _follows[name] = null;
      }
      if (propose == null || choosing && !_drawn.contains(name)) continue;
      final String? proposal;
      try {
        proposal = propose(path, draft ??= _walk().draft);
      } catch (error, stack) {
        FlutterError.reportError(
          FlutterErrorDetails(
            exception: error,
            stack: stack,
            library: 'caney_forms',
            context: ErrorDescription('while asking for a proposed path'),
          ),
        );
        continue;
      }
      if (proposal == null || proposal.isEmpty) continue;
      final here = drawn[path];
      if (here != null) offered[path] = proposal;
      final follow = _follows[name];
      // Never under the person's hands.
      if (follow == null || proposal == now || here?.focused == true) continue;
      if (here == null && !writable && !model.holds(path)) continue;
      if (unavailable.any((at) => isUnder(path, at))) continue;
      _follows[name] = (value: proposal, own: follow.own);
      model.setValue(path, proposal);
      // The app's writing, unless the person wrote there before.
      if (!follow.own && settles) model.settle(path);
      draft = null;
    }
    return offered;
  }

  String _name(String path) =>
      {for (final field in _walk().paths) field.path: field.name}[path] ?? path;

  /// Every field of the draft, drawn or not: the path fields, the names of the
  /// list and map entries, and what of the draft may be shown, which is what
  /// is seen here and is no secret.
  ({List<_Field> paths, Set<String> entries, Map<String, Object?> draft})
  _walk() {
    final paths = <_Field>[];
    final entries = <String>{};
    late final Map<String, Object?> Function(
      String at,
      String name,
      FieldSchema scope,
      Object? value,
      bool settles,
    )
    members;

    // Null where nothing of the entry may be shown.
    Map<String, Object?>? entry(
      String at,
      String name,
      FieldSchema scope,
      Object? value,
      bool settles,
    ) {
      entries.add(name);
      if (value == _heldMark) _held.add(name);
      final shown = members(
        at,
        name,
        scope,
        value,
        settles && _opened.contains(name),
      );
      return value is Map && !_held.contains(name) ? shown : null;
    }

    Object? field(
      String path,
      String name,
      FieldSchema schema,
      Object? value, {
      required bool settles,
      required String owner,
      required bool required,
      // Where guatiao looks its hints up: a variant's field has them with the
      // variant's owner, as `owner.member`.
      required String scopePath,
      required FieldSchema scope,
      required String relative,
    }) {
      if (value == _heldMark) _held.add(name);
      var shown = _unseen as Object?;
      if (schema.sensitive ||
          schema.items?.sensitive == true ||
          schema.values?.sensitive == true) {
        // Neither looked into nor shown.
      } else if (schema.variantTag case final tag?) {
        final arm = schema.variantArm(model.variantName(path, schema));
        if (arm != null) {
          final given = value is Map ? value : const <Object?, Object?>{};
          final seen = <String, Object?>{tag: given[tag]};
          for (final key in arm.memberKeys) {
            final member = arm.schema.member(key);
            if (member == null) continue;
            final got = field(
              memberPath(path, key),
              memberPath('$name|${arm.name}', key),
              member,
              given[key],
              settles: settles,
              owner: path,
              required: arm.schema.requiredKeys.contains(key),
              scopePath: scopePath,
              scope: scope,
              relative: memberPath(relative, key),
            );
            if (given.containsKey(key) && got != _unseen) seen[key] = got;
          }
          shown = seen;
        }
      } else if (schema.memberArm case final arm?
          when model.usesMemberArm(path)) {
        shown = members(path, name, arm, value, settles);
      } else if (schema.hasMembers) {
        shown = members(path, name, schema, value, settles);
      } else if (schema.items case final items?
          when schema.isList && items.hasMembers) {
        final ids = model.entryIds(path);
        final given = value is List ? value : [value];
        final seen = [
          for (var at = 0; at < ids.length; at++)
            entry(
              entryPath(path, at),
              '$name[#${ids[at]}]',
              items,
              at < given.length ? given[at] : null,
              settles,
            ),
        ];
        shown = value is List ? seen : seen.firstOrNull;
      } else if (schema.values case final values?
          when schema.isOpenMap && values.hasMembers) {
        final given = value is Map ? value : const <Object?, Object?>{};
        final keys = model.mapKeys(path);
        final seen = <String, Object?>{};
        for (final key in keys) {
          final got = entry(
            keyedPath(path, key),
            keyedPath(name, key),
            values,
            given[key],
            settles,
          );
          if (got != null) seen[key] = got;
        }
        // An entry added again is a new one.
        final live = [for (final key in keys) keyedPath(name, key)];
        bool gone(String other) =>
            other.startsWith('$name[') && !live.any(other.startsWith);
        _follows.removeWhere((other, _) => gone(other));
        _opened.removeWhere(gone);
        shown = seen;
      } else if (!model.holdsSecret(scopePath, relative, schema, scope)) {
        if (takesPath(model.hints(scopePath, relative, scope).widget, schema)) {
          paths.add((
            path: path,
            name: name,
            required: required && !schema.types.contains('null'),
            // Not one that would bring about what it lies in.
            writable:
                (owner.isEmpty || model.holds(owner)) &&
                model.isVisible(scopePath, relative, scope),
            settles: settles,
          ));
        }
        shown = _plain(schema, value, path, name);
      }
      return _held.contains(name) ? _unseen : shown;
    }

    members = (at, name, scope, value, settles) {
      final given = value is Map ? value : const <Object?, Object?>{};
      final shown = <String, Object?>{};
      for (final group in model.layout(at, scope)) {
        for (final key in group.fields) {
          final path = memberPath(at, key);
          final schema = scope.member(key) ?? model.field(path);
          if (schema == null) continue;
          final got = field(
            path,
            memberPath(name, key),
            schema,
            given[key],
            settles: settles,
            owner: at,
            required: scope.requiredKeys.contains(key),
            scopePath: at,
            scope: scope,
            relative: key,
          );
          if (given.containsKey(key) && got != _unseen) shown[key] = got;
        }
      }
      return shown;
    };

    final draft = members(
      '',
      '',
      model.schema,
      model.value(placeholder: _heldMark),
      true,
    );
    return (paths: paths, entries: entries, draft: draft);
  }

  /// What of [value], which the walk goes no further into, may be shown: what
  /// [schema] says it is, without what is held; else [_unseen].
  Object? _plain(FieldSchema schema, Object? value, String path, String name) {
    bool held(Object? value, String name) {
      if (value == _heldMark) _held.add(name);
      return _held.contains(name);
    }

    final forms = [schema, ...schema.arms];
    switch (value) {
      case TypedData():
        break;
      case final List<Object?> list:
        final items = forms.map((form) => form.items).nonNulls.firstOrNull;
        if (items == null || !list.every((each) => _says(items, each))) {
          return _unseen;
        }
        final ids = model.entryIds(path);
        return [
          for (var at = 0; at < list.length; at++)
            held(list[at], '$name[#${ids[at]}]') ? null : list[at],
        ];
      case final Map<Object?, Object?> map:
        final values = forms.map((form) => form.values).nonNulls.firstOrNull;
        if (values == null ||
            !map.values.every((each) => _says(values, each))) {
          return _unseen;
        }
        return <String, Object?>{
          for (final MapEntry(:key, :value) in map.entries)
            if (!held(value, keyedPath(name, '$key'))) '$key': value,
        };
    }
    return _says(schema, value) ? value : _unseen;
  }
}
