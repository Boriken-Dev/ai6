import 'dart:js_interop';

import 'package:web/web.dart' as web;

import '../web/view_document_web.dart' show documentOfView;

final _watched = <int, void Function()>{};

/// Has the browser ask before [view]'s window goes, while [holds] says there is something to lose in it. The page takes every
/// window of the app with it, so it asks for all of them.
///
/// Listened to only while something is guarded: a page that listens is not kept in the back/forward cache.
void watchUnload(int view, bool Function(int? view) holds) {
  unwatchUnload(view);
  final own = documentOfView(view)?.defaultView;
  final page = web.window;
  final ends = <void Function()>[];
  void listen(web.Window window, int? of) {
    final listener = ((web.Event event) {
      if (!holds(of)) return;
      event.preventDefault();
      (event as web.BeforeUnloadEvent).returnValue = 'unsaved';
    }).toJS;
    window.addEventListener('beforeunload', listener);
    ends.add(() => window.removeEventListener('beforeunload', listener));
  }

  listen(page, null);
  if (own != null && !own.strictEquals(page).toDart) listen(own, view);
  _watched[view] = () {
    for (final end in ends) {
      end();
    }
  };
}

void unwatchUnload(int view) => _watched.remove(view)?.call();
