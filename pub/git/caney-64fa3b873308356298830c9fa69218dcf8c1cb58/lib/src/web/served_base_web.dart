import 'package:web/web.dart' as web;

import 'served_base.dart';

/// The base address of the page (`document.baseURI`, so a `<base href>` counts), as a folder.
Uri? servedBase() => servedBaseOf(Uri.parse(web.document.baseURI));
