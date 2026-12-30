import 'dart:async';

import 'package:flutter/foundation.dart';

import 'page_address.dart';

/// A browser's history over a stand-in, for a test of an address: entries of a route and a state, and the one shown.
/// Give it to `addressRouteInformationProvider`. A step the app asks for is answered a moment later, as a browser
/// does; with [holds] it waits for [answer], which may never be called.
final class TestPageAddress implements PageAddress {
  TestPageAddress([String route = '/', Object? state])
    : entries = [(route, state)];

  final List<(String, Object?)> entries;
  int at = 0;

  /// The steps back the app asked for.
  int asked = 0;

  /// The writes the app made.
  int pushes = 0, replaces = 0;

  /// Whether the answers to the steps asked for wait for [answer].
  bool holds = false;
  final _held = <({int steps, String? key})>[];
  final _listeners = <VoidCallback>[];

  /// Whether it has the Navigation API: each entry a key of its own, which a replacement keeps.
  bool navigation = false;

  /// The most entries it keeps: past it, the one after the app's first goes.
  int? limit;

  /// Entries before this one are another document: at one of them the app is gone and hears nothing.
  int foreign = 0;
  bool get left => at < foreign;

  final _keys = <String>[];
  int _made = 0;
  List<String> get _all {
    while (_keys.length < entries.length) {
      _keys.add('k${_made++}');
    }
    return _keys;
  }

  /// Every entry's route, the one shown marked.
  List<String> get routes => [
    for (final (index, (route, _)) in entries.indexed)
      index == at ? '>$route' : route,
  ];

  @override
  String get route => entries[at].$1;

  @override
  Object? get state => entries[at].$2;

  @override
  int get length => entries.length;

  @override
  List<String>? get keys =>
      navigation && !left ? _all.sublist(foreign, at + 1) : null;

  void _add(String route, Object? state) {
    _all.removeRange(at + 1, entries.length);
    entries
      ..removeRange(at + 1, entries.length)
      ..add((route, state));
    at++;
    _all;
    final most = limit;
    if (most != null && entries.length > most) {
      entries.removeAt(foreign + 1);
      _keys.removeAt(foreign + 1);
      at--;
    }
  }

  @override
  void push(Object? state, String route) {
    pushes++;
    _add(route, state);
  }

  @override
  void replace(Object? state, String route) {
    replaces++;
    entries[at] = (route, state);
  }

  @override
  VoidCallback listen(VoidCallback popped) {
    _listeners.add(popped);
    return () => _listeners.remove(popped);
  }

  @override
  void go(int steps, {String? key}) {
    if (steps < 0) asked++;
    _ask(steps, key);
  }

  void _ask(int steps, String? key) {
    if (holds) {
      _held.add((steps: steps, key: key));
    } else {
      scheduleMicrotask(() => _go(steps, key));
    }
  }

  /// How many steps asked for are not answered.
  int get waiting => _held.length;

  /// Answers one step that was held.
  void answer() {
    assert(_held.isNotEmpty, 'no step was asked for');
    final (:steps, :key) = _held.removeAt(0);
    _go(steps, key);
  }

  void _go(int steps, [String? key]) {
    if (left) return;
    _move(key != null && navigation ? _all.indexOf(key) : at + steps);
  }

  void _move(int to) {
    if (to < 0 || to >= entries.length || to == at) return;
    at = to;
    if (!left) _tell();
  }

  void _tell() {
    for (final each in [..._listeners]) {
      each();
    }
  }

  /// The person's own back and forward; from another document they come back too.
  void personBack([int steps = 1]) => _move(at - steps);
  void personForward([int steps = 1]) => _move(at + steps);

  /// The person's own back, pressed but not yet done: [answer] does it in its turn.
  void personBackSoon() => _held.add((steps: -1, key: null));

  /// The person types another address: the browser adds an entry with no state.
  void type(String route) {
    _add(route, null);
    _tell();
  }

  /// Another script adds an entry of its own, which the app is not told of.
  void scriptPush(String route) => _add(route, const {'other': true});

  /// `location.replace` within the page, or a link to where it is: the entry loses its state.
  void locationReplace(String route) {
    entries[at] = (route, null);
    _changed.add(_all[at]);
    _tell();
  }

  /// Another script replaces the entry's state, which the app is not told of.
  void clearState() {
    entries[at] = (route, null);
    _changed.add(_all[at]);
  }

  final _changed = <String>{};

  /// Whether the entry shown was changed by another than the app, said once.
  bool takeChanged() => _changed.remove(_all[at]);
}
