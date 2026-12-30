import 'package:flutter/foundation.dart' show SynchronousFuture;

import 'page_address.dart';

// Off the web the platform gives the first route, and Flutter's own provider keeps it.

/// Whether Flutter's engine keeps the page's address: always, where there is no page.
bool get engineKeepsAddress => true;

/// Never asked where [engineKeepsAddress] is true.
PageAddress? pageAddress() => null;

/// There is no page to go back in.
void stepHistory(int steps, String? key) {}
List<String>? historyKeys() => null;

/// There is no history.
int historyLength() => 0;
Future<int> writtenHistoryLength() => SynchronousFuture(0);

/// There is no history entry.
Object? entryState() => null;
