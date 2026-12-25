/// What an app needs to know of the page it runs in.
///
/// [servedBase] is the address the app is served from, which a `<base href>` moves below a path.
///
/// [viewDocument] is the `ownerDocument` of the host element for a widget's view (a `web.Document` on the web, `Object?` in
/// the shared signature so desktop builds do not import `package:web`), or null off the web.
///
/// [browserLayoutStore] keeps a `ShellLayout` in the page's `localStorage`, read before the first frame; an `UnsupportedError`
/// off the web.
library;

export 'src/web/browser_layout_store_io.dart'
    if (dart.library.js_interop) 'src/web/browser_layout_store_web.dart'
    show browserLayoutStore;
export 'src/web/served_base_io.dart'
    if (dart.library.js_interop) 'src/web/served_base_web.dart'
    show servedBase;
export 'src/web/view_document_io.dart'
    if (dart.library.js_interop) 'src/web/view_document_web.dart'
    show viewDocument;
