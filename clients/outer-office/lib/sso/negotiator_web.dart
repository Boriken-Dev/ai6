import 'package:web/web.dart' as web;

import 'negotiator.dart';

Negotiator platformNegotiator(String? spn) => const BrowserNegotiator();

SignOutMark platformSignOutMark() => _TabMark();

/// A mark in the tab's session storage, which outlives a reload; in memory as well, for a browser
/// that keeps no storage for the page.
class _TabMark extends MemoryMark {
  static const _key = 'oo.signed_out';

  @override
  bool get isSet {
    try {
      return super.isSet || web.window.sessionStorage.getItem(_key) != null;
    } on Object {
      return super.isSet;
    }
  }

  @override
  void put() {
    super.put();
    try {
      web.window.sessionStorage.setItem(_key, '1');
    } on Object {
      // The memory has it until the page is loaded again.
    }
  }

  @override
  void clear() {
    super.clear();
    try {
      web.window.sessionStorage.removeItem(_key);
    } on Object {
      // Nothing was kept.
    }
  }
}
